#!/usr/bin/env bash
# Baut die iPad-App, prüft das Archiv und lädt es nach einer Rückfrage zu TestFlight hoch, nur
# für interne Tester (docs/release.md, Abschnitt „iPad über TestFlight“).
#
#   scripts/testflight.sh               bauen, prüfen, nach Rückfrage hochladen
#   scripts/testflight.sh --nur-archiv  bauen und prüfen, ohne Signatur und ohne Apple
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/apple-common.sh
source scripts/apple-common.sh
export PATH="$HOME/.cargo/bin:$PATH"

upload=1
case "${1:-}" in
  "") ;;
  --nur-archiv) upload=0 ;;
  *) die "Aufruf: scripts/testflight.sh [--nur-archiv]" ;;
esac
[ "$#" -le 1 ] || die "höchstens ein Argument (--nur-archiv)."
[ "$(uname -s)" = "Darwin" ] || die "läuft nur auf macOS."
for tool in cargo xcodebuild xcodegen python3; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool fehlt (README.md, Abschnitt Setup)."
done

# --- Vorbedingungen, bevor gebaut wird ---
step "Vorbedingungen"
read_version
require_cargo_version
# Eigener Name neben v<version>: Das ist der Tag der Mac-App.
tag="testflight-$version-$build"
if [ "$upload" -eq 1 ]; then
  read_api_key
  auth=()
  if [ "$api_key" -eq 1 ]; then
    [ -f "$APPLE_API_KEY_PATH" ] || die "APPLE_API_KEY_PATH zeigt auf keine Datei."
    # xcodebuild nimmt nur einen vollen Pfad.
    key_path="$(cd "$(dirname "$APPLE_API_KEY_PATH")" && pwd)/$(basename "$APPLE_API_KEY_PATH")"
    auth=(-authenticationKeyPath "$key_path" -authenticationKeyID "$APPLE_API_KEY_ID" -authenticationKeyIssuerID "$APPLE_API_ISSUER_ID")
  fi
  require_clean_tree
  git fetch -q origin main || die "origin ist nicht erreichbar."
  [ "$(git rev-parse HEAD)" = "$(git rev-parse FETCH_HEAD)" ] || die "HEAD ist nicht der Stand von origin/main."
  rc=0
  git ls-remote --exit-code origin "refs/tags/$tag" >/dev/null || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 2 ] || die "origin ist nicht erreichbar, Tag $tag nicht geprüft."
  if [ "$rc" -eq 0 ] || git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
    die "Build $build von $version ist schon hochgeladen (Tag $tag): scripts/bump-build.sh starten und einchecken."
  fi
  require_build_of_one_commit
  require_identity "Apple Distribution"
fi
scripts/licenses.sh --check

commit=$(git rev-parse HEAD)
out=target/testflight
rm -rf "$out"
mkdir -p "$out"
step "Amiscara Annotate $version (Build $build) für das iPad, Commit ${commit:0:7}"

# --- Bauen ---
step "PDFium, Kern und Xcode-Projekt"
scripts/fetch-pdfium.sh
scripts/build-ffi.sh release
(cd "$(dirname "$spec")" && xcodegen generate --quiet)

step "Archiv"
archive="$out/AmiscaraAnnotate.xcarchive"
# Die Signatur für den Store entsteht erst beim Hochladen. Das Archiv trägt bis dahin die des
# Entwicklers, der Probelauf keine.
signing=()
[ "$upload" -eq 1 ] || signing=(CODE_SIGNING_ALLOWED=NO)
xcodebuild archive -project apps/AmiscaraAnnotate/AmiscaraAnnotate.xcodeproj -scheme AmiscaraAnnotate \
  -configuration Release -destination 'generic/platform=iOS' -derivedDataPath "$out/derived" \
  -archivePath "$archive" -quiet ${signing[@]+"${signing[@]}"}

# --- Archiv prüfen ---
step "Archiv prüfen"
app="$archive/Products/Applications/Amiscara Annotate.app"
pdfium="$app/Frameworks/pdfium.framework"
[ -d "$app" ] || die "$app fehlt im Archiv."
[ -d "$pdfium" ] || die "pdfium.framework fehlt in der App."

# Vergleicht einen Wert der Info.plist (als JSON), z. B. expect "$app" CFBundleVersion '"7"'.
expect() {
  local got
  got=$(plutil -convert json -o - "$1/Info.plist" \
    | python3 -c 'import json, sys; print(json.dumps(json.load(sys.stdin).get(sys.argv[1])))' "$2") \
    || die "Info.plist in $(basename "$1") nicht lesbar."
  [ "$got" = "$3" ] || die "$2 in $(basename "$1") ist $got, erwartet $3."
}
expect "$app" CFBundleIdentifier '"net.staude.amiscara.annotate"'
expect "$app" CFBundleShortVersionString "\"$version\""
expect "$app" CFBundleVersion "\"$build\""
expect "$app" UIDeviceFamily '[2]'
expect "$app" ITSAppUsesNonExemptEncryption false
for bundle in "$app" "$pdfium"; do
  expect "$bundle" MinimumOSVersion "\"$(minimum_ios)\""
  expect "$bundle" CFBundleSupportedPlatforms '["iPhoneOS"]'
  [ -f "$bundle/PrivacyInfo.xcprivacy" ] || die "PrivacyInfo.xcprivacy fehlt in $(basename "$bundle")."
done
found=$(find "$app" -iname '*sparkle*')
[ -z "$found" ] || die "Sparkle gehört nur in die Mac-App:"$'\n'"$found"
require_no_home_paths "$app"
python3 tools/privacy/check.py "$app"

if [ "$upload" -eq 0 ]; then
  step "Fertig, nicht signiert und nicht hochgeladen: $archive"
  exit 0
fi

# --- Freigabe ---
require_clean_tree
[ "$(git rev-parse HEAD)" = "$commit" ] || die "HEAD hat sich während des Baus geändert, bitte neu starten."
echo "Amiscara Annotate $version (Build $build), Commit ${commit:0:7}, geht an Apple für TestFlight (nur interne Tester)."
echo "Xcode legt dabei im Team $team an, was zum Signieren fehlt. Diese Build-Nummer ist danach verbraucht."
answer=""
read -r -p "Zum Hochladen die Build-Nummer eintippen: " answer || true
[ "$answer" = "$build" ] || die "Nichts hochgeladen."

# --- Hochladen ---
step "Hochladen (dauert einige Minuten)"
xcodebuild -exportArchive -archivePath "$archive" -exportOptionsPlist scripts/ExportOptions-TestFlight.plist \
  -exportPath "$out/export" -allowProvisioningUpdates ${auth[@]+"${auth[@]}"} >"$out/upload.log" 2>&1 \
  || die "Hochladen gescheitert, der Grund steht in $out/upload.log (docs/release.md, Wenn es hakt)."

# Ab hier ist der Build bei Apple, ein Fehler beim Tag ändert daran nichts.
git tag -m "Amiscara Annotate $version (Build $build) für TestFlight" "$tag" "$commit" \
  || die "Hochgeladen, aber der Tag fehlt. Von Hand: git tag -m TestFlight $tag $commit"
step "Hochgeladen. Apple verarbeitet den Build und meldet sich per E-Mail."
echo "Tag sichern: git push origin refs/tags/$tag"
