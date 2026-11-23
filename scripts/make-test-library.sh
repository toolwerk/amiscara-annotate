#!/usr/bin/env bash
# Legt eine Testbibliothek mit vielen PDFs an, für die Prüfung von Hand der
# Bibliotheksansicht (docs/app.md, Abschnitt „Bibliothek“): Kopien der PDFs aus
# tests/corpus/pdf mit wechselnden Namen, verteilt auf 10 Unterordner.
set -euo pipefail

usage() {
  cat <<USAGE
Aufruf: scripts/make-test-library.sh <ziel> [anzahl]

Legt im Ordner <ziel> <anzahl> PDFs an (Standard 500), verteilt auf die
Unterordner "Ordner 01" bis "Ordner 10". Quelle sind die PDFs aus
tests/corpus/pdf (zuerst scripts/fetch-corpus.sh). Auf APFS sind die Kopien
Klone und kosten kaum Platz. Ein vorhandenes, nicht leeres <ziel> bleibt
unangetastet.
USAGE
}

die() {
  echo "make-test-library.sh: $*" >&2
  exit 1
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
  "") usage >&2; exit 1 ;;
esac
[ "$#" -le 2 ] || { usage >&2; exit 1; }

target="$1"
count="${2:-500}"
case "$count" in
  '' | *[!0-9]*) die "Anzahl \"$count\" ist keine Zahl." ;;
esac
[ "$count" -ge 1 ] || die "Anzahl muss mindestens 1 sein."

root="$(cd "$(dirname "$0")/.." && pwd)"
corpus="$root/tests/corpus/pdf"
sources=()
if [ -d "$corpus" ]; then
  while IFS= read -r file; do
    sources+=("$file")
  done < <(find "$corpus" -type f -iname '*.pdf' | LC_ALL=C sort)
fi
[ "${#sources[@]}" -gt 0 ] || die "keine PDFs in tests/corpus/pdf. Zuerst scripts/fetch-corpus.sh ausführen."

if [ -e "$target" ]; then
  [ -d "$target" ] || die "$target ist kein Ordner."
  if [ -n "$(ls -A "$target")" ]; then
    die "$target ist nicht leer, nichts angelegt."
  fi
fi
mkdir -p "$target"

# Klonen, wo das Dateisystem es kann, sonst kopieren.
copy() {
  cp -c "$1" "$2" 2>/dev/null || cp --reflink=auto "$1" "$2" 2>/dev/null || cp "$1" "$2"
}

words=(Skript Blatt Übung Kapitel Artikel Bericht Notizen Anhang Lösung Zusammenfassung)
for ((i = 1; i <= count; i++)); do
  folder="$(printf 'Ordner %02d' $(((i - 1) % 10 + 1)))"
  mkdir -p "$target/$folder"
  word="${words[$(((i - 1) / 10 % ${#words[@]}))]}"
  source="${sources[$(((i - 1) % ${#sources[@]}))]}"
  copy "$source" "$target/$folder/$word $i.pdf"
done

echo "$count PDFs in $target angelegt."
