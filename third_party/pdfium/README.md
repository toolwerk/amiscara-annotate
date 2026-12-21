# PDFium

PDFium für Mac und iPad bauen wir selbst aus den Quellen (`https://pdfium.googlesource.com/pdfium.git`), ohne V8 und XFA. Die Linux-Pakete für die Engine-Tests in Docker kommen bis V2 noch aus einem fremden Bau, weil sie nicht ausgeliefert werden; der eigene Linux-Bau kommt mit der Desktop-Hülle.

- Version: festgehalten in [`vendor/pdfium.lock`](../../vendor/pdfium.lock): `tag` ist der PDFium-Branch (zugleich `PDFIUM_VERSION` in `crates/annotate-engine/src/lib.rs`), `version` die Versionsnummer im Paket, `commit` der gebaute PDFium-Commit auf diesem Branch, dann je Quelle `release <owner/repo> <release-tag>` und darunter je Paket `asset <datei> <sha256>`. Ein `asset` vor dem ersten `release` ist ein Fehler.
- Pakete aus dem eigenen Bau: `pdfium-mac-univ` (macOS, Apple Silicon und Intel), `pdfium-ios-device-arm64`, `pdfium-ios-simulator-arm64`, als Release im eigenen Repo `toolwerk/amiscara-annotate`. Dazu `pdfium-linux-arm64` und `pdfium-linux-x64` für die Engine-Tests unter Linux.
- Lizenz: `LICENSE` (PDFium, BSD-3) und `licenses/` (Drittbibliotheken, die in den eigenen Bau eingehen) sind aus dem eigenen Paket kopiert. Die Lizenzanzeige der App (`docs/app.md`, Abschnitt „Lizenzen“) baut auf dieser Liste auf.

## Laden

`scripts/fetch-pdfium.sh` (läuft auf macOS und Linux, `./setup.sh`, `scripts/check.sh` und `scripts/test-linux.sh` rufen es auf):

1. lädt die Pakete nach `vendor/download/` und prüft sha256 (vorhandene, passende Dateien werden nicht neu geladen), unter Linux nur `pdfium-linux-<arm64|x64>` passend zu `uname -m`. Alle Pakete lädt es mit `curl` von der Release-Adresse ihrer Quelle, ohne Anmeldung bei GitHub. Weicht eine Prüfsumme ab, bricht es ab und behält die Datei nicht (Test mit Attrappe: `tools/pdfium/test_fetch.py`, in `scripts/check.sh`),
2. entpackt sie nach `vendor/pdfium-<paket>/` und bricht ab, wenn `BUILD` in `VERSION` nicht zu `tag` passt oder `args.gn` V8 oder XFA nicht ausschaltet. Bei den eigenen Paketen müssen zusätzlich die Lizenztexte zu dieser Kopie passen (dieselben Dateien mit gleichem Inhalt, nachdem `// ` am Zeilenanfang auf beiden Seiten entfernt ist),
3. baut aus der Mac-Dylib ein `pdfium.framework` (`net.staude.amiscara.annotate.pdfium`, ad-hoc signiert),
4. legt `PrivacyInfo.xcprivacy` aus diesem Ordner in das Framework jeder Plattform, für iOS in Kopien unter `vendor/build/` (`docs/release.md`, Abschnitt „Store-Formalien“), und
5. erzeugt `vendor/pdfium.xcframework` mit den Slices `macos-arm64_x86_64`, `ios-arm64` und `ios-arm64-simulator`.

Unter Linux endet das Skript nach Schritt 2 und meldet den Pfad von `lib/libpdfium.so`.

Am Ende steht ein Fingerprint über das XCFramework. Zwei Läufe mit demselben Lock liefern denselben Wert. `vendor/` bleibt aus Git, nur `vendor/pdfium.lock` ist eingecheckt.

## Bauen

`scripts/build-pdfium.sh` (nur macOS mit Xcode, ohne Argumente) baut die drei Pakete für Mac und iPad. Nötig ist das nur beim Wechsel der PDFium-Version, sonst laden alle Rechner die fertigen Pakete.

