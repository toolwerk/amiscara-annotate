#!/usr/bin/env bash
# cargo test unter Linux per Docker auf dem Mac. Übergangslösung bis zu
# eigenen Runnern. Weitere Argumente gehen an cargo test.
set -euo pipefail

cd "$(dirname "$0")/.."

if ! command -v docker >/dev/null 2>&1; then
  echo "test-linux.sh: docker fehlt. Docker Desktop oder Colima installieren und starten." >&2
  exit 1
fi

exec docker run --rm \
  -v "$PWD":/src -w /src \
  -v amiscara-annotate-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/src/target/linux \
  rust:1 cargo test --workspace --locked "$@"
