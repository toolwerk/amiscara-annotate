#!/usr/bin/env bash
# Baut annotate-ffi als XCFramework (macOS arm64 und x86_64, iOS-Gerät,
# iOS-Simulator) und erzeugt die Swift-Bindings nach
# apps/AmiscaraAnnotate/Generated. PDFium steckt nicht darin, die App bettet
# vendor/pdfium.xcframework selbst ein.
# Aufruf: scripts/build-ffi.sh [debug|release]   (Standard: release)
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "build-ffi.sh läuft nur auf macOS." >&2
  exit 1
fi

PROFILE="${1:-release}"
case "$PROFILE" in
  debug) CARGO_PROFILE_FLAG=(); PROFILE_DIR=debug ;;
  release) CARGO_PROFILE_FLAG=(--release); PROFILE_DIR=release ;;
  *) echo "Unbekanntes Profil '$PROFILE' (erlaubt: debug, release)." >&2; exit 1 ;;
esac
if [[ "$#" -gt 1 ]]; then
  echo "build-ffi.sh: höchstens ein Argument (debug oder release)." >&2
  exit 1
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

MAC_TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
IOS_TARGET=aarch64-apple-ios
SIM_TARGET=aarch64-apple-ios-sim
TARGETS=("${MAC_TARGETS[@]}" "$IOS_TARGET" "$SIM_TARGET")

if ! command -v rustup >/dev/null 2>&1; then
  echo "build-ffi.sh: rustup fehlt. Installation: https://rustup.rs" >&2
  exit 1
fi
if ! xcodebuild -version >/dev/null 2>&1; then
  echo "build-ffi.sh: xcodebuild läuft nicht. Xcode aus dem App Store installieren, bei installiertem Xcode: sudo xcode-select -s /Applications/Xcode.app" >&2
  exit 1
fi

INSTALLED="$(rustup target list --installed)"
MISSING=()
for t in "${TARGETS[@]}"; do
  grep -qx "$t" <<<"$INSTALLED" || MISSING+=("$t")
done
if [[ ${#MISSING[@]} -gt 0 ]]; then
  echo "build-ffi.sh: Rust-Ziele fehlen. Installation: rustup target add ${MISSING[*]}" >&2
  exit 1
fi

sdk_path() { env -u SDKROOT xcrun --sdk "$1" --show-sdk-path; }
MACOS_SDK="$(sdk_path macosx)"
IOS_SDK="$(sdk_path iphoneos)"
SIM_SDK="$(sdk_path iphonesimulator)"

# Ein Release trägt keine Pfade dieses Rechners (Panik-Meldungen der Bibliotheken, #346): Der
# Ordner des Benutzers steht darin als „~“. scripts/release.sh prüft die fertige App.
REMAP=()
if [[ "$PROFILE" == release ]]; then
  REMAP=(
    CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$ROOT=amiscara-annotate"
  )
fi

# Ohne die Einstellungen eines Xcode-Builds, mit dem SDK des Ziels als SDKROOT.
build_target() {
  local target="$1" sdk="$2"
  env ${REMAP[@]+"${REMAP[@]}"} SDKROOT="$sdk" MACOSX_DEPLOYMENT_TARGET=15.0 IPHONEOS_DEPLOYMENT_TARGET=18.0 \
    cargo build -q -p annotate-ffi --lib --locked --target "$target" \
    ${CARGO_PROFILE_FLAG[@]+"${CARGO_PROFILE_FLAG[@]}"}
}

for t in "${MAC_TARGETS[@]}"; do
  build_target "$t" "$MACOS_SDK"
done
build_target "$IOS_TARGET" "$IOS_SDK"
build_target "$SIM_TARGET" "$SIM_SDK"

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
lib() { echo "$TARGET_DIR/$1/$PROFILE_DIR/libannotate_ffi.a"; }

OUT="$ROOT/apps/AmiscaraAnnotate/Generated"
WORK="$TARGET_DIR/ffi"
rm -rf "$WORK"
mkdir -p "$WORK/macos" "$WORK/swift" "$WORK/headers"

MAC_LIB="$WORK/macos/libannotate_ffi.a"
lipo -create "$(lib aarch64-apple-darwin)" "$(lib x86_64-apple-darwin)" -output "$MAC_LIB"

env -u MACOSX_DEPLOYMENT_TARGET -u IPHONEOS_DEPLOYMENT_TARGET SDKROOT="$MACOS_SDK" \
  cargo run -q --locked -p uniffi-bindgen -- generate \
  --library "$(lib aarch64-apple-darwin)" --language swift --out-dir "$WORK/swift"

cp "$WORK"/swift/*.h "$WORK/headers/"
cp "$WORK/swift/annotate_ffiFFI.modulemap" "$WORK/headers/module.modulemap"

STAMP="$( {
  shasum "$MAC_LIB" "$(lib "$IOS_TARGET")" "$(lib "$SIM_TARGET")" | cut -d' ' -f1
  cat "$WORK"/headers/* "$WORK/swift/annotate_ffi.swift"
} | shasum | cut -d' ' -f1)"

if [[ -f "$OUT/.ffi-stamp" && "$(cat "$OUT/.ffi-stamp")" == "$STAMP" \
  && -d "$OUT/AnnotateFFI.xcframework" && -f "$OUT/annotate_ffi.swift" ]]; then
  echo "unchanged"
else
  mkdir -p "$OUT"
  rm -rf "$OUT/.new"
  trap 'rm -rf "$OUT/.new"' EXIT
  mkdir -p "$OUT/.new"
  xcodebuild -create-xcframework \
    -library "$MAC_LIB" -headers "$WORK/headers" \
    -library "$(lib "$IOS_TARGET")" -headers "$WORK/headers" \
    -library "$(lib "$SIM_TARGET")" -headers "$WORK/headers" \
    -output "$OUT/.new/AnnotateFFI.xcframework" >/dev/null
  cp "$WORK/swift/annotate_ffi.swift" "$OUT/.new/annotate_ffi.swift"
  rm -rf "$OUT/AnnotateFFI.xcframework"
  mv "$OUT/.new/AnnotateFFI.xcframework" "$OUT/AnnotateFFI.xcframework"
  mv "$OUT/.new/annotate_ffi.swift" "$OUT/annotate_ffi.swift"
  rmdir "$OUT/.new"
  echo "$STAMP" > "$OUT/.ffi-stamp"
fi

echo "annotate-ffi ($PROFILE) -> apps/AmiscaraAnnotate/Generated"
