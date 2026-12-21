#!/usr/bin/env bash
# Veröffentlicht, was scripts/release.sh gebaut hat (docs/release.md): Tag v<version>, Release
# v<version> mit dem Zip, zuletzt der Feed im Release `updates`, den jede installierte App
# liest. Danach bekommen alle das Update, deshalb fragt es vorher nach. Der Feed muss mit dem
# Schlüssel im Schlüsselbund signiert sein (scripts/sparkle-feed.sh).
# Nach einem Abbruch erneut starten: Was schon da und gleich ist, bleibt.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/apple-common.sh
source scripts/apple-common.sh
[ "$#" -eq 0 ] || die "keine Argumente erwartet."
for tool in gh curl python3; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool fehlt."
done

read_version
require_feed_url
require_sparkle_key
zip="$release_out/$archive.zip"
feed="$release_out/appcast.xml"
notes="docs/versionshinweise/$version.md"
for file in "$zip" "$feed" "$release_out/commit" "$notes"; do
  [ -f "$file" ] || die "$file fehlt, zuerst scripts/release.sh."
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sha_of() { shasum -a 256 "$1" | cut -d' ' -f1; }

# --- Gehört alles zusammen? ---
visibility=$(gh repo view "$release_repo" --json visibility -q .visibility) \
  || die "GitHub antwortet nicht für $release_repo (gh auth status)."
[ "$visibility" = PUBLIC ] \
  || die "$release_repo ist nicht öffentlich ($visibility). Installierte Apps könnten weder Feed noch Zip laden. Zuerst das Repo auf GitHub öffentlich schalten (docs/release.md, Schritt 3). Nichts veröffentlicht."
require_clean_tree
git fetch -q origin main || die "origin ist nicht erreichbar."
head=$(git rev-parse HEAD)
main=$(git rev-parse FETCH_HEAD)
tagged=0
rc=0
git ls-remote --exit-code origin "refs/tags/$tag" >/dev/null || rc=$?
case "$rc" in
  0)
    git fetch -q origin "refs/tags/$tag:refs/tags/$tag" || die "Tag $tag ist hier und auf origin verschieden."
    tagged=1
    ;;
  2) ;;
  *) die "origin ist nicht erreichbar." ;;
esac
if git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
  [ "$(git rev-parse "refs/tags/$tag^{commit}")" = "$head" ] || die "Tag $tag zeigt auf einen anderen Commit."
fi
# Nach einem Abbruch darf main weitergegangen sein, dann trägt origin den Tag schon.
if [ "$tagged" -eq 1 ]; then
  git merge-base --is-ancestor "$head" "$main" || die "HEAD ist nicht in origin/main enthalten."
else
  [ "$head" = "$main" ] || die "HEAD ist nicht der Stand von origin/main."
fi
[ "$(cat "$release_out/commit")" = "$head" ] || die "$zip ist aus einem anderen Commit gebaut, scripts/release.sh neu starten."
python3 tools/release/appcast.py check "$feed" --version "$version" --build "$build" --url "$archive_url" --zip "$zip" \
  || die "$feed passt nicht zu $zip."
# Die App nimmt nur einen Feed an, den der Schlüssel für die Updates signiert hat (#357).
require_keychain_key
# sign_update meldet den Grund auf stdout, etwa einen abgelehnten Zugriff auf den Schlüsselbund.
"$sparkle_bin/sign_update" --account "$sparkle_account" --verify "$feed" \
  || die "$feed ist nicht mit dem Schlüssel für die Updates signiert, oder der Schlüsselbund gab ihn nicht frei (Meldung darüber)."
ditto -x -k "$zip" "$work/app"
app="$work/app/Amiscara Annotate.app"
codesign --verify --deep --strict "$app" || die "Die Signatur der App in $zip ist ungültig."
xcrun stapler validate "$app" >/dev/null || die "Die App in $zip ist nicht notarisiert."

live=$(live_build) || die "Der veröffentlichte Feed ließ sich nicht lesen: $(feed_url)"
[ -z "$live" ] || [ "$build" -ge "$live" ] || die "Build $build ist kleiner als der veröffentlichte ($live)."

