# Amiscara Annotate - Projektregeln

## Plattform

@../../_shared/platform-ios.md
@../../_shared/platform-android.md

Die beiden Importe gibt es nur in der Ordnerstruktur des Maintainers. Kurz gefasst: Apple mit Swift und SwiftUI (UIKit nur wo nötig), Abhängigkeiten über den Swift Package Manager, App-Texte lokalisierbar in String Catalogs, Human Interface Guidelines, async/await statt Callbacks. Android mit Kotlin und Jetpack Compose, Gradle mit Kotlin DSL und Versionskatalog (`libs.versions.toml`), Material 3 unter der eigenen Designsprache, Texte in `strings.xml`, Coroutines und Flow, der Keystore liegt nie im Repo.

## Zweck

Kostenloser PDF-Leser zum Annotieren und Lernen für Mac, iPad, iPhone, Windows, Linux und Android. Annotationen liegen in einem offenen Format neben den PDFs und synchronisieren über den Bibliotheksordner, ohne Server. Rust-Kern, SwiftUI auf Apple über UniFFI, Tauri 2 mit Svelte 5 auf Windows und Linux, Kotlin mit Compose über UniFFI auf Android. Aufbau, Werkzeuge und Regeln wie bei Amiscara Edit und Amiscara Connect.

Reihenfolge: Mac und iPad zuerst (MVP und V1), dann Windows und Linux (V2), zuletzt Android (V3). Kein Schritt vor V2 darf von der Desktop-Hülle abhängen, Kern, Datenformat und Sync bleiben trotzdem plattformneutral.

Persönliche, nicht eingecheckte Ergänzungen gehören in `CLAUDE.local.md` (steht in `.gitignore`). `AGENTS.md` ist ein Symlink auf diese Datei, bearbeitet wird nur `CLAUDE.md`.

## Stand

Konzeptphase. Maßgeblich sind `docs/konzept.md`, `docs/features.md`, `docs/datenkonzept.md` und `docs/umsetzungsplan.md`, die Arbeitspakete stehen in `docs/implementierungsplan.md` und als Issues in den GitHub-Meilensteinen (Projekt `toolwerk/projects/4`, Issue-Workflow mit flowcus), die Oberfläche in `docs/mockups/index.html`. Die Engine-Wahl stützt sich auf `spikes/engines/README.md`, der Dateizugriff auf Apple-Geräten auf `docs/spikes/icloud.md` (Versuchs-App in `spikes/icloud/`), die Freihand mit PencilKit auf `docs/spikes/stift.md`. Die Vault-Notiz `02 Projekte/Amiscara Annotate.md` ist Ursprung und Logbuch, inhaltlich wird im Repo weitergepflegt.

## Öffentlichkeit

Das Repo `toolwerk/amiscara-annotate` steht unter MIT und ist öffentlich: Commits, Issues, Kommentare und PRs sind für alle lesbar.

Fremde Produkte werden nirgends als Vorbild oder Quelle genannt: nicht in Dateien, Issues, Kommentaren, PRs oder Commit-Messages. Bibliotheken, Engines und angebundene Dienste (PDFium, MuPDF, iCloud, Nextcloud, Anthropic, OpenAI, Ollama) dürfen als solche genannt werden.

## Arbeitsweise im Code

- Rust-Workspace, Edition 2024, Workspace-Lints (`unsafe_code = "forbid"`, `unwrap_used`, `dbg_macro`, `todo` verboten). Ausnahme nur in der Engine-Anbindung, begründet im Crate.
- Logik im Kern und in den Fach-Crates, `annotate-ffi` ist nur die UniFFI-Hülle.
- PDFs werden nur beim Einbetten, Ausfüllen und Seitenändern geschrieben, und dann inkrementell oder als neue Datei. Begleitdaten nur nach `docs/datenkonzept.md`: jedes Gerät hängt nur an seine eigenen Logdateien an.
- Was KI oder Agenten anlegen, ist immer ein Vorschlag.
- Xcode-Projekt nur über xcodegen (`project.yml`), `.xcodeproj` nicht einchecken.
- Branch `feature/<n>-slug` oder `fix/<n>-slug`, PR mit `Closes #<n>`, Squash-Merge.
- Commit-Messages auf Englisch. `CHANGELOG.md` nach Keep a Changelog, sobald Code entsteht.
- Name und Kennungen: App „Amiscara Annotate“, Bundle-ID `net.staude.amiscara.annotate`, URL-Schema `amiscara-annotate://`, Befehl `amiscara-annotate`.
- Texte ohne Gedankenstriche (—), stattdessen Bindestrich.

