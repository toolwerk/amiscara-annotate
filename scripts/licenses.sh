#!/usr/bin/env bash
# Erzeugt die Liste der Lizenzen für „Über“ in der App
# (apps/AmiscaraAnnotate/AmiscaraAnnotate/Resources/licenses.json) aus cargo about,
# third_party/pdfium, third_party/rust und third_party/swift (docs/app.md, Abschnitt „Lizenzen“).
# Aufruf: scripts/licenses.sh [--check | --tools]
#   --check: nur vergleichen, Exit 1 bei Abweichung
#   --tools: nur prüfen, ob cargo-about in der richtigen Version da ist
set -euo pipefail

CHECK=0
TOOLS=0
case "${1:-}" in
  "") ;;
  --check) CHECK=1 ;;
  --tools) TOOLS=1 ;;
  *) echo "Aufruf: scripts/licenses.sh [--check | --tools]" >&2; exit 1 ;;
esac
if [ "$#" -gt 1 ]; then
  echo "licenses.sh: höchstens ein Argument (--check oder --tools)." >&2
  exit 1
fi

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

# Eine andere Version kann Texte anders erkennen, dann wiche die Liste ohne Grund ab.
ABOUT_VERSION=0.9.3
if [ "$(cargo about --version 2>/dev/null || true)" != "cargo-about $ABOUT_VERSION" ]; then
  echo "licenses.sh: cargo-about $ABOUT_VERSION fehlt. Installation: cargo install --locked cargo-about --version $ABOUT_VERSION --features cli" >&2
  exit 1
fi
if [ "$TOOLS" -eq 1 ]; then
  exit 0
fi

TARGET=apps/AmiscaraAnnotate/AmiscaraAnnotate/Resources/licenses.json
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

cargo about generate -m crates/annotate-ffi/Cargo.toml -c about.toml --format json --locked --fail \
  > "$WORK/about.json"
python3 tools/licenses/build.py "$WORK/about.json" "$WORK/licenses.json"

if [ "$CHECK" -eq 1 ]; then
  if ! cmp -s "$WORK/licenses.json" "$TARGET"; then
    diff "$TARGET" "$WORK/licenses.json" | cut -c1-160 | head -20 >&2 || true
    echo "licenses.sh: $TARGET passt nicht mehr zu den Bibliotheken. scripts/licenses.sh starten und das Ergebnis einchecken." >&2
    exit 1
  fi
  echo "Lizenzliste aktuell."
else
  mkdir -p "$(dirname "$TARGET")"
  cp "$WORK/licenses.json" "$TARGET"
  echo "Lizenzliste geschrieben: $TARGET"
fi
