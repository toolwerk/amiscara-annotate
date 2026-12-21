# Amiscara Annotate

**PDFs lesen, markieren und daraus lernen, auf Mac, iPad, iPhone, Windows, Linux und Android.** Annotationen liegen in einem offenen Format neben den PDFs und gleichen sich über den Ordner ab, in dem die PDFs ohnehin liegen: iCloud Drive, Nextcloud oder Syncthing. Kein Konto, kein Abo, kein Server. Markierungen gehen als Markdown mit Link zurück zur Stelle in die eigenen Notizen, Auszüge landen auf einer Leinwand und als Karteikarten in der Wiederholung.

> Amiscara Annotate ist in der Konzeptphase. Es gibt noch keine lauffähige Version. Zuerst entstehen die Apps für Mac und iPad.

## Inhalt

- [`docs/konzept.md`](docs/konzept.md): Ziel, Begriffe, Abläufe, Stufen, Risiken
- [`docs/features.md`](docs/features.md): Funktionsliste mit Stufen
- [`docs/datenkonzept.md`](docs/datenkonzept.md): Dateiformat, Sync, Speicherorte, Sicherheit
- [`docs/umsetzungsplan.md`](docs/umsetzungsplan.md): Meilensteine und Technik
- [`docs/implementierungsplan.md`](docs/implementierungsplan.md): Arbeitspakete je Meilenstein, verknüpft mit den GitHub-Issues
- [`docs/mockups/index.html`](docs/mockups/index.html): klickbare Mockups
- [`docs/app.md`](docs/app.md): App für Mac und iPad, Kachelansicht und Warteschlange
- [`docs/engine.md`](docs/engine.md): PDF-Engine und Render-Worker
- [`docs/index.md`](docs/index.md): Volltextindex der Bibliothek, Suchregeln und Messtest
- [`docs/pruefbericht.md`](docs/pruefbericht.md): Prüfung von Version 0.1 zu Technik, Recht und Lektorat
- [`docs/Amiscara-Annotate-Konzept.pdf`](docs/Amiscara-Annotate-Konzept.pdf): alles als ein PDF, gebaut mit `python3 tools/pdf/build.py`
- [`docs/spikes/icloud.md`](docs/spikes/icloud.md): Spike zur Bibliothek in iCloud Drive, Ergebnis und Empfehlung für M4
- [`spikes/engines/`](spikes/engines/README.md): Vergleich der PDF-Engines mit Messungen
- [`spikes/icloud/`](spikes/icloud/README.md): Versuchs-App zum iCloud-Spike für Mac und iPad
- [`docs/spikes/stift.md`](docs/spikes/stift.md): PencilKit über der Kachelansicht, Rückbau der Striche und Latenz; Versuchs-App in [`spikes/stift/`](spikes/stift/README.md)
- `design/icon/`: App-Icon

## Aufbau

- Rust-Kern für Dokumente, Annotationen, Sync, Suche, Export, Lernen, KI und MCP-Server
- Mac, iPad, iPhone: SwiftUI, Kern über UniFFI
- Windows und Linux: Tauri 2 mit Svelte 5
- Android: Kotlin mit Compose, Kern über UniFFI
- `crates/`: Rust-Workspace mit `annotate-model` (Datenmodell), `annotate-engine` (PDF-Engine), `annotate-index` (Volltextindex mit Tantivy), `annotate-anchor` (Anker einer Textmarkierung aus Position, Zitat und Kontext, siehe [`docs/anker.md`](docs/anker.md)), `annotate-store` (Gerätekennung, Dateizugriff der Bibliothek über das Trait `LibraryFiles`, die eigenen Logs mit `fsync` und der lokale Stand aller Geräte als SQLite-Cache mit Papierkorb, siehe [`docs/store.md`](docs/store.md)), `annotate-core` (Kernlogik mit der Sitzung, die Dokumente öffnet und Kacheln liefert, der Bibliothek, die über das Trait aus `annotate-store` auf Dateien zugreift, und dem Index, der sie im Hintergrund durchsuchbar hält), `annotate-ffi` (UniFFI-Hülle ohne eigene Logik, darin auch das Foreign Trait `LibraryFiles` für den Dateizugriff der Hülle) und `uniffi-bindgen` (Generator der Swift-Bindings)
- `apps/AmiscaraAnnotate/`: Mac- und iPad-App in SwiftUI, Projekt über `project.yml` und xcodegen (siehe [`docs/app.md`](docs/app.md)); `Generated/` (nicht eingecheckt) enthält `AnnotateFFI.xcframework` und `annotate_ffi.swift` aus `scripts/build-ffi.sh`, `Tests/AmiscaraAnnotateTests/` die Tests der App, `Tests/FFISmoke/` den Swift-Probelauf

