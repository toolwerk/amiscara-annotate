#!/usr/bin/env bash
# Lädt PDFium (bblanchon/pdfium-binaries) in der Version aus vendor/pdfium.lock,
# prüft die Prüfsummen und baut vendor/pdfium.xcframework (macOS, iOS-Gerät, iOS-Simulator).
set -euo pipefail

usage() {
  cat <<USAGE
Aufruf: scripts/fetch-pdfium.sh

Lädt die Pakete aus vendor/pdfium.lock nach vendor/download, prüft sha256,
entpackt sie und baut vendor/pdfium.xcframework. Läuft nur auf macOS.
USAGE
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
  "") ;;
  *) usage >&2; exit 1 ;;
esac

if [ "$(uname -s)" != "Darwin" ]; then
  echo "fetch-pdfium.sh läuft nur auf macOS." >&2
  exit 1
fi

for tool in curl tar shasum xcodebuild install_name_tool codesign plutil diff python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "fetch-pdfium.sh: $tool fehlt." >&2
    exit 1
  fi
done

cd "$(dirname "$0")/.."
root=$PWD
lock=vendor/pdfium.lock
vendor=$root/vendor
download=$vendor/download
build=$vendor/build
xcf=$vendor/pdfium.xcframework

die() {
  echo "fetch-pdfium.sh: $*" >&2
  exit 1
}

[ -f "$lock" ] || die "$lock fehlt."

# --- Lock lesen ---
tag=""
assets=()
sums=()
n=0
while IFS= read -r line || [ -n "$line" ]; do
  n=$((n + 1))
  line=${line%%#*}
  # shellcheck disable=SC2086
  set -- $line
  [ "$#" -eq 0 ] && continue
  case "$1" in
    tag)
      [ "$#" -eq 2 ] || die "$lock:$n: erwartet 'tag <release-tag>'."
      [ -z "$tag" ] || die "$lock:$n: tag doppelt."
      tag=$2
      ;;
    asset)
      [ "$#" -eq 3 ] || die "$lock:$n: erwartet 'asset <name> <sha256>'."
      [[ "$2" =~ ^pdfium-[a-z0-9-]+\.tgz$ ]] || die "$lock:$n: ungültiger Dateiname '$2'."
      [[ "$3" =~ ^[0-9a-f]{64}$ ]] || die "$lock:$n: ungültige sha256 für $2."
      assets+=("$2")
      sums+=("$3")
      ;;
    *) die "$lock:$n: unbekannter Eintrag '$1'." ;;
  esac
done <"$lock"
[ -n "$tag" ] || die "$lock: tag fehlt."
[ "${#assets[@]}" -gt 0 ] || die "$lock: kein asset."

build_no=${tag##*/}
sha_of() { shasum -a 256 "$1" | cut -d' ' -f1; }

# --- Laden und prüfen ---
mkdir -p "$download"
for i in "${!assets[@]}"; do
  name=${assets[$i]}
  want=${sums[$i]}
  file=$download/$name
  if [ -f "$file" ] && [ "$(sha_of "$file")" = "$want" ]; then
    echo "$name: vorhanden"
    continue
  fi
  [ -f "$file" ] && echo "$name: Prüfsumme weicht ab, lade neu"
  url="https://github.com/bblanchon/pdfium-binaries/releases/download/${tag//\//%2F}/$name"
  echo "$name: lade $url"
  tmp=$(mktemp "$download/.tmp.XXXXXX")
  if ! curl -fsSL --retry 3 -o "$tmp" "$url"; then
    rm -f "$tmp"
    die "$name: Download fehlgeschlagen."
  fi
  got=$(sha_of "$tmp")
  if [ "$got" != "$want" ]; then
    rm -f "$tmp"
    die "$name: Prüfsumme falsch. erwartet $want, erhalten $got."
  fi
  mv "$tmp" "$file"
done

# --- Entpacken und prüfen ---
rm -rf "$build"
mkdir -p "$build"
extract() { # <suffix> <asset>
  local dir=$vendor/pdfium-$1
  rm -rf "$dir"
  mkdir -p "$dir"
  tar xzf "$download/$2" -C "$dir"
  grep -qx "BUILD=$build_no" "$dir/VERSION" || die "$2: BUILD in VERSION passt nicht zu $tag."
  grep -qx 'pdf_enable_v8 = false' "$dir/args.gn" || die "$2: V8 ist nicht aus."
  grep -qx 'pdf_enable_xfa = false' "$dir/args.gn" || die "$2: XFA ist nicht aus."
  if ! diff -q "$dir/LICENSE" third_party/pdfium/LICENSE >/dev/null \
    || ! diff -rq "$dir/licenses" third_party/pdfium/licenses >/dev/null; then
    die "$2: Lizenztexte weichen von third_party/pdfium ab. Kopie nachziehen, siehe third_party/pdfium/README.md."
  fi
}
mac= ; dev= ; sim=
for i in "${!assets[@]}"; do
  case "${assets[$i]}" in
    pdfium-mac-univ.tgz) extract mac-univ "${assets[$i]}"; mac=$vendor/pdfium-mac-univ ;;
    pdfium-ios-device-arm64.tgz) extract ios-device-arm64 "${assets[$i]}"; dev=$vendor/pdfium-ios-device-arm64 ;;
    pdfium-ios-simulator-arm64.tgz) extract ios-simulator-arm64 "${assets[$i]}"; sim=$vendor/pdfium-ios-simulator-arm64 ;;
    *) die "${assets[$i]}: unbekanntes Paket." ;;
  esac
