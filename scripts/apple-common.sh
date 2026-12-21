# shellcheck shell=bash
# Gemeinsames der Release-Skripte, wird mit `source` eingebunden, nicht gestartet
# (docs/release.md). Erwartet die Wurzel des Repos als Arbeitsordner.
#
# Zugang zur Notarisierung: Profil im Schlüsselbund (NOTARY_PROFILE, sonst AmiscaraAnnotate)
# oder API-Schlüssel mit APPLE_API_KEY_PATH, APPLE_API_KEY_ID und APPLE_API_ISSUER_ID. Der
# Schlüssel gilt auch für scripts/testflight.sh, sonst zählt dort das in Xcode angemeldete Konto.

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
# Sparkles Werkzeuge (sign_update, generate_keys) aus dem Bau von scripts/release.sh.
sparkle_bin=$release_out/derived/SourcePackages/artifacts/sparkle/Sparkle/bin

die() { echo "$(basename "$0"): $*" >&2; exit 1; }
step() { echo "==> $*"; }

# Wert der ersten Zeile `<name>: <wert>` in project.yml, ohne Anführungszeichen.
spec_value() { sed -nE "s/^ *$1: \"?([^\"]*)\"?\$/\1/p" "$spec" | head -1; }
marketing_version() { spec_value MARKETING_VERSION; }
build_number() { spec_value CURRENT_PROJECT_VERSION; }
minimum_macos() { spec_value macOS; }
minimum_ios() { spec_value iOS; }
sparkle_public_key() { spec_value SUPublicEDKey; }
feed_url() { spec_value SUFeedURL; }
# Adresse der Webseiten aus site/, veröffentlicht mit scripts/publish-site.sh.
site_url=https://toolwerk.github.io/amiscara-annotate/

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

# Mac, iPad und Kern tragen dieselbe Version.
require_cargo_version() {
  local cargo_version
  cargo_version=$(sed -nE 's/^version = "(.*)"$/\1/p' Cargo.toml | head -1)
  [ "$cargo_version" = "$version" ] || die "Version verschieden: Cargo.toml $cargo_version, $spec $version."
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

# Bricht ab, wenn Sparkles Werkzeuge fehlen oder der Schlüssel im Schlüsselbund nicht zu
# SUPublicEDKey passt. generate_keys -p zeigt nur den öffentlichen Teil.
require_keychain_key() {
  local have
  [ -x "$sparkle_bin/sign_update" ] && [ -x "$sparkle_bin/generate_keys" ] \
    || die "Sparkles Werkzeuge fehlen in $sparkle_bin, zuerst scripts/release.sh."
  have=$("$sparkle_bin/generate_keys" --account "$sparkle_account" -p) \
    || die "Schlüssel für die Updates fehlt im Schlüsselbund (Konto $sparkle_account), docs/release.md, Schritt 1."
  [ "$have" = "$(sparkle_public_key)" ] || die "Der Schlüssel im Schlüsselbund passt nicht zu SUPublicEDKey in $spec."
}

# Bricht ab, solange in site/ Platzhalter stehen: Angaben fehlen oder die Texte sind nicht freigegeben.
require_site_texts() {
  local open
  [ -s site/datenschutz.html ] && [ -s site/support.html ] || die "site/datenschutz.html oder site/support.html fehlt."
  open=$(grep -rIohE '__[A-Z_]+__' site | sort -u | tr '\n' ' ') || true
  [ -z "$open" ] || die "In site/ stehen noch Platzhalter: ${open% }. Angaben eintragen und Texte freigeben (docs/release.md, Abschnitt Webseiten)."
}

# Die App verlinkt auf die Seiten: Sie müssen ohne Anmeldung und in diesem Stand erreichbar sein.
require_site_live() {
  local page file
  require_site_texts
  [ "$(spec_value AmiscaraSiteURL)" = "$site_url" ] \
    || die "AmiscaraSiteURL in $spec ist nicht $site_url (docs/release.md, Abschnitt Webseiten)."
  file=$(mktemp)
  for page in index.html datenschutz.html support.html; do
    if ! curl -fsSL --retry 3 -o "$file" "$site_url$page?t=$(date +%s)" || ! cmp -s "$file" "site/$page"; then
      rm -f "$file"
      die "$site_url$page fehlt oder hat einen anderen Stand als site/$page: scripts/publish-site.sh starten und ein paar Minuten warten."
    fi
  done
  rm -f "$file"
}

# Setzt api_key auf 1, wenn die drei Angaben zum API-Schlüssel da sind, sonst auf 0.
read_api_key() {
  local set=0 name
  for name in APPLE_API_KEY_PATH APPLE_API_KEY_ID APPLE_API_ISSUER_ID; do
    [ -z "${!name:-}" ] || set=$((set + 1))
  done
  case "$set" in
    0) api_key=0 ;;
    3) api_key=1 ;;
    *) die "APPLE_API_KEY_PATH, APPLE_API_KEY_ID und APPLE_API_ISSUER_ID nur zusammen setzen oder keine davon." ;;
  esac
}

