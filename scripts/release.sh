#!/usr/bin/env bash
# Baut die Mac-App als Universal-Programm, signiert sie mit Developer ID, lässt sie von Apple
# notarisieren und schreibt Zip und Update-Feed nach target/release-app (docs/release.md).
# Veröffentlicht nichts, das macht scripts/publish.sh.
#
#   scripts/release.sh                   bauen, notarisieren, prüfen
#   scripts/release.sh --install         danach nach /Applications kopieren
#   scripts/release.sh --skip-notarize   nur bauen und signieren: Probelauf, nicht zum Weitergeben
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/apple-common.sh
source scripts/apple-common.sh
export PATH="$HOME/.cargo/bin:$PATH"

install=0
notarize=1
case "${1:-}" in
  "") ;;
  --install) install=1 ;;
  --skip-notarize) notarize=0 ;;
  *) die "Aufruf: scripts/release.sh [--install | --skip-notarize]" ;;
esac
[ "$#" -le 1 ] || die "höchstens ein Argument (--install oder --skip-notarize)."
[ "$(uname -s)" = "Darwin" ] || die "läuft nur auf macOS."
for tool in cargo xcodebuild xcodegen python3 curl; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool fehlt (README.md, Abschnitt Setup)."
done

# --- Vorbedingungen, bevor gebaut wird ---
step "Vorbedingungen"
read_version
require_feed_url
notes="docs/versionshinweise/$version.md"
cargo_version=$(sed -nE 's/^version = "(.*)"$/\1/p' Cargo.toml | head -1)
[ "$cargo_version" = "$version" ] || die "Version verschieden: Cargo.toml $cargo_version, $spec $version."
grep -q '[^[:space:]]' "$notes" 2>/dev/null || die "$notes fehlt oder ist leer: kurze Hinweise für Nutzer schreiben."
if [ "$notarize" -eq 1 ]; then
  require_sparkle_key
  require_site_live
  require_clean_tree
  grep -qE "^### ${version//./\\.}(\$|[ ,])" docs/messwerte.md \
    || die "docs/messwerte.md hat keinen Abschnitt für $version: scripts/bench.sh --bericht starten und einchecken."
  git rev-parse -q --verify "refs/tags/$tag" >/dev/null && die "Tag $tag gibt es schon (docs/release.md, Abschnitt Abgebrochen)."
  rc=0
  git ls-remote --exit-code origin "refs/tags/$tag" >/dev/null || rc=$?
  case "$rc" in
    0) die "Tag $tag gibt es schon auf origin (docs/release.md, Abschnitt Abgebrochen)." ;;
    2) ;;
    *) die "origin ist nicht erreichbar, Tag $tag nicht geprüft." ;;
  esac
  live=$(live_build) || die "Der veröffentlichte Feed ließ sich nicht lesen: $(feed_url)"
  tagged=$(highest_tagged_build) || die "Die Tags von origin ließen sich nicht laden."
  for before in $live $tagged; do
    [ "$build" -gt "$before" ] \
      || die "Build $build ist nicht höher als der veröffentlichte ($before): scripts/bump-build.sh starten und einchecken."
  done
fi
require_identity "Developer ID Application"
if [ "$notarize" -eq 1 ]; then
  read_notary_auth
  xcrun notarytool history "${notary_auth[@]}" >/dev/null 2>&1 \
    || die "notarytool kann sich nicht anmelden (docs/release.md, Schritt 2)."
fi
scripts/licenses.sh --check

commit=$(git rev-parse HEAD)
[ "$notarize" -eq 1 ] || archive="$archive-unnotarized"
out=$release_out
rm -rf "$out"
mkdir -p "$out"
step "Amiscara Annotate $version (Build $build), Commit ${commit:0:7}"

# --- Bauen ---
step "PDFium, Kern und Xcode-Projekt"
scripts/fetch-pdfium.sh
scripts/build-ffi.sh release
(cd "$(dirname "$spec")" && xcodegen generate --quiet)

project=(-project apps/AmiscaraAnnotate/AmiscaraAnnotate.xcodeproj -scheme AmiscaraAnnotate)
xcodebuild -resolvePackageDependencies "${project[@]}" -derivedDataPath "$out/derived" -quiet
got=$(git -C "$out/derived/SourcePackages/checkouts/Sparkle" rev-parse HEAD)
[ "$got" = "$sparkle_commit" ] \
  || die "Sparkle kommt aus Commit $got, erwartet $sparkle_commit. Nach einem Wechsel der Version sparkle_commit in scripts/apple-common.sh nachziehen, sonst den fremden Tag prüfen."

