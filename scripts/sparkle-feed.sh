#!/usr/bin/env bash
# Signiert das Zip der Mac-App mit dem Schlüssel für die Updates und schreibt daneben
# appcast.xml, den Feed für das Release `updates`. Aufgerufen von scripts/release.sh.
#
#   scripts/sparkle-feed.sh <zip> <version> <build>
#
# Den Schlüssel liest Sparkles Werkzeug aus dem Anmelde-Schlüsselbund (Konto amiscara-annotate).
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/apple-common.sh
source scripts/apple-common.sh

[ "$#" -eq 3 ] || die "Aufruf: scripts/sparkle-feed.sh <zip> <version> <build>"
zip=$1 version=$2 build=$3
[ -f "$zip" ] || die "$zip fehlt."
require_feed_url
require_sparkle_key
bin="$release_out/derived/SourcePackages/artifacts/sparkle/Sparkle/bin"
[ -x "$bin/sign_update" ] && [ -x "$bin/generate_keys" ] || die "Sparkles Werkzeuge fehlen in $bin, zuerst scripts/release.sh."

# -p zeigt nur den öffentlichen Teil. Passt er nicht, nähme keine installierte App das Update an.
have=$("$bin/generate_keys" --account "$sparkle_account" -p) \
  || die "Schlüssel für die Updates fehlt im Schlüsselbund (Konto $sparkle_account), docs/release.md, Schritt 1."
[ "$have" = "$(sparkle_public_key)" ] || die "Der Schlüssel im Schlüsselbund passt nicht zu SUPublicEDKey in $spec."

signature=$("$bin/sign_update" --account "$sparkle_account" -p "$zip")
[[ "$signature" =~ ^[A-Za-z0-9+/]{86}==$ ]] || die "unerwartete Ausgabe von sign_update."
"$bin/sign_update" --account "$sparkle_account" --verify "$zip" "$signature" \
  || die "Die Signatur von $zip ist ungültig."

python3 tools/release/appcast.py write "$(dirname "$zip")/appcast.xml" \
  --version "$version" --build "$build" --minimum-system "$(minimum_macos)" \
  --url "https://github.com/$release_repo/releases/download/v$version/$(basename "$zip")" \
  --zip "$zip" --signature "$signature" --notes "docs/versionshinweise/$version.md" --feed "$(feed_url)"
