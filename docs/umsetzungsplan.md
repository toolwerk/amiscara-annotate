# Amiscara Annotate: Umsetzungsplan

Version 0.2, Stand 2026-11-21.

Dieser Plan zerlegt die Stufen aus dem [fachlichen Konzept](konzept.md)
(Abschnitt 8) in Meilensteine. Welche Funktion zu welcher Stufe gehört, steht in
der [Funktionsliste](features.md), Formate und Sync im
[Datenkonzept](datenkonzept.md). Die Engine-Wahl stützt sich auf den
[Engine-Spike](../spikes/engines/README.md). Die Kürzel hinter „Mockups“ sind
die Ansichten in `docs/mockups/index.html`. Was die Prüfung von Version 0.1
geändert hat, steht im [Prüfbericht](pruefbericht.md). Die Arbeitspakete je
Meilenstein stehen im [Implementierungsplan](implementierungsplan.md) und als
Issues in den gleichnamigen GitHub-Meilensteinen.

## 1. Grundsätze

- **Jeder Meilenstein endet lauffähig.** Nach jedem Meilenstein lässt sich die App auf Mac und iPad installieren, und das Neue ist benutzbar.
- **Der Kern zuerst und plattformneutral.** Datenformat, Sync, Verankerung, Export und Lernlogik liegen im Rust-Kern und werden auf dem Mac und unter Linux per Docker lokal getestet (Windows und echte Linux-Rechner ab V2 über eigene Runner), lange bevor es dort eine App gibt. So gibt es in V2 keine Überraschungen.
- **Daten vor Oberfläche.** Das Log-Format und das Zusammenführen sind der Teil, der nie kaputtgehen darf. Sie bekommen Eigenschaftstests (zufällige Änderungsfolgen auf simulierten Geräten müssen überall denselben Stand ergeben) und einen Fuzzer für das Lesen fremder Logs.
- **Die Engine hinter einem Trait.** Kein Teil außer der Engine-Anbindung kennt PDFium. Ein späterer Wechsel oder ein zweiter Renderer bleibt möglich.
- **Messen statt schätzen.** Zielwerte für Öffnen, Blättern, Stiftlatenz und Start stehen in Abschnitt 7 und werden ab M2 bei jedem Release gemessen.
- **Erst echter Einsatz, dann die nächste Stufe.** Das MVP gilt als fertig, wenn der Maintainer vier Wochen lang alle PDFs damit liest und markiert, auf Mac und iPad mit einer Bibliothek in iCloud Drive.

## 2. Technik

### 2.1 Engine

Ergebnis des Engine-Spikes (gemessen auf einem Mac mit Apple Silicon, Testkorpus mit 37 Seiten aus Spezifikation, Scan, Karte, Formularen, Annotationen und kniffligen Dateien):

| Aufgabe | Wahl | Grund |
|---|---|---|
| Rendern, Text mit Positionen, Suche, Annotationen lesen, Formulare lesen | **PDFium** über `pdfium-render`, auf allen Plattformen, auch auf Apple | Korrekteste und vollständigste Engine im Test (Ebenen, CJK ohne ToUnicode, alle Annotationstypen, Formulare). Gleiche Zeichenindizes und Boxen auf jedem Gerät, das braucht die Verankerung der Annotationen. Pro Seite schnell genug |
| Annotationen einbetten | **lopdf**, inkrementelles Update mit eigenen Appearance-Streams | 2,6 ms, kleine Zuwächse, `qpdf --check` sauber, in allen geprüften Engines gleich dargestellt |
| Formulare ausfüllen | **PDFium** mit `FPDF_INCREMENTAL` | erzeugt das Aussehen der Felder selbst; braucht eine kleine FFI-Funktion, weil `pdfium-render` das Flag nicht durchreicht |
| Zweiter Renderer im Blick | **hayro** | reines Rust, threadsicher, bei großen Plänen fast zehnmal schneller; fehlen noch Textextraktion, CID-Fallbacks, Formulare |