done
[ -n "$mac" ] && [ -n "$dev" ] && [ -n "$sim" ] || die "$lock: mac-univ, ios-device-arm64 und ios-simulator-arm64 erforderlich."

# --- macOS-Framework aus der Dylib ---
version=$(awk -F= '/^(MAJOR|MINOR|BUILD|PATCH)=/ { v[$1] = $2 } END { print v["MAJOR"] "." v["MINOR"] "." v["BUILD"] }' "$mac/VERSION")
fw=$build/macos/pdfium.framework
mkdir -p "$fw/Versions/A/Resources"
cp "$mac/lib/libpdfium.dylib" "$fw/Versions/A/pdfium"
cat >"$fw/Versions/A/Resources/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>pdfium</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.bblanchon.pdfium</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>pdfium</string>
  <key>CFBundlePackageType</key>
  <string>FMWK</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
</dict>
</plist>
PLIST
plutil -lint "$fw/Versions/A/Resources/Info.plist" >/dev/null
ln -s A "$fw/Versions/Current"
ln -s Versions/Current/pdfium "$fw/pdfium"
ln -s Versions/Current/Resources "$fw/Resources"
install_name_tool -id @rpath/pdfium.framework/Versions/A/pdfium "$fw/Versions/A/pdfium"
codesign --force --sign - "$fw"

# --- XCFramework ---
rm -rf "$xcf"
xcodebuild -create-xcframework \
  -framework "$fw" \
  -framework "$dev/lib/pdfium.framework" \
  -framework "$sim/lib/pdfium.framework" \
  -output "$xcf" >/dev/null

# xcodebuild ordnet AvailableLibraries von Lauf zu Lauf anders: sortieren, damit das Ergebnis gleich bleibt.
python3 -I - "$xcf/Info.plist" <<'PY'
import plistlib
import sys

path = sys.argv[1]
with open(path, "rb") as f:
    data = plistlib.load(f)
data["AvailableLibraries"].sort(key=lambda lib: lib["LibraryIdentifier"])
with open(path, "wb") as f:
    plistlib.dump(data, f, fmt=plistlib.FMT_XML)
PY

# --- Ausgabe ---
echo "PDFium: $tag ($version)"
echo "Slices:"
for s in "$xcf"/*/; do
  echo "  $(basename "$s")"
done
# Fingerprint über sortierte Pfade, Inhalte und Symlink-Ziele.
fingerprint=$(
  cd "$xcf"
  LC_ALL=C find . -mindepth 1 | LC_ALL=C sort | while IFS= read -r p; do
    if [ -L "$p" ]; then
      printf 'L %s -> %s\n' "$p" "$(readlink "$p")"
    elif [ -f "$p" ]; then
      printf 'F %s %s\n' "$p" "$(sha_of "$p")"
    else
      printf 'D %s\n' "$p"
    fi
  done | shasum -a 256 | cut -d' ' -f1
)
echo "Fingerprint: $fingerprint"
