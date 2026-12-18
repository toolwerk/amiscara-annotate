#!/usr/bin/env bash
# Messung der Zielwerte aus Umsetzungsplan, Abschnitt 7 (#52), auf dem Mac. Ohne Argument
# nur Ausgabe, mit --bericht zusätzlich ein neuer Abschnitt oben in docs/messwerte.md.
# Gemessen wird die Messfassung „Amiscara Annotate Bench“ (eigene Kennung, eigener
# Datenordner), nie die installierte App. Läuft nicht in check.sh; ein Wert über dem Ziel
# lässt Exit 0, eine Messung ohne Wert gibt Exit 1. Beschrieben in docs/messwerte.md.
set -euo pipefail
# Zahlen mit Punkt, auch unter deutscher Sprache (printf, awk).
unset LC_ALL
export LC_NUMERIC=C

usage() {
  cat <<USAGE
Aufruf: scripts/bench.sh [--bericht]

Misst auf dem Mac Kaltstart, Öffnen, Blättern, Markierung bis Log, Abgleich, Suche und
Speicher und zeigt sie mit Ziel und Status. --bericht schreibt das Ergebnis zusätzlich
als neuen Abschnitt oben in docs/messwerte.md. Der erste Lauf fragt, ob das Testprogramm
die App steuern darf; während des Laufs (rund 10 Minuten) Maus und Tastatur ruhen lassen.
USAGE
}

die() {
  echo "bench.sh: $*" >&2
  exit 1
}

report=0
case "${1:-}" in
  "") ;;
  --bericht) report=1 ;;
  -h | --help) usage; exit 0 ;;
  *) usage >&2; exit 1 ;;
esac
[ "$#" -le 1 ] || { usage >&2; exit 1; }
[ "$(uname -s)" = "Darwin" ] || die "läuft nur auf macOS."

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"
for tool in cargo xcodebuild xcodegen swiftc; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool fehlt (siehe README.md, Abschnitt Setup)."
done

CORPUS="$ROOT/tests/corpus/pdf"
for file in iso32000.pdf scan_cu31924028972333.pdf usgs_sf_north.pdf columns/tracemonkey.pdf f1040.pdf; do
  [ -f "$CORPUS/$file" ] || die "$CORPUS/$file fehlt. Zuerst scripts/fetch-corpus.sh ausführen."
done

TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
OUT="$TARGET/bench"
LIBRARY="$OUT/bibliothek"
XCODE_DATA="$TARGET/xcode-bench"
mkdir -p "$OUT"

# Nur die Messfassung: jede andere Kennung bricht ab, damit die installierte App und ihre
# Daten unberührt bleiben.
BENCH_ID="net.staude.amiscara.annotate.bench"
APP_ID="net.staude.amiscara.annotate"
reset_bench() {
  local id="$1"
  [ "$id" = "$BENCH_ID" ] || die "verweigert: $id ist nicht die Messfassung."
  rm -rf "$HOME/Library/Application Support/$id" "$HOME/Library/Caches/$id" \
    "$HOME/Library/Saved Application State/$id.savedState"
  defaults delete "$id" >/dev/null 2>&1 || true
}

# Stand der Daten der installierten App (Dateien in Datenordner und Cache, Einstellungen),
# vor und nach dem Lauf gleich; geprüft vor dem Bericht und bei jedem Ende des Skripts.
app_stamp() {
  local dir
  for dir in "$HOME/Library/Application Support/$APP_ID" "$HOME/Library/Caches/$APP_ID"; do
    [ -d "$dir" ] && find "$dir" -type f -exec stat -f '%m %z %N' {} + 2>/dev/null | LC_ALL=C sort
  done
  stat -f '%m %z %N' "$HOME/Library/Preferences/$APP_ID.plist" 2>/dev/null || true
}
# Eine laufende installierte App schreibt selbst (Abgleich, Lesestelle): vorher beenden.
pgrep -f "/Amiscara Annotate.app/Contents/MacOS/" >/dev/null \
  && die "Amiscara Annotate läuft. Bitte beenden, die Prüfung ihrer Daten wäre sonst nicht verlässlich."
app_before="$(app_stamp)"
check_app_untouched() {
  [ "$(app_stamp)" = "$app_before" ] && return 0
  echo "bench.sh: Daten der installierten App ($APP_ID) haben sich während des Laufs geändert." >&2
  return 1
}
log_pid=""
BUILT="$XCODE_DATA/Build/Products/Bench/Amiscara Annotate Bench.app"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
cleanup() {
  local rc=$?
  set +e
  [ -n "$log_pid" ] && kill "$log_pid" 2>/dev/null
  # Die Messfassung nicht für Links und PDFs angemeldet lassen: abmelden und löschen, sonst
  # trägt Launch Services das liegengebliebene Programm später wieder ein.
  if [ -d "$BUILT" ]; then
    "$LSREGISTER" -u "$BUILT" >/dev/null 2>&1
    rm -rf "$BUILT"
  fi
  check_app_untouched || rc=1
  exit "$rc"
}
trap cleanup EXIT

