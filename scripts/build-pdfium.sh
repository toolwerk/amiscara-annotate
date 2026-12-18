#!/usr/bin/env bash
# Baut PDFium aus den Quellen für macOS (arm64 und x86_64), iOS-Gerät und iOS-Simulator,
# in der Version aus vendor/pdfium.lock, ohne V8 und XFA. Ergebnis: drei Pakete in
# target/pdfium-build/ im Aufbau, den scripts/fetch-pdfium.sh erwartet, und je Paket
# die fertige asset-Zeile für den Lock. Ablauf in third_party/pdfium/README.md.
set -euo pipefail
# Feste Rechte für alle erzeugten Dateien, sonst hängen die Prüfsummen der Pakete von der umask ab.
umask 022

usage() {
  cat <<USAGE
Aufruf: scripts/build-pdfium.sh

Baut PDFium (Version aus vendor/pdfium.lock) für macOS und iOS und legt die
Pakete in target/pdfium-build/ ab. Die Quellen liegen außerhalb des Repos in
\${AMISCARA_PDFIUM_SRC:-\$HOME/Library/Caches/amiscara-pdfium} (rund 30 GB).
Nur auf macOS mit Xcode.
USAGE
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
  "") ;;
  *) usage >&2; exit 1 ;;
esac

die() {
  echo "build-pdfium.sh: $*" >&2
  exit 1
}

[ "$(uname -s)" = Darwin ] || die "läuft nur auf macOS."
for tool in git python3 xcodebuild xcrun lipo install_name_tool otool nm plutil shasum tar gzip; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool fehlt."
done

cd "$(dirname "$0")/.."
root=$PWD
lock=$root/vendor/pdfium.lock
patches=$root/third_party/pdfium/patches
out=$root/target/pdfium-build
src=${AMISCARA_PDFIUM_SRC:-$HOME/Library/Caches/amiscara-pdfium}

# --- Lock lesen: tag und version ---
# Jeder Schlüssel genau einmal, Prüfung der Werte wie in scripts/fetch-pdfium.sh.
for key in tag version commit; do
  [ "$(awk -v k="$key" '$1 == k' "$lock" | wc -l | tr -d ' ')" = 1 ] || die "$lock: $key fehlt oder ist doppelt."
done
tag=$(awk '$1 == "tag" { print $2 }' "$lock")
version=$(awk '$1 == "version" { print $2 }' "$lock")
pin=$(awk '$1 == "commit" { print $2 }' "$lock")
[[ "$pin" =~ ^[0-9a-f]{40}$ ]] || die "$lock: commit ist ungültig."
[ -n "$tag" ] || die "$lock: tag fehlt."
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "$lock: version fehlt oder ist ungültig."
[ "$(echo "$version" | cut -d. -f3)" = "${tag##*/}" ] || die "$lock: version $version passt nicht zu $tag."

# --- Quellen holen ---
# Der Ordner gehört diesem Skript: Es setzt die Checkouts darin hart zurück. Einen fremden,
# nicht leeren Ordner fasst es nicht an.
marker=.amiscara-pdfium-build
if [ -d "$src" ] && [ ! -f "$src/$marker" ] && [ -n "$(ls -A "$src")" ]; then
  die "$src ist nicht leer und nicht von build-pdfium.sh angelegt. Anderen Ordner in AMISCARA_PDFIUM_SRC wählen."
fi
mkdir -p "$src"
touch "$src/$marker"
cd "$src"
if [ ! -d depot_tools ]; then
  git clone https://chromium.googlesource.com/chromium/tools/depot_tools.git depot_tools
fi
export PATH="$src/depot_tools:$PATH"
export DEPOT_TOOLS_METRICS=0
cat >.gclient <<'GCLIENT'
solutions = [
  {
    "name": "pdfium",
    "url": "https://pdfium.googlesource.com/pdfium.git",
    "managed": False,
    "custom_deps": {},
    "custom_vars": {"checkout_configuration": "minimal"},
  },
]
target_os = ["mac", "ios"]
GCLIENT

# Frühere Patches zurücksetzen, bevor gclient synchronisiert.
reset_checkout() {
  local repo
  for repo in pdfium pdfium/build; do
    if [ -d "$repo/.git" ]; then
      git -C "$repo" reset -q --hard
      git -C "$repo" clean -qdf
    fi
  done
}
reset_checkout
# Direkt auf den Commit aus dem Lock: Nur dessen DEPS und Hooks laufen, auch wenn der Branch weiterläuft.
gclient sync -r "pdfium@$pin" --no-history --shallow
commit=$(git -C pdfium rev-parse HEAD)
echo "PDFium: $tag ($commit)"
[ "$commit" = "$pin" ] || die "Checkout steht auf $commit, der Lock nennt commit $pin."
git -C pdfium fetch -q --depth=1 origin "refs/heads/$tag" \
  && git -C pdfium merge-base --is-ancestor "$pin" FETCH_HEAD 2>/dev/null \
  || echo "Hinweis: commit $pin ist nicht als Vorfahr von $tag bestätigt (flacher Checkout oder anderer Branch)." >&2

