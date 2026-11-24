#!/usr/bin/env bash
# Probelauf der Swift-Anbindung: baut apps/AmiscaraAnnotate/Tests/FFISmoke gegen
# das XCFramework, öffnet darin ein PDF, holt eine Kachel als CGImage, legt über
# LibraryFileWriter 50 Markierungen an (Median unter 50 ms, auf stderr) und
# vergleicht die Kern-Version mit annotate-core.
# Voraussetzung: scripts/build-ffi.sh und scripts/fetch-pdfium.sh.
# PDFium: AMISCARA_PDFIUM_DIR, sonst vendor/pdfium-mac-univ/lib.
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ffi-smoke.sh läuft nur auf macOS." >&2
  exit 1
fi
if [[ "$#" -gt 0 ]]; then
  echo "ffi-smoke.sh: keine Argumente erwartet." >&2
  exit 1
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

GEN="$ROOT/apps/AmiscaraAnnotate/Generated"
SLICE="$GEN/AnnotateFFI.xcframework/macos-arm64_x86_64"
if [[ ! -d "$SLICE" || ! -f "$GEN/annotate_ffi.swift" ]]; then
  echo "ffi-smoke.sh: XCFramework fehlt. Zuerst scripts/build-ffi.sh ausführen." >&2
  exit 1
fi

PDFIUM_DIR="${AMISCARA_PDFIUM_DIR:-$ROOT/vendor/pdfium-mac-univ/lib}"
PDFIUM="$PDFIUM_DIR/libpdfium.dylib"
if [[ ! -f "$PDFIUM" ]]; then
  echo "ffi-smoke.sh: $PDFIUM fehlt. Zuerst scripts/fetch-pdfium.sh ausführen oder AMISCARA_PDFIUM_DIR setzen." >&2
  exit 1
fi

OUT="${CARGO_TARGET_DIR:-$ROOT/target}/ffi-smoke"
mkdir -p "$OUT"
swiftc -O -swift-version 6 -I "$SLICE/Headers" -L "$SLICE" -lannotate_ffi \
  "$GEN/annotate_ffi.swift" "$ROOT/apps/AmiscaraAnnotate/AmiscaraAnnotate/Library/LibraryFileWriter.swift" \
  "$ROOT/apps/AmiscaraAnnotate/AmiscaraAnnotate/Library/LibraryFileReader.swift" \
  "$ROOT/apps/AmiscaraAnnotate/Tests/FFISmoke/main.swift" \
  -o "$OUT/ffi-smoke"

RESULT="$("$OUT/ffi-smoke" "$PDFIUM")"
echo "$RESULT"

EXPECTED="$(env -u SDKROOT -u MACOSX_DEPLOYMENT_TARGET cargo pkgid -p annotate-core | sed 's/.*#//; s/.*@//')"
if [[ "$RESULT" != "annotate-ffi ok: $EXPECTED" ]]; then
  echo "ffi-smoke.sh: Ausgabe weicht ab, erwartet \"annotate-ffi ok: $EXPECTED\"." >&2
  exit 1
fi