Nicht gewählt: MuPDF (AGPL, zeigt ausgeschaltete Ebenen, Absturz bei einer JPX-Datei, Android-Build nicht gelungen), PDFKit (nur Apple, schreibt PDFs komplett neu und hat dabei ein Formular beschädigt, abweichende Textpositionen), Poppler (GPL, ohne Zeichenpositionen in Rust), pdf_oxide (Darstellungsfehler).

PDFium bauen wir selbst aus den Quellen (`scripts/build-pdfium.sh`, ohne V8 und XFA), die Pakete liegen als Release im eigenen Repo (Version und Prüfsummen in `vendor/pdfium.lock`, Skript `scripts/fetch-pdfium.sh` lädt sie und baut das XCFramework). Slices: macOS universell (Apple Silicon und Intel, damit die Mac-App auch auf Intel-Macs mit macOS 15 läuft), iOS-Gerät und iOS-Simulator je nur arm64. Lizenztexte liegen in `third_party/pdfium/`.

Folgen für den Bau:

- PDFium ist nicht threadsicher. Ein **Render-Worker** im Kern serialisiert alle Aufrufe: eine Warteschlange mit Vorrang (sichtbare Kacheln, dann Miniaturen, dann Text für Index und Neu-Verankerung), Abbruch veralteter Aufträge, Kacheln für große Seiten, Kachel-Cache.
- Das Trait `PdfEngine` ist von Anfang an so geschnitten, dass es über eine Prozessgrenze passt (keine Zeiger, Kacheln als Bytes). So lässt sich das Rendern auf dem Mac später in einen XPC-Dienst verlegen.
- **PDFium-Binärdateien** für Mac und iPad bauen wir selbst (`scripts/build-pdfium.sh`, ohne V8 und XFA, mit festgehaltener Version und Prüfsumme in `vendor/pdfium.lock`). Die Linux-Pakete für die Tests in Docker kommen bis V2 noch aus einem fremden Bau, weil sie nicht ausgeliefert werden; der eigene Linux-Bau kommt mit der Desktop-Hülle.
- `unsafe` gibt es nur in der Crate `annotate-engine` für die Funktion zum inkrementellen Speichern, begründet im Crate. Parallel ein Patch an `pdfium-render` vorschlagen, der das Flag durchreicht.

### 2.2 Lizenz

**MIT**, wie Amiscara Edit, der Markdown-Editor der Familie. PDFium (BSD-3 und freizügige Drittlizenzen), `pdfium-render`, `lopdf`, `hayro`, UniFFI (MPL-2.0, Datei-Copyleft, mit MIT vereinbar), `rmcp`, Tantivy und FSRS passen dazu. MuPDF und Poppler scheiden aus, weil sie die ganze App unter AGPL bzw. GPL stellen und mit den Bedingungen der App Stores kollidieren.

- `cargo deny` erlaubt nur MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, MPL-2.0, Unicode, Zlib, FTL, IJG und ISC (`libloading`, über das `pdfium-render` PDFium lädt).
- Die Lizenzanzeige unter „Über“ erzeugt `scripts/licenses.sh` mit `cargo about`, ergänzt um die Drittlizenzen von PDFium (unter anderem FreeType, libjpeg-turbo, Abseil, ICU) mit ihren Anerkennungspflichten, um die Rust-Standardbibliothek und um die Swift-Pakete. Die Liste ist eingecheckt, `scripts/check.sh` prüft, dass sie zu den Bibliotheken passt (`docs/app.md`, Abschnitt „Lizenzen“).

### 2.3 Aufbau des Codes

Ein Cargo-Workspace (Edition 2024) mit Workspace-Lints wie in Amiscara Edit.

