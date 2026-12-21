# shellcheck shell=bash
# Gemeinsames der Release-Skripte, wird mit `source` eingebunden, nicht gestartet
# (docs/release.md). Erwartet die Wurzel des Repos als Arbeitsordner.
#
# Zugang zur Notarisierung: Profil im Schlüsselbund (NOTARY_PROFILE, sonst AmiscaraAnnotate)
# oder API-Schlüssel mit APPLE_API_KEY_PATH, APPLE_API_KEY_ID und APPLE_API_ISSUER_ID.

# shellcheck disable=SC2034 # benutzt von den Skripten, die diese Datei einbinden
team=7N2W4T6UPV
spec=apps/AmiscaraAnnotate/project.yml
# Hier liegen Downloads und Feed: Release v<version> mit dem Zip, Release `updates` mit dem Feed.
release_repo=toolwerk/amiscara-annotate
release_out=target/release-app
# Konto des Schlüssels für die Updates im Schlüsselbund.
sparkle_account=amiscara-annotate
# Commit hinter `exactVersion` von Sparkle in project.yml. Ein Tag lässt sich verschieben, und
# Sparkle steckt in der App und liest beim Signieren den Schlüssel. Mit der Version nachziehen:
# git ls-remote https://github.com/sparkle-project/Sparkle refs/tags/<version>
sparkle_commit=bef2743ccad93e1c04e70c44cd80252d90d2637f

die() { echo "$(basename "$0"): $*" >&2; exit 1; }
step() { echo "==> $*"; }

# Wert der ersten Zeile `<name>: <wert>` in project.yml, ohne Anführungszeichen.
spec_value() { sed -nE "s/^ *$1: \"?([^\"]*)\"?\$/\1/p" "$spec" | head -1; }
marketing_version() { spec_value MARKETING_VERSION; }
build_number() { spec_value CURRENT_PROJECT_VERSION; }
minimum_macos() { spec_value macOS; }
sparkle_public_key() { spec_value SUPublicEDKey; }
feed_url() { spec_value SUFeedURL; }

# Setzt version, build, tag, Name des Zips ohne Endung und seine Adresse und prüft die Form.
read_version() {
  version=$(marketing_version)
  build=$(build_number)
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "MARKETING_VERSION in $spec fehlt oder hat nicht die Form 1.2.3."
  [[ "$build" =~ ^[1-9][0-9]*$ ]] || die "CURRENT_PROJECT_VERSION in $spec fehlt oder ist keine ganze Zahl."
  tag="v$version"
  archive="Amiscara-Annotate-$version-$build"
  archive_url="https://github.com/$release_repo/releases/download/$tag/$archive.zip"
}

# Der Feed in der App muss der sein, den publish.sh schreibt.
require_feed_url() {
  local want="https://github.com/$release_repo/releases/download/updates/appcast.xml"
  [ "$(feed_url)" = "$want" ] || die "SUFeedURL in $spec ist nicht $want."
}

# Bricht ab, solange der Platzhalter oder etwas anderes als ein öffentlicher Schlüssel dasteht.
require_sparkle_key() {
  local key
  key=$(sparkle_public_key)
  if [ -z "$key" ] || [[ "$key" == __* ]]; then
    die "SUPublicEDKey in $spec ist noch der Platzhalter. Schlüssel nach docs/release.md, Schritt 1, erzeugen und den öffentlichen Teil dort eintragen."
  fi
  [[ "$key" =~ ^[A-Za-z0-9+/]{43}=$ ]] || die "SUPublicEDKey in $spec ist kein öffentlicher Schlüssel (44 Zeichen Base64)."
}

# Setzt notary_auth für notarytool.
read_notary_auth() {
  local set=0 name
  for name in APPLE_API_KEY_PATH APPLE_API_KEY_ID APPLE_API_ISSUER_ID; do
    [ -z "${!name:-}" ] || set=$((set + 1))
  done
  case "$set" in
    0) notary_auth=(--keychain-profile "${NOTARY_PROFILE:-AmiscaraAnnotate}") ;;
    3) notary_auth=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID") ;;
    *) die "APPLE_API_KEY_PATH, APPLE_API_KEY_ID und APPLE_API_ISSUER_ID nur zusammen setzen oder keine davon." ;;
  esac
}

# Verlangt ein Zertifikat des Teams, z. B. require_identity "Developer ID Application".
require_identity() {
  local identities
  identities=$(security find-identity -v -p codesigning)
  grep -q "\"$1: .*($team)\"" <<<"$identities" \
    || die "Zertifikat „$1“ für das Team $team fehlt im Schlüsselbund."
}

# Auch neue, nicht eingecheckte Dateien zählen, damit der Bau zu einem Commit gehört.
require_clean_tree() {
  local changes
  changes=$(git status --porcelain)
  [ -z "$changes" ] || die "Arbeitsordner nicht sauber, zuerst einchecken oder wegräumen:"$'\n'"$changes"
}

# Höchste Build-Nummer aller getaggten Versionen, leer ohne Tag. Der Feed allein reicht nicht:
# Nach dem Zurückziehen zeigt er auf eine ältere als manche installierte App.
highest_tagged_build() {
  local ref found highest=""
  git fetch -q origin 'refs/tags/v*:refs/tags/v*' || return 1
  for ref in $(git for-each-ref --format='%(refname)' 'refs/tags/v*'); do
    found=$(git show "$ref^{commit}:$spec" 2>/dev/null | sed -nE 's/^ *CURRENT_PROJECT_VERSION: "([0-9]+)"$/\1/p' | head -1)
    [ -z "$found" ] || { [ -n "$highest" ] && [ "$found" -le "$highest" ]; } || highest=$found
  done
  echo "$highest"
}

# Build-Nummer im veröffentlichten Feed, leer ohne Feed. Ohne Anmeldung, wie die Apps.
live_build() {
  local file code
  file=$(mktemp)
  # Eine neue Adresse je Abruf, damit kein Zwischenspeicher den alten Feed liefert.
  code=$(curl -sSL --retry 3 -o "$file" -w '%{http_code}' "$(feed_url)?t=$(date +%s)") || code=0
  case "$code" in
    200) python3 tools/release/appcast.py build "$file" || code=0 ;;
    404) ;;
    *) code=0 ;;
  esac
  rm -f "$file"
  [ "$code" != 0 ]
}