# Liest das Release <tag> nach $work/release.json; Exit 1, wenn es keins gibt.
load_release() {
  gh release view "$1" -R "$release_repo" --json isDraft,assets >"$work/release.json" 2>"$work/error" && return 0
  grep -qi 'not found' "$work/error" || die "Release $1 nicht lesbar: $(cat "$work/error")"
  return 1
}
# Prüfsumme einer Datei im geladenen Release, leer, wenn sie fehlt.
asset_digest() {
  python3 - "$work/release.json" "$1" <<'PY'
import json
import sys

for asset in json.load(open(sys.argv[1]))["assets"]:
    if asset["name"] == sys.argv[2]:
        print(asset.get("digest") or "ohne")
PY
}
# Ein abgebrochener Lauf hinterlässt einen Entwurf, vielleicht mit einer halben Datei. Den hat
# noch niemand gesehen, seine Dateien werden ersetzt.
state=none
if load_release "$tag"; then
  state=$(python3 -c 'import json, sys; print("draft" if json.load(open(sys.argv[1]))["isDraft"] else "public")' "$work/release.json")
fi
if [ "$state" = public ]; then
  for file in "$zip" "$feed"; do
    digest=$(asset_digest "$(basename "$file")")
    [ -z "$digest" ] || [ "$digest" = "sha256:$(sha_of "$file")" ] \
      || die "Release $tag hat schon eine andere Datei $(basename "$file"). Eine veröffentlichte Version nie ersetzen, sondern eine neue bauen."
  done
fi

# --- Freigabe ---
echo "Amiscara Annotate $version (Build $build), Commit ${head:0:7}, geht an $release_repo."
echo "Jede installierte App bekommt dieses Update."
answer=""
read -r -p "Zum Veröffentlichen die Version eintippen: " answer || true
[ "$answer" = "$version" ] || die "Nichts veröffentlicht."

# --- Veröffentlichen ---
step "Tag $tag"
if [ "$tagged" -eq 0 ]; then
  git rev-parse -q --verify "refs/tags/$tag" >/dev/null || git tag -m "Amiscara Annotate $version" "$tag" "$head"
  # Ein Tag nur auf diesem Mac hielte den nächsten Bau auf.
  if ! git push -q origin "refs/tags/$tag"; then
    git tag -d "$tag" >/dev/null
    die "Tag $tag ließ sich nicht auf origin legen. Nichts veröffentlicht."
  fi
fi

step "Release $tag"
if [ "$state" = none ]; then
  # --latest: „Latest“ gehört der App, nicht den PDFium-Paketen im selben Repo.
  gh release create "$tag" "$zip" "$feed" -R "$release_repo" --verify-tag --latest \
    --title "Amiscara Annotate $version" --notes-file "$notes"
elif [ "$state" = draft ]; then
  gh release upload "$tag" "$zip" "$feed" -R "$release_repo" --clobber
  gh release edit "$tag" -R "$release_repo" --draft=false --latest
else
  for file in "$zip" "$feed"; do
    [ -n "$(asset_digest "$(basename "$file")")" ] || gh release upload "$tag" "$file" -R "$release_repo"
  done
fi

# Erst wenn jeder das Zip laden kann, darf der Feed darauf zeigen.
curl -fsSL --retry 5 --retry-all-errors -o "$work/geladen.zip" "$archive_url" || die "$archive_url lässt sich ohne Anmeldung nicht laden, Feed unverändert."
[ "$(sha_of "$work/geladen.zip")" = "$(sha_of "$zip")" ] || die "$archive_url liefert eine andere Datei, Feed unverändert."

step "Feed"
if ! load_release updates; then
  # Vorabversion und nie „Latest“: Das Release trägt nur den Feed.
  gh release create updates -R "$release_repo" --target "$head" --prerelease --latest=false \
    --title "Update-Feed" --notes "Feed, den installierte Apps lesen. Die Versionen stehen in den Releases v…"
fi
gh release upload updates "$feed" -R "$release_repo" --clobber
for _ in 1 2 3 4 5 6; do
  live=$(live_build) || live=""
  [ "$live" != "$build" ] || break
  sleep "${PUBLISH_WAIT:-10}"
done
[ "$live" = "$build" ] || die "Feed hochgeladen, aber unter $(feed_url) steht noch Build '${live}'. In ein paar Minuten nachsehen."

step "Veröffentlicht: https://github.com/$release_repo/releases/tag/$tag"
