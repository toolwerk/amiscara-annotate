#!/usr/bin/env bash
# Engine-Spike Amiscara Annotate: Korpus holen, bauen, messen.
#
#   ./run.sh fetch     Testkorpus und PDFium-Binaries laden (corpus/, vendor/)
#   ./run.sh build     alle Benches bauen (Release) und PDFKit-CLI kompilieren
#   ./run.sh bench     Geschwindigkeit und Speicher messen  -> out/results/bench_<engine>.jsonl
#   ./run.sh render    Vergleichsbilder + Pixeldiff          -> out/render/, out/results/diff.jsonl
#   ./run.sh annot     Annotationen/Formulare schreiben       -> out/annot/, out/results/annot.jsonl
#   ./run.sh size      Binaergroessen                         -> out/results/size.txt
#   ./run.sh cross     Cross-Compile-Checks iOS/Android       -> out/results/cross.txt
#   ./run.sh all       alles nacheinander
#   ./run.sh table     Ergebnistabellen aus out/results ausgeben
set -euo pipefail
cd "$(dirname "$0")"

PDFIUM_TAG="chromium/8165"
export PDFIUM_LIB_DIR="$PWD/vendor/pdfium-mac-arm64/lib"
BIN="$PWD/target/release"
# Einzelne Engines: ENGINES="hayro oxide" ./run.sh bench
read -r -a ENGINES <<< "${ENGINES:-pdfium mupdf hayro poppler pdfkit oxide}"
RES=out/results
mkdir -p "$RES" corpus vendor

TEXT=corpus/iso32000.pdf
SCAN=corpus/scan_cu31924028972333.pdf
MAP=corpus/usgs_sf_north.pdf
FORM=corpus/f1040.pdf
ANNOTS=corpus/generated/annots_many.pdf

fetch() {
  local pj=https://raw.githubusercontent.com/mozilla/pdf.js/master/test/pdfs
  dl() { [ -s "$2" ] || curl -sSfL -A "engine-spike" -o "$2" "$1"; }
  dl https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf "$TEXT"
  dl https://archive.org/download/cu31924028972333/cu31924028972333.pdf "$SCAN"
  dl https://prd-tnm.s3.amazonaws.com/StagedProducts/Maps/USTopo/PDF/CA/CA_San_Francisco_North_20211230_TM_geo.pdf "$MAP"
  dl https://www.irs.gov/pub/irs-pdf/f1040.pdf "$FORM"
  dl https://www.irs.gov/pub/irs-pdf/fw9.pdf corpus/fw9.pdf
  mkdir -p corpus/tricky corpus/annots
  for f in alphatrans blendmode Type3WordSpacing ArabicCIDTrueType cid_cff issue18768_type3 \
           ccitt_EndOfBlock_false bug_jpx arial_unicode_ab_cidfont; do
    dl "$pj/$f.pdf" "corpus/tricky/$f.pdf"
  done
  for f in annotation-highlight annotation-ink-without-appearance annotation-caret-ink annotation-line \
           annotation-square-circle annotation-polyline-polygon annotation-freetext annotation-stamp \
           annotation-strikeout annotation-underline annotation-squiggly annotation-fileattachment \
           annotation-text-widget annotation-choice-widget annotation-button-widget annotation-link-text-popup; do
    dl "$pj/$f.pdf" "corpus/annots/$f.pdf"
  done
  for p in mac-arm64 ios-device-arm64 android-arm64; do
    if [ ! -d "vendor/pdfium-$p" ]; then
      dl "https://github.com/bblanchon/pdfium-binaries/releases/download/$PDFIUM_TAG/pdfium-$p.tgz" "vendor/pdfium-$p.tgz"
      mkdir -p "vendor/pdfium-$p" && tar -xzf "vendor/pdfium-$p.tgz" -C "vendor/pdfium-$p"
    fi
  done
  [ -s "$ANNOTS" ] || swift pdfkit/gen-corpus.swift corpus
}

build() {
  cargo build --release --workspace
  swiftc -O -o "$BIN/bench-pdfkit" pdfkit/bench-pdfkit.swift
}

