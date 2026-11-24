# PDFium

Vorübersetzte PDFium-Binärdateien aus [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries), ohne V8 und XFA.

- Version: festgehalten in [`vendor/pdfium.lock`](../../vendor/pdfium.lock) (Release-Tag und sha256 je Paket).
- Pakete: `pdfium-mac-univ` (macOS, Apple Silicon und Intel), `pdfium-ios-device-arm64`, `pdfium-ios-simulator-arm64` für die Apps, dazu `pdfium-linux-arm64` und `pdfium-linux-x64` für die Engine-Tests unter Linux.
- Lizenz: `LICENSE` (PDFium, BSD-3) und `licenses/` (Drittbibliotheken von PDFium) sind aus den Paketen kopiert. Alle Pakete enthalten dieselben Texte; die Linux-Pakete schreiben `licenses/pdfium.txt` ohne die Kommentarzeichen `// ` am Zeilenanfang.

## Laden und Bauen

`scripts/fetch-pdfium.sh` (läuft auf macOS und Linux, `./setup.sh`, `scripts/check.sh` und `scripts/test-linux.sh` rufen es auf):

1. lädt die Pakete nach `vendor/download/` und prüft sha256 (vorhandene, passende Dateien werden nicht neu geladen), unter Linux nur `pdfium-linux-<arm64|x64>` passend zu `uname -m`,
2. entpackt sie nach `vendor/pdfium-<paket>/` und bricht ab, wenn Version, `args.gn` (V8 und XFA aus) oder die Lizenztexte nicht zu dieser Kopie passen. Verglichen werden dieselben Dateien mit gleichem Inhalt, nachdem `// ` am Zeilenanfang auf beiden Seiten entfernt ist,
3. baut aus der Mac-Dylib ein `pdfium.framework` (ad-hoc signiert) und
4. erzeugt `vendor/pdfium.xcframework` mit den Slices `macos-arm64_x86_64`, `ios-arm64` und `ios-arm64-simulator`.

Unter Linux endet das Skript nach Schritt 2 und meldet den Pfad von `lib/libpdfium.so`.

Am Ende steht ein Fingerprint über das XCFramework. Zwei Läufe mit demselben Lock liefern denselben Wert. `vendor/` bleibt aus Git, nur `vendor/pdfium.lock` ist eingecheckt.

## Update von Hand

1. Neuen Release-Tag wählen, in `vendor/pdfium.lock` Tag und Prüfsummen ersetzen. Die Summen stehen im Feld `digest` der Release-Dateien (`gh api repos/bblanchon/pdfium-binaries/releases/tags/<tag>`) und werden dort gegengeprüft.
2. `scripts/fetch-pdfium.sh` starten. Weichen die Lizenztexte ab, bricht es ab: `LICENSE` und `licenses/` aus `vendor/pdfium-mac-univ/` hierher kopieren, Änderungen im Review ansehen.
3. `PDFIUM_VERSION` in `crates/annotate-engine/src/lib.rs` auf den neuen Tag setzen (ein Test vergleicht sie mit dem Lock), dann `scripts/check.sh`. Wird „Anker-Korpus“ rot, berechnet die neue Version andere Anker: `tests/corpus/anchors.json` mit `AMISCARA_CORPUS_BLESS=1 cargo test -p annotate-anchor --test corpus -- --ignored` neu schreiben und den Unterschied im PR nennen (`docs/anker.md`, `tests/corpus/README.md`).
4. Lock, `PDFIUM_VERSION`, Lizenztexte, gegebenenfalls `anchors.json` und `CHANGELOG.md` gemeinsam committen.
