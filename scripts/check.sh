#!/usr/bin/env bash
# Lokale Prüfung vor jedem PR: Workflows, fmt, clippy, PDFium laden, auf dem Mac
# XCFramework, Swift-Probelauf, App (Tests Mac, Build iPad) und Privacy Manifest, test,
# Testkorpus, Einlesen und Einbetten (mit qpdf), Anker-Korpus, Index-Messtest,
# Praxistest-Skript, Release-Skripte, Lizenzliste, cargo deny.
set -euo pipefail

if [ "$#" -gt 0 ]; then
  echo "check.sh: keine Argumente erwartet." >&2
  exit 1
fi

case "$(uname -s)" in
  Darwin | Linux) ;;
  *) echo "check.sh läuft nur auf macOS und Linux." >&2; exit 1 ;;
esac

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

if ! command -v cargo >/dev/null 2>&1; then
  echo "check.sh: cargo fehlt. Installation: https://rustup.rs" >&2
  exit 1
fi
if ! command -v cargo-deny >/dev/null 2>&1; then
  echo "check.sh: cargo-deny fehlt. Installation: cargo install --locked cargo-deny" >&2
  exit 1
fi
scripts/licenses.sh --tools
if ! command -v qpdf >/dev/null 2>&1; then
  echo "check.sh: qpdf fehlt (Schritt \"Einbetten\"). Installation: brew install qpdf (Linux: apt install qpdf)" >&2
  exit 1
fi
if [ "$(uname -s)" = "Darwin" ]; then
  if ! xcodebuild -version >/dev/null 2>&1; then
    echo "check.sh: xcodebuild läuft nicht. Xcode aus dem App Store installieren, bei installiertem Xcode: sudo xcode-select -s /Applications/Xcode.app" >&2
    exit 1
  fi
  if ! command -v swiftc >/dev/null 2>&1; then
    echo "check.sh: swiftc fehlt. Installation: Xcode bzw. die Command Line Tools (xcode-select --install)." >&2
    exit 1
  fi
  if ! command -v xcodegen >/dev/null 2>&1; then
    echo "check.sh: xcodegen fehlt. Installation: brew install xcodegen" >&2
    exit 1
  fi
fi

step() {
  local name="$1"
  shift
  echo "==> $name"
  local rc=0
  "$@" || rc=$?
  if [ "$rc" -ne 0 ]; then
    echo "check.sh: Schritt \"$name\" fehlgeschlagen (Exit $rc)." >&2
    exit "$rc"
  fi
}

# Anzahl der Warnungen von qpdf --check für eine Datei; Exit 1, wenn qpdf Fehler findet.
qpdf_warnings() {
  local out rc=0
  out=$(qpdf --check "$1" 2>&1) || rc=$?
  if [ "$rc" -ne 0 ] && [ "$rc" -ne 3 ]; then
    echo "$out" >&2
    return 1
  fi
  printf '%s\n' "$out" | grep -c '^WARNING' || true
}

# Einbetten (docs/einbetten.md): alle Arten in eine Kopie, zweimal ins Original und eine
# Hervorhebung in jede Korpus-Datei, dann qpdf --check je Datei. Eine Korpus-Kopie darf
# nicht mehr Warnungen haben als ihr Original.
check_embedding() {
  local out="$PWD/target/einbetten" copy original want got bad=0
  rm -rf "$out"
  AMISCARA_EMBED_OUT="$out" cargo test -p annotate-pdfwrite --test corpus --locked -- --ignored || return 1
  AMISCARA_EMBED_OUT="$out" cargo test -p annotate-core --lib --locked embed_copy_writes_every_kind || return 1
  AMISCARA_EMBED_OUT="$out" cargo test -p annotate-core --lib --locked embed_original_twice || return 1
  for copy in "$out/alle-arten.pdf" "$out/zweimal.pdf"; do
    if [ ! -f "$copy" ]; then
      echo "$copy fehlt." >&2
      return 1
    fi
    got=$(qpdf_warnings "$copy") || return 1
    if [ "$got" -ne 0 ]; then
      qpdf --check "$copy" >&2 || true
      bad=1
    fi
  done
  while IFS= read -r -d '' copy; do
    original="tests/corpus/pdf/${copy#"$out/corpus/"}"
    want=$(qpdf_warnings "$original") || return 1
    if ! got=$(qpdf_warnings "$copy"); then
      echo "qpdf: Fehler in $copy" >&2
      bad=1
    elif [ "$got" -gt "$want" ]; then
      echo "qpdf: $copy hat $got Warnungen, das Original $want." >&2
      qpdf --check "$copy" >&2 || true
      bad=1
    fi
  done < <(find "$out/corpus" -name '*.pdf' -print0)
  return "$bad"
}

