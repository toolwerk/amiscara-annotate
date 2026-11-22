# Changelog

Alle nennenswerten Änderungen an Amiscara Annotate stehen hier.

Das Format folgt [Keep a Changelog](https://keepachangelog.com/de/1.1.0/), die Versionierung [Semantic Versioning](https://semver.org/lang/de/).

## [Unreleased]

### Added

- Cargo-Workspace (Edition 2024) mit den Crates `annotate-model`, `annotate-engine`, `annotate-core` und `annotate-ffi`, Workspace-Lints, Lizenzprüfung mit `cargo deny` sowie `scripts/check.sh`, `scripts/test-linux.sh` und `setup.sh` (#1)
- PDFium-Binärdateien aus `bblanchon/pdfium-binaries` mit festgehaltener Version und Prüfsummen (`vendor/pdfium.lock`), `scripts/fetch-pdfium.sh` für Laden, Prüfen und ein XCFramework mit Slices für macOS (arm64 und x86_64), iOS-Gerät und iOS-Simulator, Lizenztexte in `third_party/pdfium/` (#2)
- Trait `PdfEngine` in `annotate-engine` (öffnen, Seitengröße, Kachel als RGBA-Bytes, Text mit Zeichenboxen, Suche) und die Umsetzung `PdfiumEngine` mit `pdfium-render`, getestet mit echtem PDFium auf dem Mac und unter Linux (#3)
- `RenderWorker` in `annotate-engine`: ein Thread führt alle Engine-Aufrufe aus, mit Vorrang (sichtbare Kacheln, Miniaturen, Hintergrund), Abbruch veralteter Anfragen, Kacheln von 512 Pixeln und einem Kachel-Cache im Arbeitsspeicher (Standard 256 MiB), beschrieben in `docs/engine.md` (#4)
- Testkorpus: `scripts/fetch-corpus.sh` lädt die öffentlichen Test-PDFs des Engine-Spikes mit Prüfsummen (`tests/corpus/corpus.lock`), Referenzbilder und Text-Erwartungen in `tests/corpus/`, Korpustests in `annotate-engine` (Bildvergleich mit Toleranz, Seitenzahl, Text, Suche) als Schritt von `scripts/check.sh` (#5)
- Sitzung in `annotate-core` (Dokument öffnen, Seitenzahl, Seitengröße, Kachel), `annotate-ffi` als UniFFI-Hülle ohne eigene Logik, `scripts/build-ffi.sh` für Swift-Bindings und `AnnotateFFI.xcframework` (macOS arm64 und x86_64, iOS-Gerät, iOS-Simulator) und `scripts/ffi-smoke.sh` als Swift-Probelauf, der eine Kachel als `CGImage` prüft; `scripts/check.sh` und `setup.sh` bauen das XCFramework auf dem Mac mit, `cargo deny` übergeht RUSTSEC-2026-0374 (basic-toml unmaintained, nur über `uniffi`) (#6)
- SwiftUI-App für Mac (macOS 15) und iPad (iPadOS 18) in `apps/AmiscaraAnnotate`, Projekt über `project.yml` und xcodegen, PDFium eingebettet und mit der App signiert: öffnet ein PDF über den Dateidialog und zeigt die Seiten fortlaufend als Kacheln aus dem Kern auf Basis von `CALayer`, mit „Seite x von N“; `scripts/check.sh` erzeugt das Projekt, testet die App auf dem Mac und baut sie für den iPad-Simulator, beschrieben in `docs/app.md` (#7)
- Dateizugriff einer Bibliothek: Trait `LibraryFiles` und `Library` in `annotate-core` (auflisten, ab Position lesen, Zeile anhängen, Laden anstoßen; Leseposition je Logdatei im Begleitordner `Amiscara Annotate/log/`, letzte 20 Zeilen, ausgelagerte Logdateien genau einmal anfordern; Zeilen nur dorthin), in `annotate-ffi` als UniFFI Foreign Trait mit `AnnotateLibrary`, dazu der Spike zur Bibliothek in iCloud Drive mit der Versuchs-App `spikes/icloud/` für Mac und iPad (`NSFileCoordinator`, `NSFilePresenter`, `startDownloadingUbiquitousItem`) und dem Bericht `docs/spikes/icloud.md` samt Empfehlung für M2-08 und M4-03 (#8)
- Stift-Spike: Versuchs-App für das iPad in `spikes/stift` mit PencilKit je Seite über der Kachelansicht (Zoom 1 bis 4, Stift zeichnet, Finger scrollt), Rückbau gespeicherter Punktfolgen über `PKStroke` in drei Stufen samt Pixelvergleich, Zähler für verpasste Bilder, Tests des Hin- und Rückwegs und `tools/latency.py` für die Zeitlupenmessung; Bericht in `docs/spikes/stift.md` (#9)
- Ansichten fortlaufend, Einzelseite und Doppelseite (mit „Deckblatt einzeln“) und freier Zoom von 10 % bis 800 % per Geste, Menü „Darstellung“ und Tastatur (⌘1 bis ⌘3, ⌘+, ⌘−, ⌘0, Seitenbreite, ganze Seite); Einzel- und Doppelseite blättern per Pfeil-, Bild- und Leertaste, Scrollgeste am Rand und Wischen auf dem iPad; je Seite zuerst eine unscharfe Vorschau (die letzten 40 im Speicher), beim Zoomen bleiben die alten Kacheln bis zur scharfen Abdeckung, Nachbarseiten werden beim Blättern vorab gerendert; Anzeige „Seite x von N · Zoom“; der Stift-Spike behält die Kachelansicht in seinem Stand als Kopie, beschrieben in `docs/app.md` (#10)

### Changed

- `docs/datenkonzept.md`, Abschnitt 6.4: Beobachten ist keine Methode des Dateizugriff-Traits, die Hülle lässt den Kern neu einlesen (#8)
- `docs/datenkonzept.md` 5.3: Freihand speichert zu den Punkten mit Druck und Zeit eine Breite je Strich (für den Stift geprüft im Stift-Spike, Marker und Füller folgen mit #29) (#9)
- `scripts/fetch-pdfium.sh` lädt zusätzlich die Linux-Pakete von PDFium und läuft auch unter Linux; `scripts/check.sh`, `setup.sh` und `scripts/test-linux.sh` laden PDFium vor den Tests, `cargo deny` erlaubt die Lizenz ISC und übergeht RUSTSEC-2026-0543 (chrono unmaintained, nur über `pdfium-render`), `annotate-engine` hängt nicht mehr von `annotate-core` ab (#3)