if [ ! -d "$LIBRARY" ] || [ -z "$(ls -A "$LIBRARY")" ]; then
  echo "==> Bibliothek mit 500 PDFs in $LIBRARY"
  scripts/make-test-library.sh "$LIBRARY" 500
fi
# Ohne Begleitordner: jeder Lauf beginnt mit derselben Bibliothek.
rm -rf "$LIBRARY/Amiscara Annotate"

missing=()
VALUE_SMOKE="" VALUE_INDEX="" VALUE_SYNC=""

echo "==> Kern als XCFramework (release)"
scripts/build-ffi.sh release >/dev/null

echo "==> Markierung bis Eintrag im Log (scripts/ffi-smoke.sh)"
# Ein Wert über dem Ziel lässt die Prüfung scheitern, der Wert zählt trotzdem.
smoke="$(scripts/ffi-smoke.sh 2>&1)" || printf '%s\n' "$smoke" | tail -5 >&2
VALUE_SMOKE="$(printf '%s\n' "$smoke" | sed -n 's/.*Markierung bis Eintrag im Log: Median \([0-9.]*\) ms.*/\1/p' | head -1)"

echo "==> Suche in 500 PDFs (Index-Messtest)"
index="$(cargo test -p annotate-index --release --test bench --locked -- --ignored --nocapture 2>&1)" \
  || printf '%s\n' "$index" | tail -20 >&2
VALUE_INDEX="$(printf '%s\n' "$index" | sed -n 's/.*längste Suche: \([0-9.]*\) ms.*/\1/p' | head -1)"

echo "==> Änderung eines anderen Geräts (Kern, release)"
if sync="$(cargo test -p annotate-core --release --lib --locked bench_other_device_visible -- --ignored --nocapture 2>&1)"; then
  VALUE_SYNC="$(printf '%s\n' "$sync" | sed -n 's/.*gelesen: Median \([0-9.]*\) ms.*/\1/p' | head -1)"
else
  printf '%s\n' "$sync" | tail -20 >&2
fi

echo "==> Messfassung bauen und messen (rund 10 Minuten, Maus und Tastatur ruhen lassen)"
xcodegen generate --quiet --spec apps/AmiscaraAnnotate/project.yml
LOG_FILE="$OUT/app.log"
XCODE_LOG="$OUT/xcodebuild.log"
XCODE_ARGS=(-project apps/AmiscaraAnnotate/AmiscaraAnnotate.xcodeproj -scheme AmiscaraAnnotateBench
  -destination platform=macOS -derivedDataPath "$XCODE_DATA")
xcodebuild build-for-testing "${XCODE_ARGS[@]}" >"$XCODE_LOG" 2>&1 \
  || die "Messfassung nicht gebaut, Ausgabe in $XCODE_LOG"
# Vor dem ersten Start: gebaut ist wirklich die Messfassung mit ihrer eigenen Kennung.
[ -d "$BUILT" ] || die "$BUILT fehlt nach dem Bauen."
built_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$BUILT/Contents/Info.plist")"
[ "$built_id" = "$BENCH_ID" ] || die "gebaut wurde $built_id statt $BENCH_ID."
reset_bench "$BENCH_ID"
# Info-Einträge stehen nur im Speicher des Systemprotokolls: mitschreiben, solange gemessen wird.
log stream --style compact --level info \
  --predicate 'subsystem == "net.staude.amiscara.annotate" AND processImagePath CONTAINS "Amiscara Annotate Bench.app"' \
  >"$LOG_FILE" 2>/dev/null &
log_pid=$!
sleep 1
ui_ok=1
TEST_RUNNER_AMISCARA_BENCH_LIBRARY="$LIBRARY" TEST_RUNNER_AMISCARA_BENCH_CORPUS="$CORPUS" \
  xcodebuild test-without-building "${XCODE_ARGS[@]}" >>"$XCODE_LOG" 2>&1 || ui_ok=0
sleep 2
kill "$log_pid" 2>/dev/null || true
log_pid=""
[ "$ui_ok" -eq 1 ] || echo "bench.sh: xcodebuild test gescheitert, Ausgabe in $XCODE_LOG" >&2
reset_bench "$BENCH_ID"