## Setup & Start

- App: `apps/AmiscaraAnnotate/project.yml`, Projekt mit `xcodegen generate` im App-Ordner (braucht `brew install xcodegen`), Aufbau und Kachelansicht in `docs/app.md`. Nur `Document/CoreBridge.swift` sieht die erzeugten Typen aus `annotate_ffi.swift`.
- `./setup.sh` richtet ein und baut (mit `scripts/fetch-pdfium.sh`: PDFium aus `vendor/pdfium.lock`, auf dem Mac XCFramework und Linux-Pakete in `vendor/`, unter Linux nur das eigene Paket, Mac- und iPad-Pakete als Release im eigenen Repo, geladen mit `curl` ohne Anmeldung, Update-Anleitung in `third_party/pdfium/README.md`), `scripts/check.sh` prüft vor jedem PR (fmt, clippy, PDFium laden samt Test mit Attrappe, auf dem Mac XCFramework mit `scripts/build-ffi.sh debug`, Swift-Probelauf mit `scripts/ffi-smoke.sh`, Xcode-Projekt erzeugen, App-Tests auf dem Mac und App-Build für den iPad-Simulator, Privacy Manifest beider Apps mit `tools/privacy/check.py`, test, Testkorpus, Einlesen der Korpus-Annotationen, Einbetten in Kopien und zweimal ins Original mit `qpdf --check`, Anker-Korpus, Index-Messtest, Lizenzliste, Release-Skripte mit Attrappen, `cargo deny`; braucht `brew install qpdf`), `scripts/test-linux.sh` testet den Workspace samt Engine-Tests unter Linux per Docker. Die Engine-Tests und die Sitzungstests in `annotate-core` laufen mit echtem PDFium (`AMISCARA_PDFIUM_DIR`, sonst `vendor/pdfium-<paket>/lib`). Der Testkorpus (`scripts/fetch-corpus.sh`, Referenzbilder und Erwartungen in `tests/corpus/`, siehe dortige README), das Einlesen der Korpus-Annotationen (`corpus_annotations_are_taken_over` in `crates/annotate-core/src/markups/tests.rs`), der Anker-Korpus (`crates/annotate-anchor/tests/corpus.rs`, feste Werte in `tests/corpus/anchors.json`, siehe `docs/anker.md`), der Index-Messtest (`crates/annotate-index/tests/bench.rs`, Release-Build, siehe `docs/index.md`) und das Einbetten in jede Korpus-Datei (`crates/annotate-pdfwrite/tests/corpus.rs`, Kopien in `target/einbetten/`, siehe `docs/einbetten.md`) laufen nur über `scripts/check.sh`.
- `scripts/build-pdfium.sh` baut PDFium für Mac und iPad selbst (nur macOS, nur beim Versionswechsel, Quellen in `~/Library/Caches/amiscara-pdfium`, Patches in `third_party/pdfium/patches/`), die Pakete gehen als Release ins eigene Repo, Ablauf in `third_party/pdfium/README.md`.
- `scripts/licenses.sh` schreibt die Lizenzliste der App (`Resources/licenses.json`, eingecheckt) aus `cargo about`, `third_party/pdfium`, `third_party/rust` und `third_party/swift`; nach jeder Änderung an Bibliotheken neu starten, `scripts/check.sh` prüft sie (`docs/app.md`, Abschnitt „Lizenzen“).
- `scripts/sync-sim.sh` lässt die Sync-Simulation des Stores (#34) mit 10.000 Abläufen im Release-Build laufen, nicht in `scripts/check.sh` (dort 256 Abläufe im normalen Testlauf), sondern einmal je PR, der den Store ändert, und vor Releases; beschrieben in `docs/store.md`, Abschnitt „Tests“.
- `scripts/bench.sh [--bericht]` misst auf dem Mac die Zielwerte (Umsetzungsplan 7, #52) mit der Messfassung „Amiscara Annotate Bench“ (Konfiguration und Schema `Bench`/`AmiscaraAnnotateBench`, Kennung `net.staude.amiscara.annotate.bench`, eigener Datenordner), nicht in `scripts/check.sh`, sondern vor jedem Release; `--bericht` schreibt den Abschnitt oben in `docs/messwerte.md`, dort auch die Anleitung für das iPad. Ein Wert über Ziel lässt Exit 0, eine Messung ohne Wert Exit 1. Der erste Lauf braucht die Freigabe, die App zu steuern, und einen ruhigen Mac.
- Der Praxistest des Abgleichs über Nextcloud zwischen zwei Macs (#41) ist Handarbeit nach `docs/praxistest-nextcloud.md`; `tools/sync/praxistest.py` legt die Testbibliothek an und prüft den Begleitordner (nur Python-Standardbibliothek, Selbsttest in `scripts/check.sh`).
- `scripts/build-ffi.sh [debug|release]` baut auf dem Mac `apps/AmiscaraAnnotate/Generated/AnnotateFFI.xcframework` (macOS arm64 und x86_64, iOS-Gerät, iOS-Simulator) und `annotate_ffi.swift`; `Generated/` bleibt aus Git. PDFium bettet die App selbst ein und gibt den Pfad an `AnnotateSession`.
- Der Engine-Spike läuft mit `spikes/engines/run.sh` (siehe README dort).
- Der iCloud-Spike ist ein eigenes xcodegen-Projekt in `spikes/icloud/` (braucht `scripts/build-ffi.sh debug`, dann `xcodegen generate` dort); er läuft nicht in `scripts/check.sh`, weil die Versuche Signierung und ein echtes iPad brauchen. Bericht in `docs/spikes/icloud.md`.
- Der Stift-Spike ist eine eigene Versuchs-App für das iPad: `spikes/stift/project.yml` (xcodegen, eine reine PencilKit-Fläche als Vergleich für die Freihand der App, ohne Kern, nicht in `scripts/check.sh`), Tests in `spikes/stift` nach `xcodegen generate` mit `xcodebuild test -scheme StrokeCodecTests -destination platform=macOS`, Latenz der App mit `spikes/stift/tools/raster.py` und `latency.py` (siehe README dort).
- Konzept-PDF: `python3 tools/pdf/build.py` (braucht pandoc, xelatex, Google Chrome, Pillow und die Schrift Roboto in `~/Library/Fonts`).

## Deploy

- Mac: Developer ID, Notarisierung, Sparkle; ab V1.6 zusätzlich Mac App Store (Sandbox, ohne MCP-Server, Befehl und Claude Code). iPad und iPhone: App Store. Mindestversionen macOS 15 und iPadOS 18. Mac: `scripts/bump-build.sh` und `scripts/release.sh` (bauen, notarisieren), dann `scripts/publish.sh` (Release und Update-Feed im eigenen Repo), Ablauf in `docs/release.md`. iPad: `scripts/testflight.sh` (Archiv, Prüfung, Hochladen zu TestFlight nur für interne Tester, gemeinsame Build-Nummer mit dem Mac). Agenten starten höchstens `scripts/release.sh --skip-notarize` und `scripts/testflight.sh --nur-archiv`; Schlüssel, Notarisierung, Hochladen und Veröffentlichung macht der Nutzer.
- Webseiten (Datenschutz, Support): `site/`, Entwürfe bis zur Freigabe durch den Herausgeber, `scripts/publish-site.sh` startet nur er (`docs/release.md`, Abschnitt „Webseiten“). Jede Änderung an Datenflüssen zieht `site/datenschutz.html` nach.