1. Quellen außerhalb des Repos in `${AMISCARA_PDFIUM_SRC:-~/Library/Caches/amiscara-pdfium}` (rund 30 GB, der erste Lauf braucht 1 bis 2 Stunden; ein nicht leerer Ordner ohne die Markierung `.amiscara-pdfium-build` wird nicht angefasst): `depot_tools`, dann `gclient sync` direkt auf `commit` aus dem Lock (nur dessen DEPS und Hooks laufen) mit `checkout_configuration = minimal` und `target_os = ["mac", "ios"]`. Vorher setzt es `pdfium/` und `pdfium/build/` zurück. Danach prüft es, dass der Checkout auf `commit` steht, und meldet, wenn der Commit nicht als Teil des Branches aus `tag` bestätigt ist.
2. Patches aus `patches/pdfium/` auf `pdfium/` und aus `patches/build/` auf `pdfium/build/` mit `git apply`. Passt einer nicht, bricht es mit seinem Namen ab.
3. Vier Bauten in `pdfium/out/`: `mac-arm64`, `mac-x64` (je `mac_deployment_target = "15.0"`), `ios-device`, `ios-sim` (je `ios_deployment_target = "18.0"`), iOS zusätzlich mit `target_environment` (`device` bzw. `simulator`), `ios_enable_code_signing = false` und `use_blink = true`, alle mit `is_debug = false`, `is_component_build = false`, `pdf_enable_v8 = false`, `pdf_enable_xfa = false`, `pdf_is_standalone = true`, `pdf_use_partition_alloc = false`, `symbol_level = 0`, `treat_warnings_as_errors = false` und `clang_use_chrome_plugins = false`. Maßgeblich ist `gen` im Skript, jedes Paket enthält seine `args.gn`. Danach prüft es, dass `FPDF_InitLibrary`, `FPDF_SaveAsCopy` und `FPDFText_LoadPage` exportiert sind und die Bibliothek nur an Systembibliotheken hängt.
4. Drittlizenzen: jede Bibliothek unter `third_party/`, aus der ninja für `libpdfium.dylib` Quellen übersetzt oder Header liest, mit der Datei aus `License File:` ihrer `README.chromium` bzw. `README.pdfium`. Ausnahmen: libc++ und libc++abi (Lizenz in `src/LICENSE.TXT`) die Compiler-Laufzeit aus `llvm-build` (LLVM-Ausnahme, kein Hinweis nötig) und `nasm`, der Assembler für libjpeg_turbo im x86_64-Bau, der nur beim Bauen läuft. Alle vier Bauten müssen dieselbe Liste ergeben.
5. Pakete in `target/pdfium-build/`: `VERSION`, `args.gn`, `include/`, `LICENSE`, `licenses/`, für den Mac `lib/libpdfium.dylib` (arm64 und x86_64 per `lipo`), für iOS `lib/pdfium.framework` mit `Info.plist` (`net.staude.amiscara.annotate.pdfium`, `MinimumOSVersion` 18.0). Die `.tgz` entstehen mit fester Reihenfolge, festen Rechten, Besitzer 0 und fester Zeit in UTC, zwei Läufe ergeben dieselben Prüfsummen. Am Ende stehen der PDFium-Commit und je Paket die fertige `asset`-Zeile.

### Patches

PDFium lässt sich ohne kleine Änderungen nicht so bauen, wie die App es braucht. Jeder Versionswechsel muss sie mitprüfen:

- `patches/pdfium/0001-shared-library.patch`: `pdfium` als ladbare Bibliothek (`shared_library` statt `component`) und `FPDF_EXPORT` immer als `visibility("default")`, damit die Funktionen exportiert sind.
- `patches/pdfium/0002-ios.patch`: die Apple-Schriftanbindung (`core/fxge/apple/`) auch für iOS, ohne sie fehlt dort die Plattform; dazu eine Zeile in `testing/test.gni`, die unter iOS sonst `gn gen` abbricht.
- `patches/build/0001-headerpad.patch`: Platz im Kopf der Dylib, damit sich der Install-Name beim Verpacken auf `@rpath/...` setzen lässt.

## Update von Hand

1. In `vendor/pdfium.lock` `tag`, `version` und `commit` auf den neuen PDFium-Branch setzen (die Versionsnummer steht im Chromium-Release desselben Branches, `BUILD` ist die Branch-Nummer; den Commit nennt `git ls-remote https://pdfium.googlesource.com/pdfium.git refs/heads/<tag>`).
2. `scripts/build-pdfium.sh` starten. Passt ein Patch nicht mehr, ihn an der neuen Version nachziehen.
3. Release anlegen: `gh release create pdfium-<tag mit - statt /> -R toolwerk/amiscara-annotate --latest=false target/pdfium-build/pdfium-*.tgz`, in den Notizen Branch und Commit von PDFium. `--latest=false`, weil „Latest“ der App gehört (`docs/release.md`). Wird dieselbe Version neu gebaut (andere Patches oder Argumente), zählt die Endung hoch (`-2`).
4. In `vendor/pdfium.lock` die `release`-Zeile des eigenen Repos und die ausgegebenen `asset`-Zeilen eintragen. Die Linux-Pakete (Tag und Summen aus dem Feld `digest` der Release-Dateien der Linux-Quelle) auf denselben Branch nachziehen.
5. `scripts/fetch-pdfium.sh` starten. Weichen die Lizenztexte ab, bricht es ab: `LICENSE` und `licenses/` aus `vendor/pdfium-mac-univ/` hierher kopieren, Änderungen im Review ansehen, dann `scripts/licenses.sh` starten (Lizenzanzeige der App, enthält auch die Versionsnummer). Mit einer neuen FreeType-Fassung das Jahr im Hinweis in `AboutSettings.swift` nachziehen.
6. `PDFIUM_VERSION` in `crates/annotate-engine/src/lib.rs` auf den neuen Tag setzen (ein Test vergleicht sie mit dem Lock), dann `scripts/check.sh`. Wird „Anker-Korpus“ rot, berechnet die neue Version andere Anker: `tests/corpus/anchors.json` mit `AMISCARA_CORPUS_BLESS=1 cargo test -p annotate-anchor --test corpus -- --ignored` neu schreiben und den Unterschied im PR nennen (`docs/anker.md`, `tests/corpus/README.md`).
7. Lock, `PDFIUM_VERSION`, Patches, Lizenztexte, `licenses.json`, gegebenenfalls `anchors.json` und `CHANGELOG.md` gemeinsam committen.
