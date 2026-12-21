#!/usr/bin/env bash
# Lädt PDFium in der Version aus vendor/pdfium.lock und prüft die Prüfsummen.
# Mac und iPad: eigener Bau (scripts/build-pdfium.sh) als Release im eigenen Repo, geladen mit gh.
# Linux: Pakete für die Engine-Tests aus der Quelle im Lock, geladen mit curl.
# macOS: alle Pakete, dazu vendor/pdfium.xcframework (macOS, iOS-Gerät, iOS-Simulator).
# Linux: nur das Paket für die eigene Architektur, für die Tests der Engine.
set -euo pipefail

usage() {
  cat <<USAGE
Aufruf: scripts/fetch-pdfium.sh

Lädt die Pakete aus vendor/pdfium.lock nach vendor/download, prüft sha256
und entpackt sie nach vendor/pdfium-<paket>. Auf macOS alle Pakete und dazu
vendor/pdfium.xcframework, auf Linux nur pdfium-linux-<arm64|x64>.
USAGE
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
  "") ;;
  *) usage >&2; exit 1 ;;
esac

os=$(uname -s)
case "$os" in
  Darwin) tools="curl tar shasum xcodebuild install_name_tool codesign plutil diff cmp sed python3" ;;
  Linux) tools="curl tar diff cmp sed" ;;
  *)
    echo "fetch-pdfium.sh läuft nur auf macOS und Linux." >&2
    exit 1
    ;;
esac

for tool in $tools; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "fetch-pdfium.sh: $tool fehlt." >&2
    exit 1
  fi
done

if command -v shasum >/dev/null 2>&1; then
  sha_of() { shasum -a 256 "$1" | cut -d' ' -f1; }
elif command -v sha256sum >/dev/null 2>&1; then
  sha_of() { sha256sum "$1" | cut -d' ' -f1; }
else
  echo "fetch-pdfium.sh: shasum oder sha256sum fehlt." >&2
  exit 1
fi

linux_pkg=""
if [ "$os" = "Linux" ]; then
  case "$(uname -m)" in
    aarch64 | arm64) linux_pkg='linux-arm64' ;;
    x86_64) linux_pkg='linux-x64' ;;
    *)
      echo "fetch-pdfium.sh: Architektur $(uname -m) wird nicht unterstützt." >&2
      exit 1
      ;;
  esac
fi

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
# Ein release gilt für alle folgenden asset-Zeilen.
tag=""
version=""
commit=""
release_repo=""
release_tag=""
assets=()
sums=()
repos=()
tags=()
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
    version)
      [ "$#" -eq 2 ] || die "$lock:$n: erwartet 'version <MAJOR.MINOR.BUILD.PATCH>'."
      [ -z "$version" ] || die "$lock:$n: version doppelt."
      [[ "$2" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "$lock:$n: ungültige version '$2'."
      version=$2
      ;;
    commit)
      [ "$#" -eq 2 ] || die "$lock:$n: erwartet 'commit <sha1>'."
      [ -z "$commit" ] || die "$lock:$n: commit doppelt."
      [[ "$2" =~ ^[0-9a-f]{40}$ ]] || die "$lock:$n: ungültiger commit '$2'."
      commit=$2
      ;;
    release)
      [ "$#" -eq 3 ] || die "$lock:$n: erwartet 'release <owner/repo> <release-tag>'."
      [[ "$2" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "$lock:$n: ungültiges Repo '$2'."
      release_repo=$2
      [[ "$3" =~ ^[A-Za-z0-9_.][A-Za-z0-9_./-]*$ ]] || die "$lock:$n: ungültiger Release-Tag '$3'."
      release_tag=$3
      ;;
    asset)
      [ "$#" -eq 3 ] || die "$lock:$n: erwartet 'asset <name> <sha256>'."
      [ -n "$release_repo" ] || die "$lock:$n: asset vor dem ersten release."
      [[ "$2" =~ ^pdfium-[a-z0-9-]+\.tgz$ ]] || die "$lock:$n: ungültiger Dateiname '$2'."
      [[ "$3" =~ ^[0-9a-f]{64}$ ]] || die "$lock:$n: ungültige sha256 für $2."
      assets+=("$2")
      sums+=("$3")
      repos+=("$release_repo")
      tags+=("$release_tag")
      ;;
    *) die "$lock:$n: unbekannter Eintrag '$1'." ;;
  esac