| Crate | Inhalt |
|---|---|
| `annotate-model` | Typen ohne Ein- und Ausgabe: Annotation (W3C mit `aa:`-Feldern), Anker, Lerndaten, Vorschläge, HLC, Zusammenführen pro Feld. Tabellen- und Eigenschaftstests |
| `annotate-engine` | Trait `PdfEngine` (öffnen, Seitengröße, Kachel rendern, Text mit Boxen, Suche, Annotationen und Formulare lesen, Formular ausfüllen) und die PDFium-Anbindung mit Render-Worker. Einzige Stelle mit `unsafe` |
| `annotate-store` | Bibliothek und Einzeldokumente: Logs schreiben und lesen, Gerätekennung, Positionen, Dokumente erkennen, Papierkorb, lokaler Stand, Verdichten. Dateisystem hinter einem Trait: auf Apple implementiert es die Swift-Hülle (`NSFileCoordinator`, `NSFilePresenter`, Download ausgelagerter Dateien), in Tests ein simulierter Sync-Dienst |
| `annotate-anchor` | Verankern und Neu-Verankern von Markierungen über Position, Zitat und Kontext |
| `annotate-index` | Volltextindex (Tantivy), ab V1 semantischer Index |
| `annotate-pdfwrite` | Einbetten mit `lopdf`: Appearance-Streams, `/NM`, Info-Wörterbuch, Zurücknehmen |
| `annotate-export` | Markdown mit Vorlagen und Live-Export, W3C-JSON, XFDF (V1), Anki (V1) |
| `annotate-learn` | Lernprojekte, Leinwand, Karteikarten, Planung mit `rs-fsrs` (V1) |
| `annotate-ai` | KI-Anbieter hinter gemeinsamer Schnittstelle, Vorschläge (V1). Eigene Kopie aus Amiscara Edit, keine gemeinsame Crate |
| `annotate-mcp` | MCP-Server mit `rmcp`, Rechte je Bibliothek, Protokoll (V1) |
| `annotate-cli` | Befehl `amiscara-annotate`, spricht mit der laufenden App, stdio-Brücke für MCP (V1) |
| `annotate-core` | Zusammenbau für die Hüllen: Sitzung, Ereignisse an die Oberfläche, Hintergrundaufgaben |
| `annotate-ffi` | UniFFI-Hülle für Swift und Kotlin, keine Logik |

Hüllen:

- `apps/AmiscaraAnnotate`: eine SwiftUI-App für Mac, iPad und iPhone mit gemeinsamem Code, Projekt über `project.yml` und xcodegen. Seiten werden als Kacheln aus dem Kern angezeigt (eigene Ansicht auf Basis von `CALayer`), Freihand auf dem iPad mit PencilKit als Ebene darüber, gespeichert als Punktfolge.
- `apps/desktop` (V2): Tauri 2 mit Svelte 5, Kacheln aus dem Kern auf einem Canvas.
- `apps/android` (V3): Kotlin mit Compose, Kern über UniFFI, Stift über die Jetpack-Ink-Bibliothek.

Querschnitt in jedem Meilenstein:

