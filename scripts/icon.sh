#!/usr/bin/env bash
# Erzeugt das App-Icon: Entwürfe (--konzepte) oder alle Formate für Mac, iPad und Desktop.
# Aufruf: scripts/icon.sh [--konzepte]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ICON="$ROOT/design/icon"
KONZEPTE=0

case "${1:-}" in
  "") ;;
  --konzepte) KONZEPTE=1 ;;
  *)
    echo "icon.sh: unbekannte Option $1" >&2
    exit 1
    ;;
esac

fehlt() {
  echo "Fehlt: $1 ($2)" >&2
  exit 1
}

command -v python3 >/dev/null 2>&1 || fehlt python3 "brew install python"
command -v rsvg-convert >/dev/null 2>&1 || fehlt rsvg-convert "brew install librsvg"

if [[ $KONZEPTE -eq 1 ]]; then
  python3 "$ICON/build.py" --konzepte
  rsvg-convert "$ICON/konzepte/overview.svg" -o "$ICON/konzepte/overview.png"
  rsvg-convert "$ICON/konzepte/logo.svg" -o "$ICON/konzepte/logo.png"
  echo "Übersicht: $ICON/konzepte/overview.png"
  exit 0
fi

command -v npx >/dev/null 2>&1 || fehlt npx "brew install node"
ICTOOL="$(xcode-select -p)/../Applications/Icon Composer.app/Contents/Executables/ictool"
[[ -x "$ICTOOL" ]] || fehlt ictool "Xcode ab Version 26 installieren"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

python3 "$ICON/build.py"

# Desktop-Icons (Windows und Linux, V2) aus dem flachen Icon
rsvg-convert -w 1024 -h 1024 "$ICON/icon.svg" -o "$TMP/icon.png"
# Erst in ein Temp-Verzeichnis, damit ein Fehler (z. B. ohne Netz) die eingecheckten Icons nicht löscht.
# Feste Version, weil npx den Code ohne Rückfrage ausführt.
npx --yes @tauri-apps/cli@2.12.4 icon "$TMP/icon.png" -o "$TMP/desktop"
# Mobile und Store-Formate braucht die Desktop-Hülle nicht: iPad aus apple/, Android folgt mit V3.
rm -rf "$TMP/desktop/android" "$TMP/desktop/ios"
rm -f "$TMP"/desktop/Square*.png "$TMP/desktop/StoreLogo.png"
rm -rf "$ICON/desktop"
mv "$TMP/desktop" "$ICON/desktop"
# Webseiten der App (docs/release.md, Abschnitt „Webseiten“)
cp "$ICON/desktop/icon.png" "$ROOT/site/icon.png"

# Vorschauen
rsvg-convert "$ICON/preview-sizes.svg" -o "$ICON/preview-sizes.png"
rsvg-convert "$ICON/preview-large.svg" -o "$ICON/preview-large.png"
for r in Default Dark TintedLight; do
  "$ICTOOL" "$ICON/apple/AppIcon.icon" --export-image --output-file "$TMP/$r.png" \
    --platform macOS --rendition "$r" --width 256 --height 256 --scale 1
done
cat > "$TMP/montage.svg" <<'SVG'
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="828" height="296">
<rect width="828" height="296" fill="#808080"/>
<image xlink:href="Default.png" x="20" y="20" width="256" height="256"/>
<image xlink:href="Dark.png" x="286" y="20" width="256" height="256"/>
<image xlink:href="TintedLight.png" x="552" y="20" width="256" height="256"/>
</svg>
SVG
rsvg-convert "$TMP/montage.svg" -o "$ICON/preview-appicon.png"
echo "Fertig: $ICON"