done <"$lock"
[ -n "$tag" ] || die "$lock: tag fehlt."
[ -n "$version" ] || die "$lock: version fehlt."
[ -n "$commit" ] || die "$lock: commit fehlt."
[ "${#assets[@]}" -gt 0 ] || die "$lock: kein asset."

build_no=${tag##*/}
[ "$(echo "$version" | cut -d. -f3)" = "$build_no" ] || die "$lock: version $version passt nicht zu $tag."

# Eigene Pakete kommen aus dem eigenen Repo, alle anderen Quellen sind fremde Bauten.
own_repo=toolwerk/amiscara-annotate

# Auf Linux nur das eigene Paket.
wanted() { # <asset>
  [ -z "$linux_pkg" ] || [ "$1" = "pdfium-$linux_pkg.tgz" ]
}

# --- Laden und prüfen ---
mkdir -p "$download"
for i in "${!assets[@]}"; do
  name=${assets[$i]}
  want=${sums[$i]}
  wanted "$name" || continue
  file=$download/$name
  if [ -f "$file" ] && [ "$(sha_of "$file")" = "$want" ]; then
    echo "$name: vorhanden"
    continue
  fi
  [ -f "$file" ] && echo "$name: Prüfsumme weicht ab, lade neu"
  repo=${repos[$i]}
  rtag=${tags[$i]}
  tmp=$(mktemp "$download/.tmp.XXXXXX")
  if [ "$repo" = "$own_repo" ]; then
    # Das Repo ist privat: Download mit der Anmeldung von gh.
    command -v gh >/dev/null 2>&1 || { rm -f "$tmp"; die "gh fehlt, für $name aus $repo nötig: brew install gh"; }
    gh auth status --hostname github.com --active >/dev/null 2>&1 || { rm -f "$tmp"; die "gh ist nicht angemeldet, für $name aus $repo nötig: gh auth login"; }
    echo "$name: lade $repo, Release $rtag"
    if ! gh release download "$rtag" -R "$repo" -p "$name" -O "$tmp" --clobber; then
      rm -f "$tmp"
      die "$name: Download fehlgeschlagen."
    fi
  else
    url="https://github.com/$repo/releases/download/${rtag//\//%2F}/$name"
    echo "$name: lade $url"
    if ! curl -fsSL --retry 3 -o "$tmp" "$url"; then
      rm -f "$tmp"
      die "$name: Download fehlgeschlagen."
    fi
  fi
  got=$(sha_of "$tmp")
  if [ "$got" != "$want" ]; then
    rm -f "$tmp"
    die "$name: Prüfsumme falsch. erwartet $want, erhalten $got."
  fi
  mv "$tmp" "$file"
done

# --- Entpacken und prüfen ---
# Lizenztexte vergleichen: dieselben Dateien, Inhalt gleich nach Entfernen von "// " am Zeilenanfang
# (die Linux-Pakete liefern den PDFium-Lizenztext ohne Kommentarzeichen).
same_license_text() { # <a> <b>
  cmp -s <(LC_ALL=C sed -E 's#^// ?##' "$1") <(LC_ALL=C sed -E 's#^// ?##' "$2")
}
same_licenses() { # <paket-dir>
  local dir=$1 f
  same_license_text "$dir/LICENSE" third_party/pdfium/LICENSE || return 1
  [ -d "$dir/licenses" ] || return 1
  [ "$(cd "$dir/licenses" && LC_ALL=C find . -type f | LC_ALL=C sort)" \
    = "$(cd third_party/pdfium/licenses && LC_ALL=C find . -type f | LC_ALL=C sort)" ] || return 1
  while IFS= read -r f; do
    same_license_text "$dir/licenses/$f" "third_party/pdfium/licenses/$f" || return 1
  done < <(cd "$dir/licenses" && LC_ALL=C find . -type f | LC_ALL=C sort)
}
# Lizenztexte nur bei eigenen Paketen: third_party/pdfium beschreibt den eigenen Bau.
extract() { # <suffix> <asset> <repo>
  local dir=$vendor/pdfium-$1
  rm -rf "$dir"
  mkdir -p "$dir"
  tar xzf "$download/$2" -C "$dir"
  grep -qx "BUILD=$build_no" "$dir/VERSION" || die "$2: BUILD in VERSION passt nicht zu $tag."
  grep -qx 'pdf_enable_v8 = false' "$dir/args.gn" || die "$2: V8 ist nicht aus."
  grep -qx 'pdf_enable_xfa = false' "$dir/args.gn" || die "$2: XFA ist nicht aus."
  [ "$3" = "$own_repo" ] || return 0
  same_licenses "$dir" \
    || die "$2: Lizenztexte weichen von third_party/pdfium ab. Kopie nachziehen, siehe third_party/pdfium/README.md."
}
mac= ; dev= ; sim= ; linux=
for i in "${!assets[@]}"; do
  wanted "${assets[$i]}" || continue
  case "${assets[$i]}" in
    pdfium-mac-univ.tgz) extract mac-univ "${assets[$i]}" "${repos[$i]}"; mac=$vendor/pdfium-mac-univ ;;
    pdfium-ios-device-arm64.tgz) extract ios-device-arm64 "${assets[$i]}" "${repos[$i]}"; dev=$vendor/pdfium-ios-device-arm64 ;;
    pdfium-ios-simulator-arm64.tgz) extract ios-simulator-arm64 "${assets[$i]}" "${repos[$i]}"; sim=$vendor/pdfium-ios-simulator-arm64 ;;
    pdfium-linux-arm64.tgz) extract linux-arm64 "${assets[$i]}" "${repos[$i]}"; [ "$linux_pkg" = linux-arm64 ] && linux=$vendor/pdfium-linux-arm64 ;;
    pdfium-linux-x64.tgz) extract linux-x64 "${assets[$i]}" "${repos[$i]}"; [ "$linux_pkg" = linux-x64 ] && linux=$vendor/pdfium-linux-x64 ;;
    *) die "${assets[$i]}: unbekanntes Paket." ;;
  esac