- **Prüfungen lokal vor jedem PR** mit `scripts/check.sh`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`, Swift-Anbindung und App-Build. Keine Builds über GitHub Actions bei Push oder PR, wie in Amiscara Edit.
- **Testkorpus** aus dem Engine-Spike wird zu `tests/corpus` (öffentliche PDFs, per Skript geladen, nicht eingecheckt) mit Referenzbildern und Text-Erwartungen.
- **Doku:** Jeder Meilenstein ergänzt `docs/` um das Neue. `CHANGELOG.md` je Merge.

## 3. Überblick

| Stufe | Meilenstein | Inhalt |
|---|---|---|
| MVP | M1 Fundament | Workspace, Engine-Anbindung mit Render-Worker, FFI, Spikes zu iCloud und PencilKit, Apps für Mac und iPad zeigen ein PDF |
| MVP | M2 Lesen | Ansicht mit Kacheln, Zoom, Seitenleiste, Tabs, Suche, Bibliothek mit Index |
| MVP | M3 Annotieren | Datenmodell, Logs, Dokumente erkennen, lokaler Stand, Markierungen, Notizen, Formen, Freihand, Annotationsliste |
| MVP | M4 Sync | Zusammenführen, fremde Logs, iCloud, Live-Aktualisierung, Sync-Prüfung, Fassungen, verdichteter Stand |
| MVP | M5 Export und Einbetten | Markdown-Export mit Live-Export, Rücksprung-Links, Einbetten ins PDF mit Einbett-Gerät |
| MVP | M6 Alltagsreife | Einstellungen, Barrierefreiheit, Messwerte, Datenschutzerklärung, Release Mac und TestFlight iPad, vier Wochen Einsatz |
| V1 | V1.1 Lernprojekte | Auszüge, Leinwand, Mindmap |
| V1 | V1.2 Karteikarten | Karteikarten, Lückentext, Bildverdeckung, Wiederholung mit FSRS, Anki-Export |
| V1 | V1.3 KI | Anbieter, Fragen mit Quellen, semantischer Index, Vorschläge, Aktionen |
| V1 | V1.4 Agenten und Befehl | MCP-Server, Rechte, Protokoll, Befehl `amiscara-annotate`, Kurzbefehle |
| V1 | V1.5 Formulare, Seiten, Scans | Formulare, Unterschrift, Seiten bearbeiten, OCR, Scannen |
| V1 | V1.6 Veröffentlichung | iPhone, WebDAV direkt, Metadaten, geteilte Bibliothek mit Kommentar-Threads, App Store |
| V2 | V2.1 Desktop-Hülle | Tauri-App mit Lesen, Annotieren, Sync, Export |
| V2 | V2.2 Desktop vollständig | Lernen, KI, MCP, Formulare, OCR, Pakete für Windows und Linux |
| V3 | V3.1 Android | Kotlin-App mit Lesen, Annotieren, Sync, Export, Stift |
| V3 | V3.2 Android vollständig | Lernen, KI, Formulare, OCR, Play Store |

## 4. MVP

Ziel: Auf Mac und iPad liest, markiert und exportiert man alle PDFs, die
Annotationen synchronisieren über iCloud Drive ohne Konflikt und landen als
Markdown im eigenen Notizordner.

### M1 Fundament

- Cargo-Workspace mit den Crates aus 2.3 (zunächst `model`, `engine`, `core`, `ffi`), Lints, `deny.toml`, `scripts/check.sh`, `setup.sh`
- PDFium einbinden: Binärdateien für macOS und iOS mit Prüfsumme, XCFramework, Lizenztexte
- Trait `PdfEngine`, Anbindung an PDFium, Render-Worker mit Vorrang, Abbruch und Kacheln
- Text mit Zeichenboxen je Seite, Suche im Dokument
- Testkorpus und Referenzbilder aus dem Spike übernehmen
- UniFFI-Hülle, `scripts/build-ffi.sh`, App-Projekt über `project.yml` für Mac und iPad
- PDFium für iOS als XCFramework mit Geräte- und Simulator-Slice, eingebettet und signiert
- Spike iCloud: Bibliothek in einem vom Nutzer gewählten iCloud-Ordner auf dem iPad, ausgelagerte Dateien, `NSFileCoordinator` und `NSFilePresenter` über ein UniFFI Foreign Trait
- Spike Stift: PencilKit als Ebene je sichtbarer Seite über der Kachelansicht, gemeinsames Zoomen und Scrollen, Rückbau gespeicherter Punktfolgen über `PKStroke`, Latenz gemessen
- Mac- und iPad-App öffnen ein PDF und zeigen es an

**Fertig, wenn** dieselbe App auf Mac und iPad das 756-seitige Testdokument öffnet und anzeigt, beide Spikes ein Ergebnis in `docs/spikes/` haben, die Tests des Korpus in `scripts/check.sh` laufen und `cargo test` auch unter Linux grün ist.

### M2 Lesen

- Ansicht: fortlaufend, Einzel- und Doppelseite, Zoom mit scharfen Kacheln, Themes und Nachtmodus
- Seitenleiste: Miniaturen, Inhaltsverzeichnis, Lesezeichen, Links im PDF mit Zurück
- Tabs und Fenster auf dem Mac, geteilte Ansicht, Split View auf dem iPad
- Lesestelle je Dokument (zunächst lokal)
- Bibliothek: Ordner wählen (Security-Scoped Bookmark), Raster und Liste, Sortieren, Favoriten, Zuletzt, Dateibeobachter
- Volltextindex der Bibliothek, Suche mit Trefferliste
- Passwortgeschützte PDFs
- Standard-Programm für PDF, Teilen-Menü, Öffnen aus der Dateien-App

Mockups: `bibliothek`, `bibliothek-liste`, `suche`, `geteilt`

**Fertig, wenn** eine Bibliothek mit 500 PDFs in iCloud Drive auf dem Mac durchsucht werden kann, das iPad die vorhandenen Dateien durchsucht und anzeigt, welche fehlen, und ein lokal vorhandenes Dokument in unter 300 ms an der Lesestelle offen ist.

### M3 Annotieren

- `annotate-model`: Annotation, Anker je Fassung, HLC, Regeln zum Zusammenführen aus Datenkonzept 6.3 mit Eigenschaftstests
- `annotate-store`: Gerätekennung (von Sicherungen ausgeschlossen), fortlaufende Nummer, Logs des eigenen Geräts mit `fsync`, lokaler Stand als Cache
- Dokumente erkennen nach Datenkonzept 4, doppelte Kennungen mit `document.alias`, Kopien, fehlende Dokumente
- Markierungen an Textauswahl mit Zitat und Kontext, Farben mit Bedeutung, Notiz in Markdown
- Pop-up-Notiz, Textfeld, Formen
- Freihand nach dem Ergebnis des Stift-Spikes: PencilKit auf dem iPad, Maus und Trackpad auf dem Mac, Speicherung als Punktfolge mit Druck, nur Stift, Marker und Füller
- Werkzeugleiste und schwebende Palette, Werkzeugsätze, Rückgängig
- Annotationsliste mit Filtern, Tags, Lesezeichen
- Vorhandene Annotationen im PDF einlesen
- Papierkorb mit 30 Tagen

Mockups: `dokument-mac`, `ipad-stift`, `annotationen`

**Fertig, wenn** alle Annotationsarten aus Datenkonzept 5.2 auf beiden Geräten angelegt, geändert und gelöscht werden können, ein Absturz mitten im Markieren nichts verliert und die Logzeilen gegen das Schema geprüft werden.

### M4 Sync

- Fremde Logs lesen ab gemerkter Position, Prüfsummen, Quarantäne, kürzer gewordene Dateien, Konfliktkopien, Zeilen aus der Zukunft
- Dateizugriff auf Apple über die Swift-Hülle nach dem iCloud-Spike, Download ausgelagerter Logs, Live-Aktualisierung offener Dokumente
- Sync-Prüfung mit Hinweis auf fehlende Geräte
- Fassungen: bekannte Fassungen, Neu-Verankern mit Anker je Fassung, verwaiste Annotationen mit Liste
- Format des verdichteten Stands festlegen und schreiben, Lesen für neue Geräte
- Tägliche Sicherung des zusammengeführten Stands im Datenordner
- Lesestelle über alle Geräte, Gerätestatus
- Simulierter Sync-Dienst im Test (verzögert, umsortiert, teilweise übertragen, Konfliktkopien) mit Eigenschaftstests

Mockups: `sync`, `neue-fassung`

**Fertig, wenn** zwei Geräte, die eine Woche offline markieren und dann abgleichen, denselben Stand haben, der Eigenschaftstest mit 10.000 zufälligen Abläufen grün ist und eine Bibliothek in Nextcloud zwischen Mac und einem zweiten Rechner abgleicht.

### M5 Export und Einbetten

- Markdown-Export mit Vorlagen, Standardvorlage für Obsidian, Vorschau
- Live-Export mit verwaltetem Bereich, Text außerhalb bleibt, ein Exportziel je Gerät
- Rechte-Flags des PDFs für Export beachten
- URL-Schema `amiscara-annotate://` für Öffnen an einer Annotation
- W3C-JSON-Export
- Einbetten mit `lopdf`: Appearance-Streams für alle Arten, `/NM`, `/AmiscaraDocID`, Zurücknehmen, Schutz bei signierten PDFs
- Einbett-Gerät je Bibliothek, die eigene neue Fassung über `patch` und `add` am Dokument (Datenkonzept 5.4), „Als Kopie exportieren“ auf anderen Geräten
- „Automatisch einbetten“ beim Schließen, standardmäßig aus