# Setzt notary_auth für notarytool.
read_notary_auth() {
  read_api_key
  notary_auth=(--keychain-profile "${NOTARY_PROFILE:-AmiscaraAnnotate}")
  [ "$api_key" -eq 0 ] \
    || notary_auth=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID")
}

# Pfade dieses Macs in der fertigen App verraten den Benutzernamen (#346). scripts/build-ffi.sh
# bildet die von Rust ab.
require_no_home_paths() {
  local found rc=0
  found=$(LC_ALL=C grep -rlaF -- "$HOME/" "$1") || rc=$?
  case "$rc" in
    0) die "Pfade unter $HOME stehen noch in:"$'\n'"$found" ;;
    1) ;;
    *) die "$1 ließ sich nicht nach Pfaden durchsuchen." ;;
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

# Gebaut und veröffentlicht wird nur der neueste Stand von main.
require_origin_main() {
  git fetch -q origin main || die "origin ist nicht erreichbar."
  [ "$(git rev-parse HEAD)" = "$(git rev-parse FETCH_HEAD)" ] || die "HEAD ist nicht der Stand von origin/main."
}

# Build-Nummer im Commit eines Tags, leer ohne project.yml.
build_of_tag() {
  git show "$1^{commit}:$spec" 2>/dev/null | sed -nE 's/^ *CURRENT_PROJECT_VERSION: "([0-9]+)"$/\1/p' | head -1
}

# Mac und iPad teilen sich die Build-Nummer: Sie darf bleiben, wenn die andere App aus demselben
# Commit kommt, sonst stünden zwei Stände hinter einer Nummer.
require_build_of_one_commit() {
  local ref head
  head=$(git rev-parse HEAD)
  git fetch -q origin 'refs/tags/v*:refs/tags/v*' 'refs/tags/testflight-*:refs/tags/testflight-*' \
    || die "Die Tags von origin ließen sich nicht laden."
  for ref in $(git for-each-ref --format='%(refname)' 'refs/tags/v*' 'refs/tags/testflight-*'); do
    [ "$(git rev-parse "$ref^{commit}")" != "$head" ] || continue
    [ "$(build_of_tag "$ref")" != "$build" ] \
      || die "Build $build gibt es schon aus einem anderen Commit (Tag ${ref#refs/tags/}): scripts/bump-build.sh starten und einchecken."
  done
}

# Höchste Build-Nummer aller getaggten Versionen, leer ohne Tag. Der Feed allein reicht nicht:
# Nach dem Zurückziehen zeigt er auf eine ältere als manche installierte App.
highest_tagged_build() {
  local ref found highest=""
  git fetch -q origin 'refs/tags/v*:refs/tags/v*' || return 1
  for ref in $(git for-each-ref --format='%(refname)' 'refs/tags/v*'); do
    found=$(build_of_tag "$ref")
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