step "Archiv"
xcodebuild archive "${project[@]}" \
  -configuration Release -destination 'generic/platform=macOS' -derivedDataPath "$out/derived" \
  -archivePath "$out/AmiscaraAnnotate.xcarchive" -xcconfig scripts/Signing-DeveloperID.xcconfig -quiet

step "Export mit Developer ID"
xcodebuild -exportArchive -archivePath "$out/AmiscaraAnnotate.xcarchive" \
  -exportOptionsPlist scripts/ExportOptions.plist -exportPath "$out/export" -quiet
app="$out/export/Amiscara Annotate.app"

# --- Pfade dieses Macs ---
# Sie verraten den Benutzernamen (#346). scripts/build-ffi.sh bildet die von Rust ab.
rc=0
found=$(LC_ALL=C grep -rlaF -- "$HOME/" "$app") || rc=$?
case "$rc" in
  0) die "Pfade unter $HOME stehen noch in:"$'\n'"$found" ;;
  1) ;;
  *) die "$app ließ sich nicht nach Pfaden durchsuchen." ;;
esac

# --- Signaturen ---
step "Signaturen"
codesign --verify --deep --strict "$app"
checked=0
while IFS= read -r -d '' file; do
  kind=$(file -b "$file")
  [[ "$kind" == *Mach-O* ]] || continue
  info=$(codesign -dv --verbose=4 "$file" 2>&1) || die "nicht signiert: $file"
  grep -q '^Authority=Developer ID Application' <<<"$info" || die "nicht mit Developer ID signiert: $file"
  grep -q "^TeamIdentifier=$team\$" <<<"$info" || die "anderes Team: $file"
  grep -q '^Timestamp=' <<<"$info" || die "ohne Zeitstempel signiert: $file"
  archs=" $(lipo -archs "$file") "
  [[ "$archs" == *" arm64 "* && "$archs" == *" x86_64 "* ]] || die "nicht für arm64 und x86_64: $file ($archs)"
  if [[ "$kind" == *executable* ]]; then
    grep -q '^CodeDirectory.*flags=.*runtime' <<<"$info" || die "ohne gehärtete Laufzeit: $file"
    entitlements=$(codesign -d --entitlements - --xml "$file" 2>/dev/null || true)
    [[ "$entitlements" != *get-task-allow* ]] || die "mit Entitlement get-task-allow: $file"
  fi
  checked=$((checked + 1))
done < <(find "$app" -type f -print0)
[ "$checked" -gt 0 ] || die "keine Programme in $app gefunden."
echo "$checked Programme und Bibliotheken geprüft"
python3 tools/privacy/check.py "$app"

# --- Notarisieren ---
if [ "$notarize" -eq 1 ]; then
  step "Notarisierung (wartet auf Apple)"
  ditto -c -k --keepParent "$app" "$out/notarize.zip"
  rc=0
  xcrun notarytool submit "$out/notarize.zip" "${notary_auth[@]}" --wait --output-format json \
    >"$out/notarize.json" || rc=$?
  result() { python3 -c 'import json, sys; print(json.load(open(sys.argv[1])).get(sys.argv[2], ""))' "$out/notarize.json" "$1" 2>/dev/null || true; }
  if [ "$(result status)" != Accepted ]; then
    id=$(result id)
    [ -z "$id" ] || xcrun notarytool log "$id" "${notary_auth[@]}" "$out/notarize-log.json" >/dev/null || true
    die "Notarisierung nicht angenommen (Status: $(result status), Exit $rc), Einzelheiten in $out/notarize.json und $out/notarize-log.json."
  fi
  rm -f "$out/notarize.zip"
  xcrun stapler staple "$app"
  xcrun stapler validate "$app"
  spctl -a -vvv -t exec "$app"
fi

zip="$out/$archive.zip"
ditto -c -k --keepParent "$app" "$zip"

if [ "$notarize" -eq 0 ]; then
  step "Fertig, nicht notarisiert und nur für diesen Mac: $zip"
  exit 0
fi

step "Update-Feed"
scripts/sparkle-feed.sh "$zip"
require_clean_tree
[ "$(git rev-parse HEAD)" = "$commit" ] || die "HEAD hat sich während des Baus geändert, bitte neu starten."
# publish.sh gibt nur frei, was aus dem Stand von main gebaut ist.
echo "$commit" >"$out/commit"

if [ "$install" -eq 1 ]; then
  step "Installieren nach /Applications"
  target="/Applications/Amiscara Annotate.app"
  ! pgrep -qf "^$target/Contents/MacOS/" || die "Amiscara Annotate läuft. Beenden und von Hand kopieren: $app"
  rm -rf "$target.neu"
  ditto "$app" "$target.neu"
  rm -rf "$target"
  mv "$target.neu" "$target"
fi

step "Fertig: $zip. Ausprobieren, dann scripts/publish.sh"