# Maximaler Speicher (RSS, MB) eines Aufrufs; JSON-Zeile des Benches bekommt "rss_mb" dazu.
with_rss() {
  local tmp; tmp=$(mktemp)
  local line
  line=$(/usr/bin/time -l "$@" 2>"$tmp" | tail -1)
  local rss; rss=$(awk '/maximum resident set size/ {print $1}' "$tmp")
  rm -f "$tmp"
  python3 -I -c 'import json,sys; d=json.loads(sys.argv[1]); d["rss_mb"]=round(int(sys.argv[2])/1048576,1); print(json.dumps(d))' "$line" "$rss"
}

bench() {
  for e in "${ENGINES[@]}"; do
    local b="$BIN/bench-$e" out=$RES/bench_$e.jsonl
    : > "$out"
    echo "== $e" >&2
    for f in "$TEXT" "$SCAN" "$MAP"; do with_rss "$b" open "$f" 5 >> "$out"; done
    for s in 1 2 3; do
      with_rss "$b" render "$TEXT" 0 $s 7 >> "$out"
      with_rss "$b" render "$TEXT" 747 $s 7 >> "$out"
      with_rss "$b" render "$SCAN" 10 $s 7 >> "$out"
      with_rss "$b" render "$MAP" 0 $s 3 >> "$out"
    done
    for t in 1 8; do
      with_rss "$b" thumbs "$TEXT" 200 $t >> "$out"
      with_rss "$b" thumbs "$SCAN" 200 $t >> "$out"
    done
    with_rss "$b" text "$TEXT" >> "$out"
    with_rss "$b" text "$SCAN" >> "$out"
    with_rss "$b" search "$TEXT" "annotation" 3 >> "$out"
    with_rss "$b" search "$SCAN" "philosophy" 3 >> "$out"
  done
}

