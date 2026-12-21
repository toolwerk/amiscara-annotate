#!/usr/bin/env bash
# Zählt die Build-Nummer (CURRENT_PROJECT_VERSION in project.yml) um eins hoch und erzeugt das
# Xcode-Projekt neu. Jede veröffentlichte Version braucht eine höhere: Sparkle vergleicht sie.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/apple-common.sh
source scripts/apple-common.sh
[ "$#" -eq 0 ] || die "keine Argumente erwartet."

read_version
next=$((build + 1))
sed -i '' -E "s/^( *CURRENT_PROJECT_VERSION: )\"$build\"\$/\1\"$next\"/" "$spec"
[ "$(build_number)" = "$next" ] || die "CURRENT_PROJECT_VERSION in $spec ließ sich nicht ändern."
(cd "$(dirname "$spec")" && xcodegen generate --quiet)
echo "Build $build -> $next"