Mockups: `export`, `markdown`, `einbetten`

**Fertig, wenn** ein eingebettetes PDF in mehreren anderen Programmen gleich aussieht, `qpdf --check` besteht, ein zweites Einbetten keine doppelten Annotationen erzeugt und ein Link aus dem Vault die richtige Stelle öffnet.

### M6 Alltagsreife

- Erster Start, Einstellungen (Allgemein, Bibliotheken, Werkzeuge)
- Barrierefreiheit: VoiceOver mit Seitentext, Tastatur vollständig, Kontraste
- Messwerte aus Abschnitt 7 in `scripts/bench.sh`, Ergebnis je Release in `docs/messwerte.md`
- PDFium selbst bauen (`scripts/build-pdfium.sh`)
- Lizenzanzeige mit `cargo about` und den Drittlizenzen von PDFium
- Datenschutzerklärung (Download-Server, Update-Prüfung, Webseiten, E-Mail an den Support, TestFlight), nur was es schon gibt; KI, WebDAV und Fehlerberichte kommen mit der Funktion dazu, Privacy Manifest mit Required-Reason-APIs, Datenschutzangaben in App Store Connect
- Store-Formalien: Händlerstatus nach DSA (offen bis zur Einreichung in V1.6), Impressum auf der Support-Seite, `ITSAppUsesNonExemptEncryption = NO` mit Begründung in `docs/release.md`
- Mac: Developer ID, Notarisierung, Sparkle (`scripts/release.sh`, `scripts/bump-build.sh`)
- iPad: TestFlight
- Tägliche Sicherung der eigenen Logs im Datenordner
- Vier Wochen Einsatz, Befunde als Issues