render() {
  local out=$RES/diff.jsonl; : > "$out"
  local files=(corpus/tricky/*.pdf corpus/annots/*.pdf corpus/generated/*.pdf "$FORM" corpus/fw9.pdf)
  for e in "${ENGINES[@]}"; do
    for f in "${files[@]}"; do "$BIN/bench-$e" pngs "$f" 2 "out/render/$e" "0" > /dev/null || echo "FEHLER $e $f" >&2; done
    "$BIN/bench-$e" pngs "$TEXT" 2 "out/render/$e" "0,10,747" > /dev/null
    "$BIN/bench-$e" pngs "$SCAN" 2 "out/render/$e" "10" > /dev/null
    "$BIN/bench-$e" pngs "$MAP" 1 "out/render/$e" "0" > /dev/null
  done
  mkdir -p out/render/diff
  for png in out/render/pdfium/*.png; do
    local name; name=$(basename "$png")
    for e in "${ENGINES[@]}"; do
      [ "$e" = pdfium ] && continue
      [ -f "out/render/$e/$name" ] || { echo "{\"a\":\"$png\",\"b\":\"out/render/$e/$name\",\"missing\":true}" >> "$out"; continue; }
      "$BIN/pixdiff" "$png" "out/render/$e/$name" "out/render/diff/${e}_$name" >> "$out"
    done
  done
}

annot() {
  local out=$RES/annot.jsonl; : > "$out"
  local hl=(10 70 34 260 46) form=(0 40 700 200 712 "f1_01[0]=Amiscara Test")
  mkdir -p out/annot
  for f in "$ANNOTS" "$FORM"; do
    "$BIN/pdfium-annot" list "$f" >> "$out"
    "$BIN/mupdf-annot" list "$f" >> "$out"
    "$BIN/bench-pdfkit" annot_list "$f" >> "$out"
  done
  "$BIN/annot-lopdf" "$TEXT" out/annot/lopdf_incr.pdf "${hl[@]}" >> "$out"
  "$BIN/annot-lopdf" "$FORM" out/annot/lopdf_form.pdf "${form[@]}" >> "$out"
  "$BIN/mupdf-annot" write "$TEXT" out/annot/mupdf_incr.pdf "${hl[@]}" >> "$out"
  "$BIN/mupdf-annot" write "$FORM" out/annot/mupdf_form.pdf "${form[@]}" >> "$out"
  "$BIN/pdfium-annot" incremental "$TEXT" out/annot/pdfium_incr.pdf "${hl[@]}" >> "$out"
  "$BIN/pdfium-annot" write "$TEXT" out/annot/pdfium_full.pdf "${hl[@]}" >> "$out"
  "$BIN/pdfium-annot" write "$FORM" out/annot/pdfium_form.pdf "${form[0]}" "${form[@]:1:4}" "topmostSubform[0].Page1[0].${form[5]}" >> "$out"
  "$BIN/bench-pdfkit" annot "$TEXT" out/annot/pdfkit_save.pdf "${hl[@]}" >> "$out"
  "$BIN/bench-pdfkit" annot "$FORM" out/annot/pdfkit_form.pdf "${form[@]}" >> "$out"
  for f in lopdf_incr mupdf_incr pdfium_incr pdfium_full pdfkit_save; do python3 -I tools/check_save.py "$TEXT" "out/annot/$f.pdf" >> "$out"; done
  for f in lopdf_form mupdf_form pdfium_form pdfkit_form; do
    python3 -I tools/check_save.py "$FORM" "out/annot/$f.pdf" >> "$out"
    "$BIN/pdfium-annot" list "out/annot/$f.pdf" >> "$out"
  done
  # Gegenproben: geschriebene Dateien in jeder Engine rendern (Seite 11, Fusszeile)
  for f in lopdf_incr mupdf_incr pdfium_incr pdfkit_save; do
    for e in pdfium mupdf hayro pdfkit; do
      "$BIN/bench-$e" pngs "out/annot/$f.pdf" 2 "out/annot/render/$e" "10" > /dev/null
    done
  done
}

size() {
  cargo build --profile minsize -p bench-pdfium -p bench-mupdf -p bench-hayro -p bench-oxide -p annot-lopdf -p pixdiff 2>/dev/null
  {
    echo "# Bytes, Profil minsize (opt-level=s, lto=fat, strip, panic=abort), aarch64-apple-darwin"
    for b in pixdiff bench-hayro bench-oxide bench-mupdf bench-pdfium annot-lopdf; do
      printf "%-14s %s\n" "$b" "$(stat -f %z target/minsize/$b)"
    done
    printf "%-14s %s\n" "libpdfium.dylib(mac)" "$(stat -f %z vendor/pdfium-mac-arm64/lib/libpdfium.dylib)"
    printf "%-14s %s\n" "libpdfium.dylib(ios)" "$(stat -f %z vendor/pdfium-ios-device-arm64/lib/libpdfium.dylib)"
    [ -f vendor/pdfium-android-arm64/lib/libpdfium.so ] && printf "%-14s %s\n" "libpdfium.so(android)" "$(stat -f %z vendor/pdfium-android-arm64/lib/libpdfium.so)"
  } > $RES/size.txt
  cat $RES/size.txt
}

cross() {
  # Ohne gemeinsames Deployment-Target baut cc die C-Teile fuer das SDK (iOS 27),
  # rustc linkt aber fuer iOS 10 -> ___chkstk_darwin fehlt.
  export IPHONEOS_DEPLOYMENT_TARGET=17.0
  {
    for t in aarch64-apple-ios aarch64-linux-android; do
      for p in bench-hayro annot-lopdf bench-pdfium bench-mupdf; do
        local env=()
        if [ "$t" = aarch64-linux-android ]; then
          local ndk; ndk=$(ls -d "$HOME"/Library/Android/sdk/ndk/* | tail -1)
          local tc="$ndk/toolchains/llvm/prebuilt/darwin-x86_64/bin"
          env=(CC_aarch64_linux_android="$tc/aarch64-linux-android26-clang"
               CXX_aarch64_linux_android="$tc/aarch64-linux-android26-clang++"
               BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android="--sysroot=$tc/../sysroot --target=aarch64-linux-android26"
               AR_aarch64_linux_android="$tc/llvm-ar"
               CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$tc/aarch64-linux-android26-clang")
        fi
        if env "${env[@]}" cargo build --release --target "$t" -p "$p" > "out/results/cross_${t}_$p.log" 2>&1; then
          echo "$t $p OK"
        else
          echo "$t $p FEHLER (siehe out/results/cross_${t}_$p.log)"
        fi
      done
    done
  } | tee $RES/cross.txt
}

table() { python3 -I tools/tables.py "$RES"; }

case "${1:-all}" in
  fetch) fetch ;; build) build ;; bench) bench ;; render) render ;; annot) annot ;;
  size) size ;; cross) cross ;; table) table ;;
  all) fetch; build; bench; render; annot; size; cross; table ;;
  *) echo "unbekannt: $1" >&2; exit 1 ;;
esac
