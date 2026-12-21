#!/usr/bin/env bash
# Veröffentlicht die Webseiten aus site/ im Branch gh-pages, aus dem GitHub Pages sie ausliefert
# (docs/release.md, Abschnitt „Webseiten“). Nur für den Herausgeber: Datenschutzerklärung und
# Support-Seite müssen vorher freigegeben sein. Zeigt den Unterschied und fragt nach.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/apple-common.sh
source scripts/apple-common.sh
[ "$#" -eq 0 ] || die "keine Argumente erwartet."

require_site_texts
require_clean_tree
git fetch -q origin main || die "origin ist nicht erreichbar."
[ "$(git rev-parse HEAD)" = "$(git rev-parse FETCH_HEAD)" ] || die "HEAD ist nicht der Stand von origin/main."

# Der Branch enthält nur den Ordner site/ als Wurzel, mit eigener Historie.
tree=$(git rev-parse HEAD:site)
parent=()
rc=0
git ls-remote --exit-code origin refs/heads/gh-pages >/dev/null || rc=$?
case "$rc" in
  0)
    git fetch -q origin refs/heads/gh-pages || die "gh-pages ließ sich nicht laden."
    before=$(git rev-parse FETCH_HEAD)
    parent=(-p "$before")
    ;;
  2) before=$(git hash-object -t tree /dev/null) ;;
  *) die "origin ist nicht erreichbar." ;;
esac
if [ "$(git rev-parse "$before^{tree}")" = "$tree" ]; then
  step "Schon veröffentlicht: $site_url"
  exit 0
fi

git --no-pager diff "$before" "$tree"
echo "Diese Seiten sind danach für alle sichtbar: $site_url"
answer=""
read -r -p "Zum Veröffentlichen „ja“ eintippen: " answer || true
[ "$answer" = ja ] || die "Nichts veröffentlicht."

# Leere Arrays brechen mit `set -u` im bash des Mac (3.2) ab, daher die Schreibweise mit +.
commit=$(git commit-tree "$tree" ${parent[@]+"${parent[@]}"} -m "Publish site from $(git rev-parse --short HEAD)")
git push -q origin "$commit:refs/heads/gh-pages" || die "gh-pages ließ sich nicht hochladen. Nichts veröffentlicht."
step "Hochgeladen. In ein paar Minuten prüfen: ${site_url}datenschutz.html"
