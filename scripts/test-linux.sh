#!/usr/bin/env bash
# cargo test unter Linux per Docker auf dem Mac. Übergangslösung bis zu
# eigenen Runnern. Weitere Argumente gehen an cargo test.
# Die Engine-Tests laufen mit dem Linux-PDFium aus vendor/pdfium-linux-<arm64|x64>.
set -euo pipefail

cd "$(dirname "$0")/.."

if ! command -v docker >/dev/null 2>&1; then
  echo "test-linux.sh: docker fehlt. Docker Desktop oder Colima installieren und starten." >&2
  exit 1
fi

if [ "$(uname -s)" = "Darwin" ]; then
  scripts/fetch-pdfium.sh
fi

arch=$(docker info --format '{{.Architecture}}')
case "$arch" in
  aarch64 | arm64) package='linux-arm64' ;;
  x86_64) package='linux-x64' ;;
  *)
    echo "test-linux.sh: Docker-Architektur '$arch' wird nicht unterstützt." >&2
    exit 1
    ;;
esac

lib=vendor/pdfium-$package/lib
if [ ! -f "$lib/libpdfium.so" ]; then
  echo "test-linux.sh: $lib/libpdfium.so fehlt. scripts/fetch-pdfium.sh auf dem Mac starten." >&2
  exit 1
fi

exec docker run --rm \
  -v "$PWD":/src -w /src \
  -v amiscara-annotate-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/src/target/linux \
  -e AMISCARA_PDFIUM_DIR="/src/$lib" \
  rust:1 cargo test --workspace --locked "$@"
