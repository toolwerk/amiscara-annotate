#!/usr/bin/env bash
# Lange Sync-Simulation (#34): 10.000 zufällige Abläufe mit zwei bis vier Geräten
# über einen simulierten Sync-Dienst, im Release-Build. Läuft nicht in check.sh
# (dort prüft der normale Testlauf 256 Abläufe), sondern einmal je PR, der den
# Store ändert, und vor Releases. Beschrieben in docs/store.md, Abschnitt "Tests".
set -euo pipefail

if [ "$#" -gt 0 ]; then
  echo "sync-sim.sh: keine Argumente erwartet." >&2
  exit 1
fi

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

if ! command -v cargo >/dev/null 2>&1; then
  echo "sync-sim.sh: cargo fehlt. Installation: https://rustup.rs" >&2
  exit 1
fi

start=$(date +%s)
echo "==> Sync-Simulation, 10.000 Abläufe (Release)"
cargo test -p annotate-store --release --lib --locked -- --ignored --exact \
  store::simulation::devices_reach_the_same_state_long
end=$(date +%s)
echo "Sync-Simulation bestanden: 10.000 Abläufe in $((end - start)) s."