# --- Patches ---
# third_party/pdfium/patches/<ziel>/*.patch, <ziel> ist pdfium oder build (pdfium/build).
for dir in pdfium build; do
  case "$dir" in
    pdfium) target=pdfium ;;
    build) target=pdfium/build ;;
  esac
  for patch in "$patches/$dir"/*.patch; do
    [ -f "$patch" ] || continue
    git -C "$target" apply --whitespace=nowarn "$patch" \
      || die "Patch $dir/$(basename "$patch") passt nicht auf $tag."
    echo "Patch: $dir/$(basename "$patch")"
  done
done

# --- Bauen ---
cd pdfium
gen() { # <out> <zusätzliche args...>
  local dir=out/$1
  shift
  mkdir -p "$dir"
  {
    echo 'clang_use_chrome_plugins = false'
    echo 'is_component_build = false'
    echo 'is_debug = false'
    echo 'pdf_enable_v8 = false'
    echo 'pdf_enable_xfa = false'
    echo 'pdf_is_standalone = true'
    echo 'pdf_use_partition_alloc = false'
    echo 'symbol_level = 0'
    echo 'treat_warnings_as_errors = false'
    printf '%s\n' "$@"
  } | LC_ALL=C sort >"$dir/args.gn"
  gn gen "$dir" >"$dir/gn.log" 2>&1 || { cat "$dir/gn.log" >&2; die "gn gen $dir fehlgeschlagen."; }
}
gen mac-arm64 'target_os = "mac"' 'target_cpu = "arm64"' 'mac_deployment_target = "15.0"'
gen mac-x64 'target_os = "mac"' 'target_cpu = "x64"' 'mac_deployment_target = "15.0"'
ios_args=('target_os = "ios"' 'target_cpu = "arm64"' 'ios_deployment_target = "18.0"' 'ios_enable_code_signing = false' 'use_blink = true')
gen ios-device "${ios_args[@]}" 'target_environment = "device"'
gen ios-sim "${ios_args[@]}" 'target_environment = "simulator"'

builds=(mac-arm64 mac-x64 ios-device ios-sim)

for b in "${builds[@]}"; do
  echo "Bau: $b"
  ninja -C "out/$b" pdfium
  lib=out/$b/libpdfium.dylib
  [ -f "$lib" ] || die "$b: libpdfium.dylib fehlt."
  exported=$(nm -gU "$lib")
  for sym in FPDF_InitLibrary FPDF_SaveAsCopy FPDFText_LoadPage; do
    grep -q " _$sym\$" <<<"$exported" || die "$b: $sym ist nicht exportiert."
  done
  # Nur Systembibliotheken: /usr/lib und /System/Library.
  if otool -L "$lib" | tail -n +2 | awk '{ print $1 }' | grep -vE '^(/usr/lib/|/System/Library/)|libpdfium\.dylib$'; then
    die "$b: hängt an Bibliotheken außerhalb des Systems (siehe oben)."
  fi
done


# --- Drittlizenzen aus dem, was in den Bau eingeht ---
# Alle Dateien unter third_party/<x>, die ninja für libpdfium.dylib übersetzt oder einbindet
# (Quellen und gelesene Header), dazu die Lizenzdatei laut README.chromium oder README.pdfium.
# Nicht gezählt: Werkzeuge, die nur beim Bauen laufen (nasm, der Assembler für libjpeg_turbo auf
# x86_64), und die Compiler-Laufzeit clang_rt aus llvm-build, die unter der LLVM-Ausnahme keinen
# Lizenzhinweis im Ergebnis braucht.
third_party_of() { # <out>
  {
    ninja -C "out/$1" -t inputs libpdfium.dylib
    ninja -C "out/$1" -t deps | sed -nE 's#^ +##p'
  } | sed -nE 's#^\.\./\.\./(buildtools/)?third_party/([^/]+)/.*#\2#p' \
    | grep -vxE 'llvm-build|nasm' | LC_ALL=C sort -u
}
# Ohne README: die Lizenz der C++-Laufzeit liegt in src/.
license_files() { # <x>
  local x=$1 readme
  case "$x" in
    libc++ | libc++abi) echo "src/LICENSE.TXT"; return ;;
  esac
  for readme in "third_party/$x/README.chromium" "third_party/$x/README.pdfium"; do
    if [ -f "$readme" ]; then
      sed -nE 's/^License File: *//p' "$readme" | tr ',' ' '
      return
    fi
  done
  die "third_party/$x: README.chromium oder README.pdfium fehlt."
}
libs=$(third_party_of mac-arm64)
for b in "${builds[@]:1}"; do
  [ "$(third_party_of "$b")" = "$libs" ] || die "$b: andere Drittbibliotheken als mac-arm64."
