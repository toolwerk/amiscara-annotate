#!/usr/bin/env bash
# Signiert das Zip der Mac-App mit dem Schlüssel für die Updates und schreibt daneben
# appcast.xml, den Feed für das Release `updates`, signiert mit demselben Schlüssel.
# Aufgerufen von scripts/release.sh.
#
#   scripts/sparkle-feed.sh <zip>
#
# Den Schlüssel liest Sparkles Werkzeug aus dem Anmelde-Schlüsselbund (Konto amiscara-annotate).
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/apple-common.sh
source scripts/apple-common.sh

[ "$#" -eq 1 ] || die "Aufruf: scripts/sparkle-feed.sh <zip>"
zip=$1
read_version
[ -f "$zip" ] || die "$zip fehlt."
require_feed_url
require_sparkle_key
# Passt der Schlüssel nicht, nähme keine installierte App das Update an.
require_keychain_key
bin=$sparkle_bin

signature=$("$bin/sign_update" --account "$sparkle_account" -p "$zip")
[[ "$signature" =~ ^[A-Za-z0-9+/]{86}==$ ]] || die "unerwartete Ausgabe von sign_update."
"$bin/sign_update" --account "$sparkle_account" --verify "$zip" "$signature" \
  || die "Die Signatur von $zip ist ungültig."

feed="$(dirname "$zip")/appcast.xml"
python3 tools/release/appcast.py write "$feed" \
  --version "$version" --build "$build" --minimum-system "$(minimum_macos)" \
  --url "$archive_url" \
  --zip "$zip" --signature "$signature" --notes "docs/versionshinweise/$version.md" --feed "$(feed_url)"

# Die App nimmt nur signierte Feeds an (SURequireSignedFeed, #357). sign_update hängt die
# Signatur als Kommentar an; jede Änderung am Feed danach verlangt eine neue.
"$bin/sign_update" --account "$sparkle_account" -p "$feed" || die "$feed ließ sich nicht signieren."
"$bin/sign_update" --account "$sparkle_account" --verify "$feed" >/dev/null \
  || die "Die Signatur von $feed ist ungültig."
