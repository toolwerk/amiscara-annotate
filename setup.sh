#!/usr/bin/env bash
# Richtet die Entwicklungsumgebung ein und prüft, dass Bauen und Tests laufen.
set -euo pipefail

usage() {
  cat <<USAGE
Aufruf: ./setup.sh

Prüft Rust, cargo-deny und cargo-about (installiert die beiden, wenn sie
fehlen), lädt PDFium (scripts/fetch-pdfium.sh),
baut den Workspace und startet die Tests. Auf dem Mac installiert es die
Rust-Ziele für macOS und iOS und baut den Kern als XCFramework
(scripts/build-ffi.sh).
Läuft auf macOS und Linux.
USAGE
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
  "") ;;
  *) usage >&2; exit 1 ;;
esac

case "$(uname -s)" in
  Darwin | Linux) ;;
  *) echo "setup.sh läuft nur auf macOS und Linux." >&2; exit 1 ;;
esac

cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo fehlt. Rust installieren: https://rustup.rs" >&2
  exit 1
fi

if command -v rustup >/dev/null 2>&1; then
  rustup component add rustfmt clippy
  if [ "$(uname -s)" = "Darwin" ]; then
    rustup target add aarch64-apple-darwin x86_64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim
  fi
elif [ "$(uname -s)" = "Darwin" ]; then
  echo "rustup fehlt. Auf dem Mac braucht der Build die Rust-Ziele für macOS und iOS: https://rustup.rs" >&2
  exit 1
else
  echo "Warnung: rustup fehlt, rustfmt und clippy müssen selbst vorhanden sein." >&2
fi

if ! command -v cargo-deny >/dev/null 2>&1; then
  cargo install --locked cargo-deny
fi

# Genau diese Version, siehe scripts/licenses.sh.
ABOUT_VERSION=$(sed -n 's/^ABOUT_VERSION=//p' scripts/licenses.sh)
if [ "$(cargo about --version 2>/dev/null || true)" != "cargo-about $ABOUT_VERSION" ]; then
  cargo install --locked cargo-about --version "$ABOUT_VERSION" --features cli
fi

scripts/fetch-pdfium.sh

cargo build --workspace
cargo test --workspace
if [ "$(uname -s)" = "Darwin" ]; then
  scripts/build-ffi.sh debug
fi
echo "Einrichtung fertig. Vor jedem PR: scripts/check.sh"