## Setup

- Rust über [rustup](https://rustup.rs), dazu `cargo-deny` und `cargo-about` (installiert `./setup.sh`).
- `./setup.sh` prüft die Werkzeuge, lädt PDFium, baut den Workspace und startet die Tests. Auf dem Mac installiert es die Rust-Ziele `aarch64-apple-darwin`, `x86_64-apple-darwin`, `aarch64-apple-ios` und `aarch64-apple-ios-sim` und baut den Kern als XCFramework.
- `scripts/fetch-pdfium.sh` lädt PDFium in der Version aus `vendor/pdfium.lock` und prüft die Prüfsummen. Auf dem Mac baut es `vendor/pdfium.xcframework` (macOS, iOS-Gerät, iOS-Simulator) und entpackt zusätzlich die Linux-Pakete, unter Linux lädt es nur das Paket der eigenen Architektur. `vendor/` bleibt aus Git, siehe `third_party/pdfium/README.md`. Die Pakete für Mac und iPad liegen als Release in diesem Repo, eine Anmeldung bei GitHub ist nicht nötig.
- `scripts/build-pdfium.sh` (nur macOS) baut PDFium für Mac und iPad selbst aus den Quellen, nur beim Wechsel der PDFium-Version nötig (rund 30 GB außerhalb des Repos, beim ersten Mal 1 bis 2 Stunden). Ablauf in `third_party/pdfium/README.md`.
- Die Tests von `annotate-engine` laufen mit echtem PDFium: Sie nehmen den Ordner aus `AMISCARA_PDFIUM_DIR`, sonst `vendor/pdfium-<mac-univ|linux-arm64|linux-x64>/lib`. Fehlt die Bibliothek, schlagen sie mit einem Hinweis fehl.
- `scripts/fetch-corpus.sh` lädt die öffentlichen Test-PDFs aus `tests/corpus/corpus.lock` mit Prüfsummen nach `tests/corpus/pdf/` (nicht in Git). Die Engine wird damit gegen Referenzbilder und Text-Erwartungen geprüft, siehe `tests/corpus/README.md`.
- `scripts/build-ffi.sh [debug|release]` (nur macOS, Standard `release`) baut `annotate-ffi` für macOS (arm64 und x86_64), iOS-Gerät und iOS-Simulator, erzeugt die Swift-Bindings und schreibt `apps/AmiscaraAnnotate/Generated/AnnotateFFI.xcframework` samt `annotate_ffi.swift`. Ist nichts geändert, meldet es `unchanged`. PDFium steckt nicht darin: Die App bettet `vendor/pdfium.xcframework` selbst ein und übergibt der Sitzung (`AnnotateSession(pdfiumLibrary:)`) den Pfad der Bibliothek.
- `scripts/ffi-smoke.sh` (nur macOS) baut den Swift-Probelauf gegen das XCFramework, öffnet ein PDF, holt eine Kachel als `CGImage`, indiziert ein Text-PDF und findet ein Wort darin und erwartet die Ausgabe `annotate-ffi ok: <Version>`. PDFium kommt aus `AMISCARA_PDFIUM_DIR`, sonst `vendor/pdfium-mac-univ/lib`.
- App: [xcodegen](https://github.com/yonaskolb/XcodeGen) installieren (`brew install xcodegen`), dann `cd apps/AmiscaraAnnotate && xcodegen generate` und `AmiscaraAnnotate.xcodeproj` in Xcode öffnen; das Schema `AmiscaraAnnotate` läuft auf „My Mac“ und im iPad-Simulator. Das `.xcodeproj` ist nicht eingecheckt, nach Änderungen an `project.yml` oder neuen Dateien neu erzeugen. Details in [`docs/app.md`](docs/app.md).
- `scripts/check.sh` vor jedem PR: fmt, clippy mit `-D warnings`, PDFium laden samt Test mit Attrappe (`scripts/fetch-pdfium.sh`, `tools/pdfium/test_fetch.py`, der erste Lauf braucht Netz), auf dem Mac `scripts/build-ffi.sh debug` und `scripts/ffi-smoke.sh` (braucht Xcode), dazu das Xcode-Projekt erzeugen, die Tests der App auf dem Mac und den Build für den iPad-Simulator (braucht xcodegen), test, Testkorpus laden und prüfen (`scripts/fetch-corpus.sh`, der erste Lauf lädt rund 80 MB), Anker auf Korpusseiten gegen feste Werte, Index-Messtest (500 erzeugte Dokumente, jede Suche unter 200 ms, rund eine Minute, siehe [`docs/index.md`](docs/index.md)), Privacy Manifest der gebauten App (`tools/privacy/check.py`), Release-Skripte und Webseiten mit Attrappen (`tools/release/test_release.py`), Lizenzliste der App (`scripts/licenses.sh --check`), `cargo deny check`. Es prüft auch, dass kein Workflow bei Push oder PR startet.
- `scripts/licenses.sh` schreibt die Lizenzliste der App (`licenses.json`) neu, nötig nach jeder Änderung an Bibliotheken; Quellen und Regeln in [`docs/app.md`](docs/app.md), Abschnitt „Lizenzen“.
- `scripts/bench.sh [--bericht]` (nur macOS) misst die Zielwerte aus dem Umsetzungsplan, Abschnitt 7, mit der Messfassung „Amiscara Annotate Bench“ (eigene Kennung und eigener Datenordner, die installierte App bleibt unberührt); mit `--bericht` schreibt es einen Abschnitt oben in [`docs/messwerte.md`](docs/messwerte.md). Nicht in `scripts/check.sh`, sondern vor jedem Release; der erste Lauf fragt nach dem Recht, die App zu steuern, und braucht rund 10 Minuten ohne Maus und Tastatur. iPad und Stiftlatenz von Hand nach derselben Datei.
- `scripts/release.sh` baut, signiert und notarisiert die Mac-App, `scripts/publish.sh` veröffentlicht sie samt Update-Feed; `scripts/release.sh --skip-notarize` ist der Probelauf ohne Apple. Einrichtung und Ablauf in [`docs/release.md`](docs/release.md).
- `scripts/testflight.sh` baut und prüft die iPad-App und lädt sie nach Rückfrage zu TestFlight hoch, `scripts/testflight.sh --nur-archiv` ist der Probelauf ohne Signatur und ohne Apple ([`docs/release.md`](docs/release.md), Abschnitt „iPad über TestFlight“).
- `scripts/publish-site.sh` veröffentlicht Datenschutzerklärung und Support-Seite aus `site/` über GitHub Pages, erst nach der Freigabe der Texte (siehe [`docs/release.md`](docs/release.md), Abschnitt „Webseiten“).
- Spike zur iCloud-Bibliothek: `cd spikes/icloud && xcodegen generate`, dann `SpikeICloud.xcodeproj` in Xcode öffnen. Braucht `scripts/build-ffi.sh debug` vorher und läuft nicht in `scripts/check.sh`, weil die Versuche Signierung und ein echtes iPad brauchen. Ablauf in [`spikes/icloud/README.md`](spikes/icloud/README.md).
- `scripts/test-linux.sh` testet den Workspace unter Linux in Docker, die Engine-Tests mit dem Linux-PDFium aus `vendor/` (Übergang bis zu eigenen Runnern, auf Apple Silicon als aarch64). Auf dem Mac lädt es PDFium vorher selbst.
- Windows folgt mit V2 als eigenes Arbeitspaket (V2.1-00).

## Lizenz

[MIT](LICENSE). Die PDF-Engine PDFium steht unter BSD-3, ihre Lizenztexte und die aller übrigen Bibliotheken zeigt die App unter „Einstellungen“ › „Über“. Siehe [`docs/umsetzungsplan.md`](docs/umsetzungsplan.md), Abschnitt 2.2.
