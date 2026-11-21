#!/usr/bin/env bash
# Richtet die Entwicklungsumgebung ein und prüft, dass Bauen und Tests laufen.
set -euo pipefail

usage() {
  cat <<USAGE
Aufruf: ./setup.sh

Prüft Rust und cargo-deny, lädt auf macOS PDFium (scripts/fetch-pdfium.sh),
baut den Workspace und startet die Tests.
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
else
  echo "Warnung: rustup fehlt, rustfmt und clippy müssen selbst vorhanden sein." >&2
fi

if ! command -v cargo-deny >/dev/null 2>&1; then
  cargo install --locked cargo-deny
fi

if [ "$(uname -s)" = "Darwin" ]; then
  scripts/fetch-pdfium.sh
fi

cargo build --workspace
cargo test --workspace
echo "Einrichtung fertig. Vor jedem PR: scripts/check.sh"
