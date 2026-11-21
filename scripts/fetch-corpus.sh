#!/usr/bin/env bash
# Lädt den Testkorpus aus tests/corpus/corpus.lock nach tests/corpus/pdf und prüft die Prüfsummen.
# Auf macOS erzeugt es zusätzlich die zwei PDFKit-Dateien (generated/cjk.pdf, generated/annots_many.pdf).
set -euo pipefail

usage() {
  cat <<USAGE
Aufruf: scripts/fetch-corpus.sh

Lädt die Dateien aus tests/corpus/corpus.lock nach tests/corpus/pdf und prüft
sha256. Vorhandene Dateien mit passender Summe bleiben. Auf macOS entstehen
dazu generated/cjk.pdf und generated/annots_many.pdf (swift, ohne Prüfsumme),
unter Linux entfallen sie.
USAGE
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
  "") ;;
  *) usage >&2; exit 1 ;;
esac

die() {
  echo "fetch-corpus.sh: $*" >&2
  exit 1
}

for tool in curl mktemp; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool fehlt."
done
if command -v shasum >/dev/null 2>&1; then
  sha_of() { shasum -a 256 "$1" | cut -d' ' -f1; }
elif command -v sha256sum >/dev/null 2>&1; then
  sha_of() { sha256sum "$1" | cut -d' ' -f1; }
else
  die "shasum oder sha256sum fehlt."
fi

cd "$(dirname "$0")/.."
lock=tests/corpus/corpus.lock
dest=tests/corpus/pdf
[ -f "$lock" ] || die "$lock fehlt."

files=()
sums=()
urls=()
n=0
while IFS= read -r line || [ -n "$line" ]; do
  n=$((n + 1))
  line=${line%%#*}
  # shellcheck disable=SC2086
  set -- $line
  [ "$#" -eq 0 ] && continue
  [ "$1" = file ] || die "$lock:$n: unbekannter Eintrag '$1'."
  [ "$#" -eq 4 ] || die "$lock:$n: erwartet 'file <pfad> <sha256> <url>'."
  [[ "$2" =~ ^[A-Za-z0-9_-]+(/[A-Za-z0-9_-]+)*\.pdf$ ]] || die "$lock:$n: ungültiger Pfad '$2'."
  [[ "$2" != generated/* ]] || die "$lock:$n: generated/ ist für erzeugte Dateien reserviert."
  [[ "$3" =~ ^[0-9a-f]{64}$ ]] || die "$lock:$n: ungültige sha256 für $2."
  [[ "$4" =~ ^https:// ]] || die "$lock:$n: URL für $2 muss mit https:// beginnen."
  files+=("$2")
  sums+=("$3")
  urls+=("$4")
done <"$lock"
[ "${#files[@]}" -gt 0 ] || die "$lock: keine Datei."

for i in "${!files[@]}"; do
  name=${files[$i]}
  want=${sums[$i]}
  file=$dest/$name
  mkdir -p "$(dirname "$file")"
  if [ -f "$file" ] && [ "$(sha_of "$file")" = "$want" ]; then
    echo "$name: vorhanden"
    continue
  fi
  [ -f "$file" ] && echo "$name: Prüfsumme weicht ab, lade neu"
  echo "$name: lade ${urls[$i]}"
  tmp=$(mktemp "$dest/.tmp.XXXXXX")
  trap 'rm -f "$tmp"' EXIT
  if ! curl -fsSL --retry 3 -o "$tmp" "${urls[$i]}"; then
    rm -f "$tmp"
    die "$name: Download fehlgeschlagen."
  fi
  got=$(sha_of "$tmp")
  if [ "$got" != "$want" ]; then
    rm -f "$tmp"
    die "$name: Prüfsumme falsch. erwartet $want, erhalten $got."
  fi
  mv "$tmp" "$file"
  trap - EXIT
done

# Erzeugte Dateien (PDFKit und CoreText gibt es nur auf dem Mac).
if [ "$(uname -s)" = Darwin ]; then
  if [ ! -f "$dest/generated/cjk.pdf" ] || [ ! -f "$dest/generated/annots_many.pdf" ]; then
    command -v swift >/dev/null 2>&1 || die "swift fehlt (Xcode oder Command Line Tools), nötig für generated/*.pdf."
    echo "generated: erzeuge cjk.pdf und annots_many.pdf"
    swift tests/corpus/gen-corpus.swift "$dest" >/dev/null
  else
    echo "generated: vorhanden"
  fi
else
  echo "generated: übersprungen (nur auf macOS)"
fi

echo "Testkorpus: ${#files[@]} Dateien in $dest"