Mockups: `erster-start`, `einstellungen-bibliothek`

**Fertig, wenn** die vier Wochen ohne Datenverlust und ohne Rückgriff auf ein anderes Programm vorbei sind.

## 5. V1

Ziel: vollständige Apple-Version mit Lernen, KI und Agenten, veröffentlicht im
App Store und für den Mac als Download.

### V1.1 Lernprojekte

- Lernprojekt als Objekt, Dokumente zuordnen
- Auszug aus Markierung oder Bildausschnitt, Bilder in `assets/`
- Leinwand: Elemente, Gruppen, Verbindungen mit Beschriftung, Zoom, Sprung ins PDF
- Mindmap als Leinwand mit Baum-Layout, vorbelegt aus dem Inhaltsverzeichnis
- Verweise zwischen Annotationen mit Rücklinks

Mockups: `leinwand`, `mindmap`

### V1.2 Karteikarten

- Karteikarten: Frage und Antwort, Lückentext aus Markierung, Bildverdeckung
- Wiederholung mit FSRS (Planung mit `rs-fsrs`, Optimieren der Parameter mit `fsrs` nur optional), Bewertungen als Ereignisse, Lerntag ab 4 Uhr, Tageslimit je Gerät, Statistik
- Anki-Export

Mockups: `karteikarte`, `wiederholung`