done

if [ "$os" = "Linux" ]; then
  [ -n "$linux" ] || die "$lock: pdfium-$linux_pkg.tgz erforderlich."
  [ -f "$linux/lib/libpdfium.so" ] || die "pdfium-$linux_pkg.tgz: lib/libpdfium.so fehlt."
  echo "PDFium: $tag ($linux_pkg)"
  echo "Bibliothek: $linux/lib/libpdfium.so"
  exit 0
fi

[ -n "$mac" ] && [ -n "$dev" ] && [ -n "$sim" ] || die "$lock: mac-univ, ios-device-arm64 und ios-simulator-arm64 erforderlich."

# --- macOS-Framework aus der Dylib ---
rm -rf "$build"
mkdir -p "$build"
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
  <string>net.staude.amiscara.annotate.pdfium</string>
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
  <string>15.0</string>
</dict>
</plist>
PLIST
plutil -lint "$fw/Versions/A/Resources/Info.plist" >/dev/null
ln -s A "$fw/Versions/Current"
ln -s Versions/Current/pdfium "$fw/pdfium"
ln -s Versions/Current/Resources "$fw/Resources"
install_name_tool -id @rpath/pdfium.framework/Versions/A/pdfium "$fw/Versions/A/pdfium"
# Angaben für Apple (tools/privacy/check.py): Das Manifest der App gilt nicht für PDFium.
privacy=third_party/pdfium/PrivacyInfo.xcprivacy
plutil -lint "$privacy" >/dev/null
cp "$privacy" "$fw/Versions/A/Resources/"
codesign --force --sign - "$fw"

# iOS: Kopien, damit die geprüften Pakete unverändert bleiben. Unsigniert, die App signiert beim Einbetten.
ios_framework() { # <paket-dir> <name>
  mkdir -p "$build/$2"
  cp -R "$1/lib/pdfium.framework" "$build/$2/"
  cp "$privacy" "$build/$2/pdfium.framework/"
}
ios_framework "$dev" ios-device
ios_framework "$sim" ios-simulator

# --- XCFramework ---
rm -rf "$xcf"
xcodebuild -create-xcframework \
  -framework "$fw" \
  -framework "$build/ios-device/pdfium.framework" \
  -framework "$build/ios-simulator/pdfium.framework" \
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