# Kein Workflow darf bei Push oder PR starten: gebaut wird lokal.
check_workflows() {
  local bad=0 f hit
  shopt -s nullglob
  for f in .github/workflows/*.yml .github/workflows/*.yaml; do
    hit=$(awk '
      /^[^[:space:]#]/ { injobs = ($0 ~ /^jobs:/); inname = ($0 ~ /^name:/) }
      injobs || inname { next }
      { line = $0; sub(/#.*/, "", line) }
      line ~ /(^|[^[:alnum:]_-])(push|pull_request|pull_request_target)([^[:alnum:]_-]|$)/ {
        print FILENAME ":" FNR ": " $0
      }
    ' "$f")
    if [ -n "$hit" ]; then
      echo "$hit" >&2
      bad=1
    fi
  done
  shopt -u nullglob
  if [ "$bad" -ne 0 ]; then
    echo "Workflows dürfen nicht bei push oder pull_request starten." >&2
  fi
  return "$bad"
}

step "Workflows" check_workflows
step "fmt" cargo fmt --all --check
step "clippy" cargo clippy --workspace --all-targets --locked -- -D warnings
# Laden von PDFium mit einer Attrappe statt curl.
step "PDFium laden (Test)" python3 tools/pdfium/test_fetch.py
# Die Engine-Tests brauchen PDFium (vendor/pdfium-<paket>/lib).
step "PDFium" scripts/fetch-pdfium.sh
if [ "$(uname -s)" = "Darwin" ]; then
  step "Mac: Kern als XCFramework" scripts/build-ffi.sh debug
  step "Mac: Probelauf Swift-Anbindung" scripts/ffi-smoke.sh
  APP_PROJECT=apps/AmiscaraAnnotate/AmiscaraAnnotate.xcodeproj
  XCODE_DATA="${CARGO_TARGET_DIR:-target}/xcode"
  step "Mac: Xcode-Projekt erzeugen" xcodegen generate --quiet --spec apps/AmiscaraAnnotate/project.yml
  step "Mac: App testen" xcodebuild test -project "$APP_PROJECT" -scheme AmiscaraAnnotate \
    -destination platform=macOS -derivedDataPath "$XCODE_DATA" -quiet
  step "iPad: App bauen" xcodebuild build -project "$APP_PROJECT" -scheme AmiscaraAnnotate \
    -destination "generic/platform=iOS Simulator" -derivedDataPath "$XCODE_DATA" -quiet
  # PrivacyInfo.xcprivacy gegen die Aufrufe in App, PDFium und Sparkle (docs/release.md).
  step "Privacy Manifest: Tests" python3 tools/privacy/test_check.py
  step "Mac: Privacy Manifest" python3 tools/privacy/check.py "$XCODE_DATA/Build/Products/Debug/Amiscara Annotate.app"
  step "iPad: Privacy Manifest" python3 tools/privacy/check.py "$XCODE_DATA/Build/Products/Debug-iphonesimulator/Amiscara Annotate.app"
fi
step "test" cargo test --workspace --locked
# Der Korpus (rund 80 MB) wird beim ersten Lauf geladen, siehe tests/corpus/README.md.
step "Korpus laden" scripts/fetch-corpus.sh
step "Korpus" cargo test -p annotate-engine --test corpus --locked -- --ignored
# Einlesen der Annotationen der Korpus-PDFs (Datenkonzept 5.4, docs/store.md).
step "Korpus einlesen" cargo test -p annotate-core --lib --locked corpus_annotations -- --ignored
# Einbetten in Kopien, geprüft mit qpdf (docs/einbetten.md).
step "Einbetten" check_embedding
# Anker auf Korpusseiten gegen feste Werte (tests/corpus/anchors.json, docs/anker.md).
step "Anker-Korpus" cargo test -p annotate-anchor --test corpus --locked -- --ignored
# Messtest des Index: 500 erzeugte Dokumente, jede Suche unter 200 ms (docs/index.md).
step "Index-Messtest" cargo test -p annotate-index --release --test bench --locked -- --ignored
# Hilfsmittel des Praxistests über Nextcloud (docs/praxistest-nextcloud.md).
step "Praxistest-Skript" python3 tools/sync/praxistest.py selbsttest
# Update-Feed, Webseiten und Ablauf der Veröffentlichung mit Attrappen (docs/release.md).
step "Release-Skripte" python3 tools/release/test_release.py
# Eingecheckte Lizenzliste der App gegen die Bibliotheken (docs/app.md, Abschnitt „Lizenzen“).
step "Lizenzskript" python3 tools/licenses/test_build.py
step "Lizenzen" scripts/licenses.sh --check
step "deny" cargo deny --locked check

echo "Alle Prüfungen bestanden."