### V1.3 KI

- `annotate-ai` mit Anbietern: Apple Foundation Models (nur wo verfügbar, ab macOS und iPadOS 26, Kontextfenster von 4.096 Token beachten), Ollama, LM Studio, Anthropic und OpenAI mit eigenem Schlüssel, Sign in with ChatGPT nach dessen Bedingungen mit PKCE
- Claude Code nur als Build-Option `claude-code`, standardmäßig aus, nie in Store-Builds, nur Aufruf des vom Nutzer installierten, unveränderten Programms
- Zustimmung je Anbieter, Anzeige vor dem Senden, KI-Regel und KI-Obergrenze je Bibliothek, Rechte-Flags des PDFs
- Fragen an Dokument, Projekt und Bibliothek mit Quellen, Abruf auf das Token-Budget des Anbieters ausgelegt
- Semantischer Index auf dem Gerät: auf Apple mit `NLContextualEmbedding` (System, kein Download), sonst ein mitgeliefertes kleines Modell
- Vorschläge für Markierungen, Karteikarten und Quizfragen, Annehmen einzeln und gesammelt, Herkunft bleibt erhalten
- Aktionen als Markdown-Dateien

Mockups: `ki`, `ki-anbieter`

### V1.4 Agenten und Befehl

- MCP-Server in der Mac-App (Download-Version): Streamable HTTP nur auf 127.0.0.1 mit Token je Client, Werkzeuge zum Auflisten, Lesen, Suchen, Export als Antwort (schreibt keine Dateien), Vorschlagen; Agentenrechte je Bibliothek, gesperrt bei KI-Regel „nur lokal“ oder „keine KI“; Grenzen für Vorschläge; Agenten-Protokoll
- Text aus PDFs als Daten gekennzeichnet
- Befehl `amiscara-annotate`: `export`, `search`, `list`, `embed`, spricht mit der laufenden App, dieselben Rechte wie ein Agent oder ausdrücklich „wie Nutzer“, dazu `amiscara-annotate mcp` als stdio-Brücke
- Kurzbefehle und App Intents

Mockups: `agenten`

### V1.5 Formulare, Seiten, Scans

- Formulare ausfüllen und flach speichern über PDFium, Unterschrift im Schlüsselbund
- Seiten drehen, löschen, umsortieren, einfügen, zusammenführen, extrahieren, Begleitdaten umziehen
- OCR mit Vision, Textebene ins PDF oder nur in die Begleitdaten
- Scannen mit VisionKit, Continuity Camera
- Rendern auf dem Mac in einem eigenen XPC-Dienst

### V1.6 Veröffentlichung

- iPhone-Oberfläche
- WebDAV und Nextcloud direkt in der App, Offline-Markierung
- Metadaten, DOI, Literaturangaben, Handoff
- Geteilte Bibliothek: Hinweis beim ersten Öffnen, Filter nach Autor, Kommentar-Threads, KI-Obergrenze
- Alte Logs löschen und Inhalte endgültig gelöschter Objekte beim Verdichten entfernen
- XFDF-Import und -Export, HTML-Zusammenfassung, nur annotierte Seiten
- Import vom reMarkable: Markierungen (mit markiertem Text) und Handschrift aus `.rmdoc` als Annotationen, Parser für das Format v6 in Rust
- Mac App Store: zweiter Build in der Sandbox ohne MCP-Server, Befehl und Claude Code, Bibliothekszugriff über Security-Scoped Bookmarks
- Datenschutzerklärung ergänzen (KI, WebDAV), App-Store-Einreichung (iPad, iPhone, Mac) mit Review-Notes (das Repo ist schon öffentlich)

## 6. V2 und V3