done
licenses=$(mktemp -d)
trap 'rm -rf "$licenses"' EXIT
sed -E 's#^// ?##' LICENSE >"$licenses/pdfium.txt"
for x in $libs; do
  files=$(license_files "$x")
  [ -n "$files" ] || die "third_party/$x: Feld 'License File' fehlt."
  count=$(echo "$files" | wc -w | tr -d ' ')
  for f in $files; do
    case "$f" in
      //*) path=${f#//} ;;
      *) path=third_party/$x/$f ;;
    esac
    [ -f "$path" ] || die "third_party/$x: Lizenzdatei $f fehlt ($path)."
    name=$x.txt
    # Mehrere Dateien: Name der Datei ohne Endung anhängen, z.B. dragonbox-LICENSE-Boost.txt.
    base=$(basename "$f")
    [ "$count" -gt 1 ] && name=$x-${base%.*}.txt
    cp "$path" "$licenses/$name"
  done
done
echo "Drittbibliotheken: $(echo "$libs" | tr "\n" " ")"

# --- Pakete ---
rm -rf "$out"
mkdir -p "$out"
stage() { # <paket> <args-quelle>
  local dir=$out/$1
  mkdir -p "$dir/lib"
  {
    echo "MAJOR=$(echo "$version" | cut -d. -f1)"
    echo "MINOR=$(echo "$version" | cut -d. -f2)"
    echo "BUILD=$(echo "$version" | cut -d. -f3)"
    echo "PATCH=$(echo "$version" | cut -d. -f4)"
  } >"$dir/VERSION"
  grep -v '^target_cpu' "out/$2/args.gn" >"$dir/args.gn"
  cp -R public "$dir/include"
  rm -f "$dir/include/DEPS" "$dir/include/README" "$dir/include/PRESUBMIT.py"
  cp LICENSE "$dir/LICENSE"
  cp -R "$licenses" "$dir/licenses"
  chmod 755 "$dir/licenses"
}

stage mac-univ mac-arm64
lipo -create out/mac-arm64/libpdfium.dylib out/mac-x64/libpdfium.dylib -output "$out/mac-univ/lib/libpdfium.dylib"
install_name_tool -id @rpath/libpdfium.dylib "$out/mac-univ/lib/libpdfium.dylib"

ios_framework() { # <paket> <out> <plattform>
  local fw=$out/$1/lib/pdfium.framework
  mkdir -p "$fw"
  cp "out/$2/libpdfium.dylib" "$fw/pdfium"
  install_name_tool -id @rpath/pdfium.framework/pdfium "$fw/pdfium"
  cat >"$fw/Info.plist" <<PLIST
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
  <string>$(echo "$version" | cut -d. -f1-3)</string>
  <key>CFBundleVersion</key>
  <string>$(echo "$version" | cut -d. -f1-3)</string>
  <key>CFBundleSupportedPlatforms</key>
  <array>
    <string>$3</string>
  </array>
  <key>MinimumOSVersion</key>
  <string>18.0</string>
</dict>
</plist>
PLIST
  plutil -lint "$fw/Info.plist" >/dev/null
}
stage ios-device-arm64 ios-device
ios_framework ios-device-arm64 ios-device iPhoneOS
stage ios-simulator-arm64 ios-sim
ios_framework ios-simulator-arm64 ios-sim iPhoneSimulator

# Feste Reihenfolge, Besitzer 0, feste Zeit und gzip ohne Zeitstempel: gleiche Eingaben ergeben gleiche Pakete.
pack() { # <paket>
  local dir=$out/$1 list
  list=$(mktemp)
  chmod -R u=rwX,go=rX "$dir"
  (cd "$dir" && LC_ALL=C find . -mindepth 1 | LC_ALL=C sort) >"$list"
  find "$dir" -exec env TZ=UTC touch -h -t 202512312300 {} +
  COPYFILE_DISABLE=1 tar -c -n --no-xattrs --no-mac-metadata --no-acls --uid 0 --gid 0 --uname '' --gname '' \
    -C "$dir" -T "$list" -f - | gzip -n -9 >"$out/pdfium-$1.tgz"
  rm -f "$list"
}
echo
echo "Commit: $commit"
echo "Lock-Zeilen:"
for p in mac-univ ios-device-arm64 ios-simulator-arm64; do
  pack "$p"
  echo "asset pdfium-$p.tgz $(shasum -a 256 "$out/pdfium-$p.tgz" | cut -d' ' -f1)"
done