# Median und Maximum der Zahlen auf stdin; leer ohne Zahl.
stats() {
  sort -n | awk '{ v[NR] = $1 } END { if (NR == 0) exit; m = (NR % 2) ? v[(NR + 1) / 2] : (v[NR / 2] + v[NR / 2 + 1]) / 2; printf "%.0f %.0f\n", m, v[NR] }'
}
# Durchschnitt einer `measured`-Zeile von xcodebuild, nach dem Namen der Metrik.
measured() {
  grep -F "measured [$1" "$XCODE_LOG" 2>/dev/null | sed -n 's/.*average: \(-\{0,1\}[0-9.]*\).*/\1/p' | head -1
}
# Höchster Wert einer `measured`-Zeile (`values: [a, b, c]`), nach dem Namen der Metrik.
measured_max() {
  grep -F "measured [$1" "$XCODE_LOG" 2>/dev/null | head -1 | sed -n 's/.*values: \[\([^]]*\)\].*/\1/p' \
    | tr ',' '\n' | awk 'NF { v = $1 + 0; if (!n || v > m) m = v; n++ } END { if (n) printf "%.0f\n", m }'
}
# Ob ein Messlauf aus BenchTests bestanden hat; nur dann zählen seine Werte.
passed() {
  grep -q "BenchTests $1\]' passed" "$XCODE_LOG" 2>/dev/null
}

startup="" opening="" scroll="" launch="" hitch="" fps="" memory=""
if passed test1ColdStart; then
  # Vor dem ersten Öffnen stehen der Vorstart (leerer Datenordner), ein möglicher
  # Aufwärmlauf und die fünf Messstarts von test1ColdStart, zuletzt der Start von test2Open.
  # Es zählen die fünf vor diesem letzten.
  startup="$(awk '/Erste Seite scharf nach/ { exit } { if (match($0, /Bibliothek sichtbar nach [0-9]+ ms/)) {
      v = substr($0, RSTART, RLENGTH); gsub(/[^0-9]/, "", v); print v } }' "$LOG_FILE" | sed '$d' | tail -5)"
  [ "$(printf '%s\n' "$startup" | grep -c .)" -eq 5 ] && startup="$(printf '%s\n' "$startup" | stats)" || startup=""
  launch="$(measured "Duration (AppLaunch)")"
fi
if passed test2Open; then
  # Die ersten 15 Einträge sind die fünf Dokumente je dreimal aus test2Open; test3Scroll und
  # test4LargePlanMemory öffnen danach noch je eins.
  opening="$(sed -n 's/.*Erste Seite scharf nach \([0-9]*\) ms.*/\1/p' "$LOG_FILE" | head -15)"
  [ "$(printf '%s\n' "$opening" | grep -c .)" -eq 15 ] && opening="$(printf '%s\n' "$opening" | stats)" || opening=""
fi
if passed test3Scroll; then
  # Nur test3Scroll blättert in großem Umfang und schließt danach den Tab: sein Bericht hat
  # die meisten Bilder (test2Open meldet höchstens das Ansteuern der Lesestelle).
  scroll="$(sed -n 's/.*Blättern: \([0-9]*\) von \([0-9]*\) Bildern.*/\1 \2/p' "$LOG_FILE" | sort -k2 -n | tail -1)"
  hitch="$(measured "Hitch Time Ratio")"
  fps="$(measured "Frame Rate")"
fi
# Höchster belegter Speicher der App während des Messblocks (kB).
passed test4LargePlanMemory && memory="$(measured_max "Memory Peak Physical")"

# Ziele aus docs/umsetzungsplan.md, Abschnitt 7; bei einer Änderung dort hier nachziehen.
# Die 300 ms beim Abgleich sind FolderWatcher.latency in der App.
rows=()
# Zeile: Messung|Ziel|Mac|Status. Ohne Wert kommt die Messung in `missing`.
row() {
  local name="$1" goal="$2" value="$3" within="$4"
  if [ -z "$value" ]; then
    missing+=("$name")
    rows+=("$name|$goal|kein Wert|nicht gemessen")
  elif [ "$within" -eq 1 ]; then
    rows+=("$name|$goal|$value|im Ziel")
  else
    rows+=("$name|$goal|$value|über Ziel")
  fi
}
below() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a < b) }'; }

if [ -n "$startup" ]; then
  read -r median maximum <<<"$startup"
  text="$median ms (Median, Maximum $maximum ms)"
  [ -n "$launch" ] && text="$text, Start bis bereit $(awk -v s="$launch" 'BEGIN { printf "%.0f", s * 1000 }') ms"
  below "$median" 1000 && ok=1 || ok=0
  row "Kaltstart bis Bibliothek sichtbar" "unter 1 s" "$text" "$ok"
else
  row "Kaltstart bis Bibliothek sichtbar" "unter 1 s" "" 0
fi
if [ -n "$opening" ]; then
  read -r median maximum <<<"$opening"
  below "$median" 300 && ok=1 || ok=0
  row "Dokument öffnen bis erste Seite scharf" "unter 300 ms" "$median ms (Median, Maximum $maximum ms)" "$ok"
else
  row "Dokument öffnen bis erste Seite scharf" "unter 300 ms" "" 0