### V2.1 Desktop-Hülle

Tauri 2 mit Svelte 5, Kacheln aus dem Kern auf einem Canvas, Annotieren mit
Maus und Stift (Windows Ink, Wacom unter Linux), Bibliothek, Sync über Ordner
(Nextcloud-Client, Syncthing) und direkt über WebDAV, Export und Einbetten.
PDFium-Binärdateien für Windows und Linux, Pakete als MSI, Flatpak und AppImage.

### V2.2 Desktop vollständig

Lernen, KI, MCP-Server und Befehl, Formulare, OCR (Windows.Media.Ocr,
Tesseract unter Linux), Updates.

### V3.1 Android

Kotlin mit Compose, Kern über UniFFI, Speicherzugriff über den Storage Access
Framework, Stift über Jetpack Ink, Lesen, Annotieren, Sync, Export.

### V3.2 Android vollständig

Lernen, KI, Formulare, OCR mit ML Kit, Play Store.

## 7. Zielwerte

Gemessen auf dem Mac des Maintainers und einem iPad Pro, Testkorpus aus dem
Spike, alle Dateien lokal vorhanden.

| Messung | Ziel |
|---|---|
| Kaltstart bis Bibliothek sichtbar | unter 1 s |
| Dokument öffnen bis erste Seite scharf | unter 300 ms |
| Blättern ohne leere Kachel bei normalem Tempo | 60 Bilder je Sekunde, ProMotion 120 |
| Stiftlatenz auf dem iPad | höchstens 5 ms mehr als eine reine PencilKit-Fläche (Messung im Stift-Spike) |
| Markierung bis Eintrag im Log | unter 50 ms |
| Änderung eines anderen Geräts sichtbar, nachdem der Sync-Dienst die Datei geliefert hat | unter 2 s |
| Suche in 500 PDFs | unter 200 ms |
| Speicher beim Anzeigen eines großen Plans | unter 600 MB auf dem iPad, ohne erweitertes Speicherlimit |

## 8. Entscheidungen mit Termin

| Entscheidung | Bis |
|---|---|
| Schnittstelle zu Amiscara Writer: Szenenkennung im PDF, Datenformat, Übergabe (zuerst Lektorat zurück an die Szene) | vor V1.4 |
| hayro als Renderer prüfen (Textextraktion, CID) | vor V2.1 |

Entschieden am 2026-11-21: macOS 15 und iPadOS 18 als Mindestversionen; Mac-App als Download und zusätzlich im Mac App Store (ohne MCP-Server, Befehl und Claude Code); kein MCP-Zugang für iPad und iPhone; „Automatisch einbetten“ standardmäßig aus; KI-Schicht als eigene Kopie aus Amiscara Edit; Import vom reMarkable in V1.6.

## 9. Risiken

Die Risikomatrix steht im [Konzept](konzept.md), Abschnitt 9. Für die
Umsetzung zusätzlich:

- **`pdfium-render` ist ein Ein-Personen-Projekt.** Gegenmaßnahme: Engine hinter dem Trait, Version fest, bei Bedarf eigener Fork; die genutzte Fläche der API bleibt klein.
- **PDFium-Binärdateien von Dritten.** Für Mac und iPad selbst gebaut (#53), für die Linux-Tests bis V2 noch fremd, mit fester Prüfsumme.
- **Nur auf dem Mac gemessen.** iPad, iPhone, Windows, Linux und Android wurden im Spike nur gebaut. M1 misst als Erstes auf dem iPad.
- **Speicher bei großen Seiten** (0,4 bis 1,4 GB für eine Karte in dreifacher Größe). Gegenmaßnahme: nur Kacheln rendern, nie eine ganze Seite in voller Auflösung.
- **XFA-Formulare** bräuchten einen deutlich größeren PDFium-Build. Bewusst nicht vorgesehen (Funktionsliste, Abschnitt 7).
