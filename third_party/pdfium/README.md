# PDFium

Vorübersetzte PDFium-Binärdateien aus [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries), ohne V8 und XFA.

- Version: festgehalten in [`vendor/pdfium.lock`](../../vendor/pdfium.lock) (Release-Tag und sha256 je Paket).
- Pakete: `pdfium-mac-univ` (macOS, Apple Silicon und Intel), `pdfium-ios-device-arm64`, `pdfium-ios-simulator-arm64`.
- Lizenz: `LICENSE` (PDFium, BSD-3) und `licenses/` (Drittbibliotheken von PDFium) sind aus den Paketen kopiert. Alle drei Pakete enthalten dieselben Texte.

## Laden und Bauen

`scripts/fetch-pdfium.sh` (läuft nur auf macOS, `./setup.sh` ruft es auf):

1. lädt die Pakete nach `vendor/download/` und prüft sha256 (vorhandene, passende Dateien werden nicht neu geladen),
2. entpackt sie nach `vendor/pdfium-<paket>/` und bricht ab, wenn Version, `args.gn` (V8 und XFA aus) oder die Lizenztexte nicht zu dieser Kopie passen,
3. baut aus der Mac-Dylib ein `pdfium.framework` (ad-hoc signiert) und
4. erzeugt `vendor/pdfium.xcframework` mit den Slices `macos-arm64_x86_64`, `ios-arm64` und `ios-arm64-simulator`.

Am Ende steht ein Fingerprint über das XCFramework. Zwei Läufe mit demselben Lock liefern denselben Wert. `vendor/` bleibt aus Git, nur `vendor/pdfium.lock` ist eingecheckt.

## Update von Hand

1. Neuen Release-Tag wählen, in `vendor/pdfium.lock` Tag und Prüfsummen ersetzen. Die Summen stehen im Feld `digest` der Release-Dateien (`gh api repos/bblanchon/pdfium-binaries/releases/tags/<tag>`) und werden dort gegengeprüft.
2. `scripts/fetch-pdfium.sh` starten. Weichen die Lizenztexte ab, bricht es ab: `LICENSE` und `licenses/` aus `vendor/pdfium-mac-univ/` hierher kopieren, Änderungen im Review ansehen.
3. Lock, Lizenztexte und `CHANGELOG.md` gemeinsam committen.