fi
if [ -n "$scroll" ]; then
  read -r empty frames <<<"$scroll"
  text="$empty von $frames Bildern mit leerer Kachel"
  [ -n "$fps" ] && text="$text, $(printf '%.0f' "$fps") Bilder/s"
  [ -n "$hitch" ] && text="$text, Ruckeln $(printf '%.1f' "$hitch") ms/s"
  ok=1
  [ "$empty" -eq 0 ] || ok=0
  if [ -n "$fps" ] && ! below 59.5 "$fps"; then ok=0; fi
  row "Blättern ohne leere Kachel" "60 Bilder/s, ProMotion 120" "$text" "$ok"
else
  row "Blättern ohne leere Kachel" "60 Bilder/s, ProMotion 120" "" 0
fi
rows+=("Stiftlatenz auf dem iPad|höchstens 5 ms über PencilKit|nur iPad|von Hand")
if [ -n "$VALUE_SMOKE" ]; then
  below "$VALUE_SMOKE" 50 && ok=1 || ok=0
  row "Markierung bis Eintrag im Log" "unter 50 ms" "$VALUE_SMOKE ms (Median)" "$ok"
else
  row "Markierung bis Eintrag im Log" "unter 50 ms" "" 0
fi
if [ -n "$VALUE_SYNC" ]; then
  total="$(awk -v v="$VALUE_SYNC" 'BEGIN { printf "%.0f", v + 300 }')"
  below "$total" 2000 && ok=1 || ok=0
  row "Änderung eines anderen Geräts sichtbar" "unter 2 s" "$total ms (Abgleich $VALUE_SYNC ms + 300 ms Beobachter)" "$ok"
else
  row "Änderung eines anderen Geräts sichtbar" "unter 2 s" "" 0
fi
if [ -n "$VALUE_INDEX" ]; then
  below "$VALUE_INDEX" 200 && ok=1 || ok=0
  row "Suche in 500 PDFs" "unter 200 ms" "$VALUE_INDEX ms (längste von 20)" "$ok"
else
  row "Suche in 500 PDFs" "unter 200 ms" "" 0
fi
if [ -n "$memory" ]; then
  mb="$(awk -v k="$memory" 'BEGIN { printf "%.0f", k / 1024 }')"
  below "$mb" 600 && ok=1 || ok=0
  row "Speicher beim großen Plan" "unter 600 MB (iPad)" "$mb MB (Anhaltspunkt)" "$ok"
else
  row "Speicher beim großen Plan" "unter 600 MB (iPad)" "" 0
fi

echo
printf '%-42s %-30s %-60s %s\n' "Messung" "Ziel" "Mac" "Status"
for line in "${rows[@]}"; do
  IFS='|' read -r name goal value status <<<"$line"
  printf '%-42s %-30s %-60s %s\n' "$name" "$goal" "$value" "$status"
done

if [ "$report" -eq 1 ]; then
  [ "${#missing[@]}" -eq 0 ] || die "kein Bericht, ohne Wert: ${missing[*]}"
  version="$(sed -n 's/.*MARKETING_VERSION: "\(.*\)".*/\1/p' apps/AmiscaraAnnotate/project.yml | head -1)"
  title="$version"
  if [ -z "$(git tag -l 'v*')" ]; then
    title="$version, vor dem ersten Release"
  elif ! git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
    title="$version, vor dem Release"
  fi
  section="$OUT/abschnitt.md"
  {
    echo "### $title"
    echo
    echo "Gemessen am $(date +%Y-%m-%d) auf Commit \`$(git rev-parse --short HEAD)\`, Mac \`$(sysctl -n hw.model)\`, macOS $(sw_vers -productVersion)."
    echo
    echo "| Messung | Ziel | Mac | iPad | Status |"
    echo "|---|---|---|---|---|"
    for line in "${rows[@]}"; do
      IFS='|' read -r name goal value status <<<"$line"
      case "$name" in
        Stiftlatenz*) echo "| $name | $goal | - | offen | von Hand |" ;;
        *) echo "| $name | $goal | $value | offen | $status |" ;;
      esac
    done
    echo
  } >"$section"
  check_app_untouched || die "kein Bericht geschrieben."
  doc="docs/messwerte.md"
  marker="<!-- bench.sh: neue Berichte unter dieser Zeile -->"
  grep -qF "$marker" "$doc" || die "$doc hat die Zeile \"$marker\" nicht."
  awk -v marker="$marker" -v file="$section" '
    { print }
    $0 == marker { print ""; while ((getline line < file) > 0) print line }
  ' "$doc" >"$doc.neu"
  mv "$doc.neu" "$doc"
  echo "Bericht oben in $doc eingetragen."
fi

if [ "${#missing[@]}" -gt 0 ]; then
  echo "bench.sh: ohne Wert: ${missing[*]}" >&2
  exit 1
fi
