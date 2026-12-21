# Amiscara Annotate: Implementierungsplan

Version 0.1, Stand 2026-11-21.

Dieser Plan zerlegt die Meilensteine aus dem [Umsetzungsplan](umsetzungsplan.md)
in Arbeitspakete. Jedes Paket wird ein GitHub-Issue im Meilenstein gleichen
Namens und läuft durch den Issue-Workflow (`/issue-plan`, `/issue-implement`).
Die Kennung vorne (zum Beispiel `M1-03`) steht im Issue-Titel nicht, sie dient
nur den Verweisen in diesem Plan. Die Issue-Nummern stehen hinter der Kennung,
sobald die Issues angelegt sind. Für MVP und V1 sind sie angelegt (#1 bis #98),
V2 und V3 bekommen ihre Issues, wenn V1.6 abgeschlossen ist.

Jedes Paket nennt Typ, Aufwand (`klein` oder `normal`, wie die Labels
`aufwand:klein` und `aufwand:normal`), Kurzname für den Branch, die Pakete, die
vorher fertig sein müssen, und die Abschnitte der Doku, auf die es sich stützt.
Innerhalb eines Meilensteins können Pakete ohne gegenseitige Abhängigkeit
parallel laufen.

Querschnitt für jedes Paket: `scripts/check.sh` grün, Doku in `docs/` ergänzt,
Eintrag in `CHANGELOG.md`.

## M1 Fundament

Fertig, wenn dieselbe App auf Mac und iPad das 756-seitige Testdokument öffnet und anzeigt, beide Spikes ein Ergebnis in `docs/spikes/` haben, die Tests des Korpus in `scripts/check.sh` laufen und `cargo test` auch unter Linux grün ist.

### M1-01 (#1) Kern: Cargo-Workspace mit Lints und Prüfskript
Typ: Task · Aufwand: klein · Kurzname: workspace-geruest · Abhängig: – · Bezug: umsetzungsplan 2.2, umsetzungsplan 2.3

Workspace (Edition 2024) mit den ersten Crates `annotate-model`, `annotate-engine`, `annotate-core` und `annotate-ffi` als Gerüst, Workspace-Lints wie in Amiscara Edit, `deny.toml` mit der Lizenz-Allowlist, `scripts/check.sh`, `setup.sh` und `CHANGELOG.md`.

- [ ] `cargo build` und `cargo test` laufen für den leeren Workspace
- [ ] `scripts/check.sh` führt fmt, clippy mit `-D warnings`, test und `cargo deny check` aus
- [ ] Weg für `cargo test` unter Linux ist beschrieben und einmal durchlaufen (ohne GitHub Actions)

### M1-02 (#2) Engine: PDFium-Binärdateien für macOS und iOS einbinden
Typ: Task · Aufwand: normal · Kurzname: pdfium-binaries · Abhängig: M1-01 · Bezug: umsetzungsplan 2.1

PDFium aus `bblanchon/pdfium-binaries` mit festgehaltener Version und Prüfsumme in `vendor/pdfium.lock`, Ladeskript, XCFramework mit Slices für macOS, iOS-Gerät und Simulator, Lizenztexte der Drittbibliotheken.

- [ ] Skript lädt und prüft die Binärdateien, `vendor/` bleibt aus Git
- [ ] XCFramework mit allen Slices entsteht reproduzierbar
- [ ] Lizenztexte von PDFium und seinen Drittbibliotheken liegen bei

### M1-03 (#3) Engine: Trait PdfEngine und PDFium-Anbindung
Typ: Feature · Aufwand: normal · Kurzname: pdfengine-trait · Abhängig: M1-01, M1-02 · Bezug: umsetzungsplan 2.1, umsetzungsplan 2.3

Trait `PdfEngine` (öffnen, Seitengröße, Kachel rendern, Text mit Zeichenboxen, Suche) und die Umsetzung mit `pdfium-render`. Der Trait passt über eine Prozessgrenze: keine Zeiger, Kacheln als Bytes. Nur diese Crate kennt PDFium.

- [ ] Öffnen, Rendern einer Kachel, Text mit Zeichenboxen und Suche sind getestet
- [ ] Kein anderes Crate hängt von `pdfium-render` ab
- [ ] `unsafe` ist auf die begründete Stelle beschränkt, falls schon nötig

### M1-04 (#4) Engine: Render-Worker mit Vorrang, Abbruch und Kachel-Cache
Typ: Feature · Aufwand: normal · Kurzname: render-worker · Abhängig: M1-03 · Bezug: umsetzungsplan 2.1

Ein Worker serialisiert alle PDFium-Aufrufe: Warteschlange mit Vorrang (sichtbare Kacheln, Miniaturen, Text für Index und Verankerung), Abbruch veralteter Aufträge, Kacheln für große Seiten, Kachel-Cache.

- [ ] Aufträge mit höherem Vorrang überholen wartende niedrigere
- [ ] Abgebrochene Aufträge liefern kein Ergebnis mehr
- [ ] Test mit vielen gleichzeitigen Anfragen aus mehreren Threads ohne Absturz

### M1-05 (#5) Tests: Testkorpus und Referenzbilder aus dem Engine-Spike übernehmen
Typ: Task · Aufwand: klein · Kurzname: testkorpus · Abhängig: M1-03 · Bezug: umsetzungsplan 2.3

`tests/corpus` mit den öffentlichen PDFs des Spikes (per Skript geladen, nicht eingecheckt), Referenzbildern und Text-Erwartungen, eingebunden in `scripts/check.sh`.

- [ ] Ladeskript holt den Korpus mit Prüfsummen
- [ ] Bildvergleich mit Toleranz und Text-Erwartungen laufen in `scripts/check.sh`

### M1-06 (#6) FFI: UniFFI-Hülle und Build-Skript für Swift
Typ: Task · Aufwand: normal · Kurzname: uniffi-huelle · Abhängig: M1-03 · Bezug: umsetzungsplan 2.3

`annotate-core` mit einer ersten Sitzung (Dokument öffnen, Kachel anfordern), `annotate-ffi` als reine UniFFI-Hülle, `scripts/build-ffi.sh` erzeugt Swift-Bindings und ein XCFramework des Kerns.

- [ ] Swift kann ein Dokument öffnen und eine Kachel als Bild erhalten
- [ ] `annotate-ffi` enthält keine Logik
- [ ] Build-Skript läuft für macOS, iOS-Gerät und Simulator

### M1-07 (#7) App: SwiftUI-App für Mac und iPad zeigt ein PDF
Typ: Feature · Aufwand: normal · Kurzname: app-geruest · Abhängig: M1-04, M1-06 · Bezug: umsetzungsplan 2.3, umsetzungsplan M1

`apps/AmiscaraAnnotate` über `project.yml` und xcodegen, Bundle-ID `net.staude.amiscara.annotate`, Mindestversionen macOS 15 und iPadOS 18, PDFium eingebettet und signiert. Ein PDF lässt sich öffnen und in einer Kachelansicht auf Basis von `CALayer` blättern.

- [ ] Mac und iPad öffnen das 756-seitige Testdokument und zeigen es an
- [ ] `.xcodeproj` ist nicht eingecheckt
- [ ] App-Build ist Teil von `scripts/check.sh`

### M1-08 (#8) Spike: iCloud-Bibliothek über ein UniFFI Foreign Trait
Typ: Task · Aufwand: normal · Kurzname: spike-icloud · Abhängig: M1-06 · Bezug: datenkonzept 6.4, datenkonzept 6.7, umsetzungsplan M1

Bibliothek in einem vom Nutzer gewählten iCloud-Ordner auf dem iPad: ausgelagerte Dateien erkennen und laden, `NSFileCoordinator` und `NSFilePresenter` hinter einem Foreign Trait, das der Rust-Kern aufruft.

- [ ] Ergebnis in `docs/spikes/icloud.md` mit Empfehlung für M4
- [ ] Änderung auf dem Mac ist auf dem iPad ohne Neustart sichtbar

### M1-09 (#9) Spike: PencilKit-Ebene über der Kachelansicht
Typ: Task · Aufwand: normal · Kurzname: spike-stift · Abhängig: M1-07 · Bezug: umsetzungsplan M1, umsetzungsplan 7

PencilKit als Ebene je sichtbarer Seite, gemeinsames Zoomen und Scrollen mit den Kacheln, Rückbau gespeicherter Punktfolgen über `PKStroke`, Latenz gegenüber einer reinen PencilKit-Fläche gemessen.

- [ ] Ergebnis in `docs/spikes/stift.md` mit Messwerten
- [ ] Mehrlatenz liegt bei höchstens 5 ms oder der Bericht nennt den Ausweg

## M2 Lesen

Fertig, wenn eine Bibliothek mit 500 PDFs in iCloud Drive auf dem Mac durchsucht werden kann, das iPad die vorhandenen Dateien durchsucht und anzeigt, welche fehlen, und ein lokal vorhandenes Dokument in unter 300 ms an der Lesestelle offen ist.

### M2-01 (#10) Ansicht: Fortlaufend, Einzel- und Doppelseite mit scharfem Zoom
Typ: Feature · Aufwand: normal · Kurzname: ansicht-modi · Abhängig: M1-07 · Bezug: features, umsetzungsplan M2

Ansichtsmodi fortlaufend, Einzelseite und Doppelseite, Zoom mit nachgeladenen scharfen Kacheln, flüssiges Blättern.

- [ ] Alle drei Modi auf Mac und iPad
- [ ] Beim Zoomen erscheinen scharfe Kacheln ohne Flackern
- [ ] Blättern ohne leere Kachel bei normalem Tempo

### M2-02 (#11) Ansicht: Themes und Nachtmodus
Typ: Feature · Aufwand: klein · Kurzname: themes-nachtmodus · Abhängig: M2-01 · Bezug: features

Hell, Sepia, Dunkel und Nachtmodus mit umgekehrten Seitenfarben, je Dokument oder global.

- [ ] Umschalten ohne Neuladen des Dokuments
- [ ] Bilder bleiben im Nachtmodus erkennbar

### M2-03 (#12) Seitenleiste: Miniaturen, Inhaltsverzeichnis und Lesezeichen
Typ: Feature · Aufwand: normal · Kurzname: seitenleiste · Abhängig: M2-01 · Bezug: features, umsetzungsplan M2

Seitenleiste mit Miniaturen (Vorrang nach den sichtbaren Kacheln), Inhaltsverzeichnis aus dem PDF und Lesezeichen des PDFs.

- [ ] Sprung über Miniatur und Inhaltsverzeichnis
- [ ] Miniaturen bremsen das Rendern sichtbarer Seiten nicht

### M2-04 (#13) Ansicht: Links im PDF mit Zurück
Typ: Feature · Aufwand: klein · Kurzname: pdf-links · Abhängig: M2-01 · Bezug: features

Interne Links springen an die Zielstelle, Zurück und Vor wie im Browser, externe Links mit Rückfrage.

- [ ] Interne Links und Zurück funktionieren
- [ ] Externe Links öffnen erst nach Bestätigung

### M2-05 (#14) App: Tabs und Fenster auf dem Mac, Split View auf dem iPad
Typ: Feature · Aufwand: normal · Kurzname: tabs-fenster · Abhängig: M2-01 · Bezug: features, umsetzungsplan M2

Mehrere Dokumente in Tabs und Fenstern auf dem Mac, geteilte Ansicht eines oder zweier Dokumente, Split View und mehrere Szenen auf dem iPad.

- [ ] Tabs und Fenster stellen sich nach dem Neustart wieder her
- [ ] Geteilte Ansicht mit zwei Dokumenten nebeneinander

### M2-06 (#15) Lesen: Lesestelle je Dokument lokal speichern
Typ: Feature · Aufwand: klein · Kurzname: lesestelle-lokal · Abhängig: M2-01 · Bezug: datenkonzept 10

Seite, Position und Zoom je Dokument im lokalen Datenordner, beim Öffnen wiederhergestellt. Der Abgleich über Geräte folgt in M4.

- [ ] Dokument öffnet an der letzten Stelle
- [ ] Öffnen an der Lesestelle unter 300 ms bei lokal vorhandener Datei

### M2-07 (#16) Bibliothek: Ordner wählen, Raster und Liste
Typ: Feature · Aufwand: normal · Kurzname: bibliothek-ansicht · Abhängig: M1-07 · Bezug: datenkonzept 2, datenkonzept 3, umsetzungsplan M2

Bibliotheksordner per Security-Scoped Bookmark wählen, Ansicht als Raster und Liste, Sortieren, Favoriten, Zuletzt geöffnet.

- [ ] Zugriff auf den Ordner bleibt nach Neustart erhalten
- [ ] 500 PDFs lassen sich flüssig durchblättern und sortieren

### M2-08 (#17) Bibliothek: Dateibeobachter und ausgelagerte Dateien
Typ: Feature · Aufwand: normal · Kurzname: dateibeobachter · Abhängig: M2-07, M1-08 · Bezug: datenkonzept 6.4, datenkonzept 6.7

Neue, verschobene und gelöschte Dateien erscheinen ohne Neustart. Auf dem iPad zeigt die Bibliothek, welche Dateien noch nicht geladen sind, und lädt sie bei Bedarf.

- [ ] Änderungen im Ordner erscheinen ohne Neustart
- [ ] Nicht geladene Dateien sind erkennbar und lassen sich laden

### M2-09 (#18) Index: Volltextindex der Bibliothek mit Tantivy
Typ: Feature · Aufwand: normal · Kurzname: volltextindex · Abhängig: M1-04, M2-07 · Bezug: umsetzungsplan 2.3, datenkonzept 11

Crate `annotate-index`: Text über den Render-Worker (niedriger Vorrang) indizieren, Index im Cache, Suche über die Bibliothek mit Trefferliste und Sprung an die Fundstelle.

- [ ] Suche in 500 PDFs unter 200 ms
- [ ] Index wird nach Änderungen an Dateien nachgeführt

### M2-10 (#19) Engine: Passwortgeschützte PDFs öffnen
Typ: Feature · Aufwand: klein · Kurzname: pdf-passwort · Abhängig: M1-07 · Bezug: features

Abfrage des Passworts, optional im Schlüsselbund merken.

- [ ] Geschützte Testdateien öffnen mit Passwort
- [ ] Gemerkte Passwörter liegen nur im Schlüsselbund

### M2-11 (#20) App: Standardprogramm für PDF, Teilen und Dateien-App
Typ: Feature · Aufwand: klein · Kurzname: pdf-oeffnen-mit · Abhängig: M1-07 · Bezug: features

Annotate als Programm für PDF anmelden, PDFs über das Teilen-Menü und aus der Dateien-App öffnen.

- [ ] Doppelklick im Finder und Öffnen aus der Dateien-App funktionieren
- [ ] Teilen an Annotate öffnet das Dokument

## M3 Annotieren

Fertig, wenn alle Annotationsarten aus Datenkonzept 5.3 auf beiden Geräten angelegt, geändert und gelöscht werden können, ein Absturz mitten im Markieren nichts verliert und die Logzeilen gegen das Schema geprüft werden.

### M3-01 (#21) Modell: Annotation, Anker je Fassung und HLC
Typ: Feature · Aufwand: normal · Kurzname: modell-annotation · Abhängig: M1-01 · Bezug: datenkonzept 5.1, datenkonzept 5.2, datenkonzept 6.2

Typen in `annotate-model`: Annotation nach W3C mit `aa:`-Feldern, Anker je Fassung, Hybrid Logical Clock als Zahlen, Logzeile mit `seq` und `crc`, JSON-Schema.

- [ ] Serialisieren und Lesen mit Tabellentests gegen Beispiele aus dem Datenkonzept
- [ ] JSON-Schema liegt im Repo, Tests prüfen dagegen

### M3-02 (#22) Modell: Zusammenführen pro Feld mit Eigenschaftstests
Typ: Feature · Aufwand: normal · Kurzname: merge-regeln · Abhängig: M3-01 · Bezug: datenkonzept 6.3

Last Writer Wins pro Feld, OR-Set für Tags, `del`, `restore` und `purge` mit dauerhaftem Grabstein.

- [ ] Eigenschaftstest: beliebige Reihenfolge derselben Änderungen ergibt denselben Stand
- [ ] Alle Fälle aus Datenkonzept 6.3 als Tabellentests

### M3-03 (#23) Store: Gerätekennung und eigene Logs mit fsync
Typ: Feature · Aufwand: normal · Kurzname: store-logs · Abhängig: M3-01 · Bezug: datenkonzept 3, datenkonzept 6.1, datenkonzept 6.2

Crate `annotate-store`: Gerätekennung von Sicherungen ausgeschlossen, Eintrag in `devices/`, fortlaufende Nummer, Anhängen an `log/<gerät>/<jjjj-mm>.jsonl` mit `fsync`. Dateisystem hinter einem Trait.

- [ ] Abbruch mitten im Schreiben verliert keine bestätigte Zeile
- [ ] Wiederhergestellte Sicherung erzeugt eine neue Gerätekennung

### M3-04 (#24) Store: Lokaler Stand als Cache und Papierkorb
Typ: Feature · Aufwand: normal · Kurzname: lokaler-stand · Abhängig: M3-02, M3-03 · Bezug: datenkonzept 7, datenkonzept 11

Zusammengeführter Stand als lokaler Cache, jederzeit aus den Logs neu aufbaubar, Papierkorb mit 30 Tagen.

- [ ] Gelöschter Cache wird aus den Logs identisch neu aufgebaut
- [ ] Papierkorb stellt wieder her und leert nach 30 Tagen

### M3-05 (#25) Store: Dokumente erkennen, Kopien und fehlende Dokumente
Typ: Feature · Aufwand: normal · Kurzname: dokumente-erkennen · Abhängig: M3-03 · Bezug: datenkonzept 4

Dokumentkennung nach Datenkonzept 4, `document.alias` bei doppelten Kennungen, Kopien und umbenannte oder verschobene Dateien, fehlende Dokumente.

- [ ] Umbenennen und Verschieben behalten die Annotationen
- [ ] Alle Fälle aus Datenkonzept 4 als Tests

### M3-06 (#26) Anker: Verankern über Position, Zitat und Kontext
Typ: Feature · Aufwand: normal · Kurzname: verankerung · Abhängig: M3-01, M1-03 · Bezug: datenkonzept 5.2, umsetzungsplan 2.3

Crate `annotate-anchor`: Markierungen an Zeichenindizes mit Zitat und Kontext verankern und an derselben Fassung exakt wiederfinden.

- [ ] Gleiche Anker auf Mac und iPad für dieselbe Datei
- [ ] Tests mit Korpusdateien, auch CJK und mehrspaltig

### M3-07 (#27) App: Markierungen an Textauswahl mit Notiz
Typ: Feature · Aufwand: normal · Kurzname: markierungen · Abhängig: M3-04, M3-06 · Bezug: datenkonzept 5.3, konzept 6.2

Textauswahl auf Mac und iPad, Hervorheben, Unterstreichen, Durchstreichen, Farben mit Bedeutung, Notiz in Markdown.

- [ ] Markierung anlegen, ändern und löschen auf beiden Geräten
- [ ] Markierung bis Eintrag im Log unter 50 ms

### M3-08 (#28) App: Pop-up-Notiz, Textfeld und Formen
Typ: Feature · Aufwand: normal · Kurzname: notizen-formen · Abhängig: M3-07 · Bezug: datenkonzept 5.3

Pop-up-Notiz an einer Stelle, Textfeld auf der Seite, Rechteck, Ellipse, Linie und Pfeil.

- [ ] Alle Arten anlegen, verschieben, ändern und löschen

### M3-09 (#29) App: Freihand mit Stift, Maus und Trackpad
Typ: Feature · Aufwand: normal · Kurzname: freihand · Abhängig: M3-07, M1-09 · Bezug: datenkonzept 5.3, umsetzungsplan M3

Nach dem Ergebnis des Stift-Spikes: PencilKit auf dem iPad, Maus und Trackpad auf dem Mac, Speicherung als Punktfolge mit Druck, Werkzeuge Stift, Marker und Füller.

- [ ] Freihand auf dem iPad mit Stift, auf dem Mac mit Maus
- [ ] Gespeicherte Striche sehen nach dem Neuladen gleich aus
- [ ] Mehrlatenz der Freihand über den Kacheln gegenüber einer reinen PencilKit-Fläche per Zeitlupe gemessen (`spikes/stift/tools/latency.py`), höchstens 5 ms, sonst Ausweg nach `docs/spikes/stift.md` umgesetzt
- [ ] Format für Marker und Füller festgelegt (ob Neigung, Breite oder Deckkraft je Punkt nötig sind), `docs/datenkonzept.md` 5.3 nachgezogen

### M3-10 (#30) App: Werkzeugleiste, Palette und Rückgängig
Typ: Feature · Aufwand: normal · Kurzname: werkzeugleiste · Abhängig: M3-07 · Bezug: features, konzept 7

Werkzeugleiste und schwebende Palette, Werkzeugsätze, Rückgängig und Wiederholen über alle Annotationsarten.

- [ ] Rückgängig wirkt auch auf gelöschte und verschobene Annotationen
- [ ] Werkzeugsätze bleiben je Gerät erhalten

### M3-11 (#31) App: Annotationsliste mit Filtern und Tags
Typ: Feature · Aufwand: normal · Kurzname: annotationsliste · Abhängig: M3-07 · Bezug: features, konzept 7

Liste aller Annotationen eines Dokuments mit Filter nach Art, Farbe, Tag und Autor, Tags vergeben, Lesezeichen als eigene Art, Sprung an die Stelle.

- [ ] Filter kombinierbar, Sprung an die Stelle
- [ ] Tags folgen dem OR-Set aus M3-02

### M3-12 (#32) Engine: Vorhandene Annotationen aus dem PDF einlesen
Typ: Feature · Aufwand: normal · Kurzname: annotationen-einlesen · Abhängig: M3-04, M1-03 · Bezug: datenkonzept 5.4

Annotationen, die schon im PDF stehen, als eigene Objekte übernehmen, ohne sie beim späteren Einbetten zu verdoppeln.

- [ ] Alle Annotationsarten des Korpus werden eingelesen
- [ ] Einlesen ist wiederholbar ohne Dubletten

## M4 Sync

Fertig, wenn zwei Geräte, die eine Woche offline markieren und dann abgleichen, denselben Stand haben, der Eigenschaftstest mit 10.000 zufälligen Abläufen grün ist und eine Bibliothek in Nextcloud zwischen Mac und einem zweiten Rechner abgleicht.

### M4-01 (#33) Store: Fremde Logs lesen mit Prüfsummen und Quarantäne
Typ: Feature · Aufwand: normal · Kurzname: fremde-logs · Abhängig: M3-04 · Bezug: datenkonzept 6.5

Fremde Logs ab gemerkter Position lesen, Prüfsumme je Zeile, Quarantäne für fehlerhafte Zeilen, kürzer gewordene Dateien, Konfliktkopien des Sync-Dienstes, Zeilen aus der Zukunft.

- [ ] Alle Sonderfälle aus Datenkonzept 6.5 als Tests
- [ ] Fuzzer für das Lesen fremder Logs läuft ohne Absturz

### M4-02 (#34) Tests: Simulierter Sync-Dienst mit Eigenschaftstest
Typ: Task · Aufwand: normal · Kurzname: sync-simulation · Abhängig: M4-01 · Bezug: umsetzungsplan 1, umsetzungsplan M4

Simulierter Sync-Dienst (verzögert, umsortiert, teilweise übertragen, Konfliktkopien) für mehrere simulierte Geräte, Eigenschaftstest mit 10.000 zufälligen Abläufen.

- [ ] Alle Geräte erreichen denselben Stand
- [ ] Test läuft in `scripts/check.sh`, die lange Variante getrennt

### M4-03 (#35) App: Dateizugriff über die Swift-Hülle mit Live-Aktualisierung
Typ: Feature · Aufwand: normal · Kurzname: dateizugriff-apple · Abhängig: M4-01, M1-08 · Bezug: datenkonzept 6.4, datenkonzept 6.7

Dateisystem-Trait auf Apple mit `NSFileCoordinator` und `NSFilePresenter`, Download ausgelagerter Logs, offene Dokumente zeigen fremde Änderungen ohne Neuladen.

- [ ] Markierung auf dem Mac ist auf dem iPad in unter 2 s sichtbar, nachdem iCloud die Datei geliefert hat
- [ ] Verhalten im Hintergrund und nach Rückkehr in den Vordergrund getestet

### M4-04 (#36) Sync: Sync-Prüfung und Gerätestatus
Typ: Feature · Aufwand: normal · Kurzname: sync-pruefung · Abhängig: M4-01 · Bezug: datenkonzept 6.6

Gerätestatus aus `devices/`, Hinweis, wenn ein Gerät seit sieben Tagen nichts geliefert hat oder Logs fehlen.

- [ ] Hinweis erscheint für ein Gerät ohne Lebenszeichen
- [ ] Ansicht „Sync“ nach Mockup

### M4-05 (#37) Anker: Fassungen und Neu-Verankern
Typ: Feature · Aufwand: normal · Kurzname: fassungen · Abhängig: M3-06, M3-05 · Bezug: datenkonzept 4, datenkonzept 5.2, konzept 6.7

Bekannte Fassungen eines Dokuments, Neu-Verankern über Zitat und Kontext mit Anker je Fassung, verwaiste Annotationen mit Liste zum Zuordnen.

- [ ] Geänderte Datei behält die Markierungen, die sich wiederfinden lassen
- [ ] Verwaiste Annotationen erscheinen in einer Liste

### M4-06 (#38) Store: Verdichteter Stand für neue Geräte
Typ: Feature · Aufwand: normal · Kurzname: verdichteter-stand · Abhängig: M4-01 · Bezug: datenkonzept 7

Format des verdichteten Stands in `state/` festlegen und schreiben, neue Geräte lesen ihn und danach nur die neueren Logzeilen.

- [ ] Neues Gerät kommt mit Stand plus Rest der Logs auf denselben Stand wie mit allen Logs
- [ ] Format im Datenkonzept beschrieben

### M4-07 (#39) Store: Tägliche Sicherung des Stands
Typ: Feature · Aufwand: klein · Kurzname: sicherung-stand · Abhängig: M3-04 · Bezug: datenkonzept 10

Tägliche Sicherung des zusammengeführten Stands im Datenordner der App mit begrenzter Aufbewahrung.

- [ ] Sicherung lässt sich zurückspielen

### M4-08 (#40) Sync: Lesestelle über alle Geräte
Typ: Feature · Aufwand: klein · Kurzname: lesestelle-sync · Abhängig: M4-03, M2-06 · Bezug: konzept 6.3

Lesestelle als synchronisiertes Feld, Angebot „Weiterlesen auf Seite …“ beim Öffnen auf einem anderen Gerät.

- [ ] Weiterlesen auf dem iPad an der Stelle vom Mac

### M4-09 (#41) Test: Abgleich über Nextcloud zwischen zwei Rechnern
Typ: Task · Aufwand: klein · Kurzname: praxistest-nextcloud · Abhängig: M4-02, M4-03 · Bezug: umsetzungsplan M4

Bibliothek im Nextcloud-Ordner zwischen Mac und einem zweiten Rechner, eine Woche offline markieren und abgleichen.

- [ ] Beide Geräte haben danach denselben Stand
- [ ] Befunde als Issues

## M5 Export und Einbetten

Fertig, wenn ein eingebettetes PDF in mehreren anderen Programmen gleich aussieht, `qpdf --check` besteht, ein zweites Einbetten keine doppelten Annotationen erzeugt und ein Link aus dem Vault die richtige Stelle öffnet.

### M5-01 (#42) Export: Markdown mit Vorlagen und Vorschau
Typ: Feature · Aufwand: normal · Kurzname: markdown-export · Abhängig: M3-11 · Bezug: datenkonzept 12, konzept 6.4

Crate `annotate-export`: Markdown aus Annotationen mit Vorlagen, Standardvorlage für Obsidian, Vorschau vor dem Schreiben, Rücksprung-Links.

- [ ] Export mit Standardvorlage passt in den Vault
- [ ] Eigene Vorlage lässt sich anlegen und auswählen

### M5-02 (#43) Export: Live-Export mit verwaltetem Bereich
Typ: Feature · Aufwand: normal · Kurzname: live-export · Abhängig: M5-01 · Bezug: datenkonzept 12

Exportdatei wird bei Änderungen nachgeführt, nur der verwaltete Bereich wird ersetzt, Text außerhalb bleibt, ein Exportziel je Gerät.

- [ ] Eigener Text außerhalb des Bereichs bleibt erhalten
- [ ] Zwei Geräte schreiben nie dieselbe Exportdatei

### M5-03 (#44) Export: W3C-JSON und Rechte-Flags des PDFs
Typ: Feature · Aufwand: klein · Kurzname: json-export · Abhängig: M5-01 · Bezug: datenkonzept 12, datenkonzept 13

Export als W3C-JSON, Rechte-Flags des PDFs (`FPDF_GetDocPermissions`) für alle Exporte beachten.

- [ ] JSON validiert gegen das Schema
- [ ] Gesperrtes Kopieren verhindert den Textexport mit Hinweis

### M5-04 (#45) App: URL-Schema zum Öffnen an einer Annotation
Typ: Feature · Aufwand: klein · Kurzname: url-schema · Abhängig: M3-07 · Bezug: features

`amiscara-annotate://` öffnet Dokument und Annotation, auch aus dem Vault heraus.

- [ ] Link aus einer exportierten Notiz öffnet die richtige Stelle auf Mac und iPad

### M5-05 (#46) Einbetten: Appearance-Streams für alle Annotationsarten
Typ: Feature · Aufwand: normal · Kurzname: pdfwrite-appearance · Abhängig: M3-12 · Bezug: datenkonzept 5.4, umsetzungsplan 2.1

Crate `annotate-pdfwrite`: inkrementelles Update mit `lopdf` und eigenen Appearance-Streams für alle Arten aus Datenkonzept 5.3.

- [ ] Ergebnis besteht `qpdf --check`
- [ ] Darstellung in mehreren anderen Programmen verglichen und dokumentiert

### M5-06 (#47) Einbetten: Kennungen, Zurücknehmen und signierte PDFs
Typ: Feature · Aufwand: normal · Kurzname: pdfwrite-kennungen · Abhängig: M5-05 · Bezug: datenkonzept 5.4

`/NM` je Annotation und `/AmiscaraDocID` im Info-Wörterbuch, Zurücknehmen des letzten Einbettens, Schutz bei signierten PDFs.

- [ ] Zweites Einbetten erzeugt keine Dubletten
- [ ] Signierte PDFs werden nur nach Warnung und als Kopie geschrieben

### M5-07 (#48) Einbetten: Einbett-Gerät je Bibliothek
Typ: Feature · Aufwand: normal · Kurzname: einbett-geraet · Abhängig: M5-06, M4-05 · Bezug: datenkonzept 5.4, konzept 6.6

Nur das Einbett-Gerät schreibt in die Datei, die eigene neue Fassung melden `patch` und `add` an den Dokumenten der Gruppe (Datenkonzept 5.4, seit #47), andere Geräte bieten „Als Kopie exportieren“.

- [ ] Eingebettete Fassung wird auf anderen Geräten nicht als fremde Änderung gewertet
- [ ] Andere Geräte schreiben nie in die Originaldatei

### M5-08 (#49) Einbetten: Automatisch einbetten beim Schließen
Typ: Feature · Aufwand: klein · Kurzname: auto-einbetten · Abhängig: M5-07 · Bezug: konzept 6.6

Einstellung je Bibliothek, standardmäßig aus, nur auf dem Einbett-Gerät, beim Schließen des Dokuments.

- [ ] Standard ist aus
- [ ] Mit Einstellung an wird beim Schließen eingebettet

## M6 Alltagsreife

Fertig, wenn vier Wochen Einsatz ohne Datenverlust und ohne Rückgriff auf ein anderes Programm vorbei sind.

### M6-01 (#50) App: Erster Start und Einstellungen
Typ: Feature · Aufwand: normal · Kurzname: einstellungen · Abhängig: M5-08 · Bezug: konzept 6.1, umsetzungsplan M6

Erster Start mit Wahl der Bibliothek, Einstellungen mit den Bereichen Allgemein, Bibliotheken und Werkzeuge.

- [ ] Erster Start nach Mockup bis zur offenen Bibliothek
- [ ] Alle Einstellungen der bisherigen Meilensteine sind erreichbar

### M6-02 (#51) App: Barrierefreiheit
Typ: Feature · Aufwand: normal · Kurzname: barrierefreiheit · Abhängig: M3-11 · Bezug: umsetzungsplan M6

VoiceOver mit Seitentext und Annotationen, vollständige Bedienung per Tastatur, Kontraste geprüft.

- [ ] Dokument lässt sich mit VoiceOver lesen und markieren
- [ ] Alle Funktionen sind per Tastatur erreichbar

### M6-03 (#52) Messung: Zielwerte als Skript und Bericht
Typ: Task · Aufwand: normal · Kurzname: messwerte · Abhängig: M4-03 · Bezug: umsetzungsplan 7

`scripts/bench.sh` misst die Zielwerte aus Umsetzungsplan 7, Ergebnis je Release in `docs/messwerte.md`.

- [ ] Alle Zielwerte haben eine Messung
- [ ] Erster Bericht liegt vor

### M6-04 (#53) Engine: PDFium selbst bauen
Typ: Task · Aufwand: normal · Kurzname: pdfium-selbst-bauen · Abhängig: M1-02 · Bezug: umsetzungsplan 2.1

`scripts/build-pdfium.sh` baut PDFium ohne V8 und XFA für macOS und iOS, ersetzt die fremden Binärdateien.

- [ ] Korpustests laufen mit der eigenen Bauweise identisch
- [ ] Version und Prüfsumme in `vendor/pdfium.lock`

### M6-05 (#54) Recht: Lizenzanzeige
Typ: Task · Aufwand: klein · Kurzname: lizenzanzeige · Abhängig: M6-04 · Bezug: umsetzungsplan 2.2

Anzeige unter „Über“ aus `cargo about`, ergänzt um die Drittlizenzen von PDFium und die Swift-Pakete.

- [ ] Alle Lizenzen mit Anerkennungspflicht erscheinen
- [ ] Erzeugung ist Teil des Release-Skripts

### M6-06 (#55) Recht: Datenschutz und Store-Formalien
Typ: Task · Aufwand: normal · Kurzname: datenschutz-store · Abhängig: M6-01 · Bezug: umsetzungsplan M6, datenkonzept 13

Datenschutzerklärung, Privacy Manifest mit Required-Reason-APIs, Datenschutzangaben in App Store Connect, Händlerstatus nach DSA (offen bis #98), Impressum auf der Support-Seite, Begründung für `ITSAppUsesNonExemptEncryption` in `docs/release.md`.

- [ ] Datenschutzerklärung und Support-Seite veröffentlicht
- [ ] Privacy Manifest besteht die Prüfung beim Hochladen

### M6-07 (#56) Release: Mac mit Developer ID, Notarisierung und Sparkle
Typ: Task · Aufwand: normal · Kurzname: release-mac · Abhängig: M6-05 · Bezug: umsetzungsplan M6

`scripts/release.sh` und `scripts/bump-build.sh` nach den Projekt-Standards, Notarisierung, Sparkle-Feed.

- [ ] Notarisierte App installiert sich ohne Warnung
- [ ] Update über Sparkle von einer Vorversion funktioniert

### M6-08 (#57) Release: iPad über TestFlight
Typ: Task · Aufwand: klein · Kurzname: release-testflight · Abhängig: M6-06 · Bezug: umsetzungsplan M6

Archiv-Build, Hochladen, interne TestFlight-Gruppe.

- [ ] Build ist auf dem iPad über TestFlight installiert

### M6-09 (#58) Store: Tägliche Sicherung der eigenen Logs
Typ: Feature · Aufwand: klein · Kurzname: sicherung-logs · Abhängig: M3-03 · Bezug: datenkonzept 10

Tägliche Kopie der eigenen Logdateien im Datenordner der App mit begrenzter Aufbewahrung.

- [ ] Gelöschte Logdatei lässt sich aus der Sicherung wiederherstellen

### M6-10 (#59) Praxis: Vier Wochen Einsatz
Typ: Task · Aufwand: normal · Kurzname: vier-wochen-einsatz · Abhängig: M6-07, M6-08 · Bezug: umsetzungsplan 1 · Ohne KI: ja

Vier Wochen lang alle PDFs mit Annotate lesen und markieren, auf Mac und iPad mit einer Bibliothek in iCloud Drive. Befunde als eigene Issues.

- [ ] Vier Wochen ohne Datenverlust
- [ ] Kein Rückgriff auf ein anderes Programm

## V1.1 Lernprojekte

Lernprojekte mit Auszügen, Leinwand und Mindmap auf Mac und iPad.

### V1.1-01 (#60) Lernen: Lernprojekt als Objekt
Typ: Feature · Aufwand: normal · Kurzname: lernprojekt · Abhängig: M6-10 · Bezug: datenkonzept 8

Crate `annotate-learn`: Lernprojekt mit zugeordneten Dokumenten, im Log wie Annotationen.

- [ ] Projekt anlegen, Dokumente zuordnen, auf beiden Geräten sichtbar

### V1.1-02 (#61) Lernen: Auszüge aus Markierung oder Bildausschnitt
Typ: Feature · Aufwand: normal · Kurzname: auszuege · Abhängig: V1.1-01 · Bezug: datenkonzept 8, datenkonzept 3

Auszug aus einer Markierung oder einem Bildausschnitt, Bilder in `assets/<sha256>`, Sprung zurück ins PDF.

- [ ] Bildausschnitt landet einmal in `assets/`, auch bei mehrfacher Verwendung
- [ ] Sprung vom Auszug an die Stelle im PDF

### V1.1-03 (#62) Lernen: Leinwand
Typ: Feature · Aufwand: normal · Kurzname: leinwand · Abhängig: V1.1-02 · Bezug: datenkonzept 8, konzept 6.5

Leinwand mit Elementen, Gruppen, beschrifteten Verbindungen, Zoom und Sprung ins PDF.

- [ ] Leinwand nach Mockup auf Mac und iPad
- [ ] Gleichzeitige Änderungen auf zwei Geräten werden zusammengeführt

### V1.1-04 (#63) Lernen: Mindmap
Typ: Feature · Aufwand: normal · Kurzname: mindmap · Abhängig: V1.1-03 · Bezug: features

Mindmap als Leinwand mit Baum-Layout, vorbelegt aus dem Inhaltsverzeichnis.

- [ ] Mindmap aus dem Inhaltsverzeichnis eines Korpusdokuments

### V1.1-05 (#64) Annotationen: Verweise mit Rücklinks
Typ: Feature · Aufwand: klein · Kurzname: verweise · Abhängig: V1.1-01 · Bezug: features

Verweise zwischen Annotationen, auch über Dokumente, mit Rücklinks.

- [ ] Rücklinks erscheinen am Ziel

## V1.2 Karteikarten

Karteikarten mit Wiederholung nach FSRS und Anki-Export.

### V1.2-01 (#65) Lernen: Karteikarten mit Frage, Antwort und Lückentext
Typ: Feature · Aufwand: normal · Kurzname: karteikarten · Abhängig: V1.1-02 · Bezug: datenkonzept 8

Karteikarten der Arten qa und cloze, Lückentext direkt aus einer Markierung.

- [ ] Karte aus Markierung anlegen, bearbeiten, löschen

### V1.2-02 (#66) Lernen: Bildverdeckung
Typ: Feature · Aufwand: normal · Kurzname: bildverdeckung · Abhängig: V1.2-01 · Bezug: datenkonzept 8

Karteikarten der Art occlusion auf Bildausschnitten.

- [ ] Mehrere verdeckte Bereiche je Bild als einzelne Karten

### V1.2-03 (#67) Lernen: Wiederholung mit FSRS
Typ: Feature · Aufwand: normal · Kurzname: wiederholung-fsrs · Abhängig: V1.2-01 · Bezug: datenkonzept 8, umsetzungsplan V1.2

Planung mit `rs-fsrs`, Bewertungen als Ereignisse, Lerntag ab 4 Uhr, Tageslimit je Gerät, Statistik.

- [ ] Bewertungen auf zwei Geräten ergeben denselben Plan
- [ ] Ansicht „Wiederholung“ nach Mockup

### V1.2-04 (#68) Export: Anki-Export
Typ: Feature · Aufwand: klein · Kurzname: anki-export · Abhängig: V1.2-02 · Bezug: features

Export der Karteikarten eines Projekts als Anki-Paket.

- [ ] Paket lässt sich in Anki importieren, Bilder inklusive

## V1.3 KI

KI-Anbieter, Fragen mit Quellen, semantischer Index und Vorschläge.

### V1.3-01 (#69) KI: annotate-ai mit lokalen Anbietern
Typ: Feature · Aufwand: normal · Kurzname: ki-lokal · Abhängig: M6-10 · Bezug: umsetzungsplan V1.3, konzept 4.2

Crate `annotate-ai` als eigene Kopie der KI-Schicht aus Amiscara Edit. Anbieter Apple Foundation Models (nur ab macOS und iPadOS 26, 4.096 Token), Ollama und LM Studio.

- [ ] Alle drei Anbieter beantworten eine Anfrage
- [ ] Apple-Modelle erscheinen nur, wo das System sie anbietet

### V1.3-02 (#70) KI: Cloud-Anbieter und Sign in with ChatGPT
Typ: Feature · Aufwand: normal · Kurzname: ki-cloud · Abhängig: V1.3-01 · Bezug: umsetzungsplan V1.3

Anthropic und OpenAI mit eigenem Schlüssel im Schlüsselbund, Sign in with ChatGPT mit PKCE nach dessen Bedingungen.

- [ ] Schlüssel liegen nur im Schlüsselbund
- [ ] Anmeldung mit ChatGPT funktioniert und lässt sich widerrufen

### V1.3-03 (#71) KI: Build-Option claude-code
Typ: Feature · Aufwand: klein · Kurzname: ki-claude-code · Abhängig: V1.3-01 · Bezug: umsetzungsplan V1.3

Aufruf des vom Nutzer installierten Claude Code, nur mit der Build-Option `claude-code`, standardmäßig aus, nie in Store-Builds.

- [ ] Store-Builds enthalten den Code nachweislich nicht

### V1.3-04 (#72) KI: Zustimmung, KI-Regel und KI-Obergrenze
Typ: Feature · Aufwand: normal · Kurzname: ki-regeln · Abhängig: V1.3-01 · Bezug: konzept 4.2, datenkonzept 13

Zustimmung je Anbieter vor dem ersten Senden, Anzeige der gesendeten Daten, KI-Regel je Bibliothek, KI-Obergrenze aus der Bibliothek, Rechte-Flags des PDFs.

- [ ] Ohne Zustimmung verlässt kein Text das Gerät
- [ ] Obergrenze schränkt die Regel ein, erweitert sie nie

### V1.3-05 (#73) Index: Semantischer Index auf dem Gerät
Typ: Feature · Aufwand: normal · Kurzname: semantischer-index · Abhängig: M2-09 · Bezug: umsetzungsplan V1.3, datenkonzept 11

Einbettungen mit `NLContextualEmbedding` auf Apple, sonst ein mitgeliefertes kleines Modell, Index im Cache.

- [ ] Semantische Suche findet Stellen ohne gleiche Wörter
- [ ] Kein Download eines Modells auf Apple

### V1.3-06 (#74) KI: Fragen mit Quellen
Typ: Feature · Aufwand: normal · Kurzname: ki-fragen · Abhängig: V1.3-04, V1.3-05 · Bezug: konzept 6.8

Fragen an Dokument, Projekt und Bibliothek, Antwort mit Quellen und Sprung an die Stelle, Abruf auf das Token-Budget des Anbieters ausgelegt.

- [ ] Jede Aussage der Antwort hat eine anklickbare Quelle
- [ ] Funktioniert auch mit 4.096 Token

### V1.3-07 (#75) KI: Vorschläge annehmen
Typ: Feature · Aufwand: normal · Kurzname: ki-vorschlaege · Abhängig: V1.3-06 · Bezug: datenkonzept 9

Vorschläge für Markierungen, Karteikarten und Quizfragen, Annehmen einzeln und gesammelt, Herkunft im Feld `generator`.

- [ ] Vorschläge sind bis zur Annahme keine Annotationen
- [ ] Herkunft bleibt nach der Annahme erhalten

### V1.3-08 (#76) KI: Aktionen als Markdown-Dateien
Typ: Feature · Aufwand: klein · Kurzname: ki-aktionen · Abhängig: V1.3-06 · Bezug: features

Eigene KI-Aktionen als Markdown-Dateien mit Vorlage, im Menü auswählbar.

- [ ] Neue Datei erscheint ohne Neustart als Aktion

## V1.4 Agenten und Befehl

MCP-Server, Befehl `amiscara-annotate`, Kurzbefehle und der Rückweg des Lektorats nach Amiscara Writer.

### V1.4-01 (#77) Schnittstelle: Lektorat für Amiscara Writer festlegen
Typ: Task · Aufwand: normal · Kurzname: writer-schnittstelle · Abhängig: – · Bezug: konzept 10

Zusammen mit dem Konzept von Writer festlegen, wie Writer Szenen im Druck-PDF kennzeichnet, in welchem Format Annotate die Anmerkungen liefert und wie sie übergeben werden (Datei, URL-Schema, MCP). Ergebnis als Abschnitt im Datenkonzept.

- [ ] Szenenkennung im PDF festgelegt
- [ ] Datenformat und Übergabe im Datenkonzept beschrieben
- [ ] Writer-Konzept verweist auf denselben Stand

### V1.4-02 (#78) MCP: Server auf 127.0.0.1 mit Token
Typ: Feature · Aufwand: normal · Kurzname: mcp-server · Abhängig: M6-10 · Bezug: umsetzungsplan V1.4, konzept 4.2

Crate `annotate-mcp` mit `rmcp`, Streamable HTTP nur auf 127.0.0.1, Token je Client, nur in der Download-Version für den Mac.

- [ ] Verbindung ohne gültiges Token wird abgelehnt
- [ ] Store-Builds enthalten keinen MCP-Server

### V1.4-03 (#79) MCP: Werkzeuge zum Lesen, Suchen und Vorschlagen
Typ: Feature · Aufwand: normal · Kurzname: mcp-werkzeuge · Abhängig: V1.4-02 · Bezug: umsetzungsplan V1.4, datenkonzept 9

Werkzeuge zum Auflisten, Lesen, Suchen, Export als Antwort (schreibt keine Dateien) und Vorschlagen mit Grenzen, Text aus PDFs als Daten gekennzeichnet.

- [ ] Alle Werkzeuge mit Tests
- [ ] Vorschläge halten die Grenzen aus Datenkonzept 9 ein

### V1.4-04 (#80) MCP: Agentenrechte und Protokoll
Typ: Feature · Aufwand: normal · Kurzname: agentenrechte · Abhängig: V1.4-02, V1.3-04 · Bezug: konzept 4.2

Rechte Keine, Lesen und Vorschlagen je Bibliothek in den Einstellungen der App, gesperrt bei „nur lokal“ oder „keine KI“, Agenten-Protokoll.

- [ ] Bibliothek ohne Recht ist für Agenten unsichtbar
- [ ] Jeder Zugriff steht im Protokoll

### V1.4-05 (#81) Befehl: amiscara-annotate
Typ: Feature · Aufwand: normal · Kurzname: befehl-cli · Abhängig: V1.4-03 · Bezug: umsetzungsplan V1.4

Crate `annotate-cli`: `export`, `search`, `list`, `embed` über die laufende App, Rechte wie ein Agent oder ausdrücklich „wie Nutzer“, `amiscara-annotate mcp` als stdio-Brücke.

- [ ] Alle Befehle mit Tests
- [ ] stdio-Brücke funktioniert mit einem MCP-Client

### V1.4-06 (#82) App: Kurzbefehle und App Intents
Typ: Feature · Aufwand: normal · Kurzname: app-intents · Abhängig: M6-10 · Bezug: umsetzungsplan V1.4

App Intents für Öffnen, Suchen und Exportieren, nutzbar in Kurzbefehlen auf Mac und iPad.

- [ ] Kurzbefehl exportiert die Annotationen eines Dokuments

### V1.4-07 (#83) Schnittstelle: Lektorat aus Writer-PDFs zurückgeben
Typ: Feature · Aufwand: normal · Kurzname: writer-lektorat · Abhängig: V1.4-01, M5-03 · Bezug: konzept 10

Annotate erkennt Druck-PDFs aus Writer an der Szenenkennung und gibt Markierungen und Kommentare mit Szenenbezug im festgelegten Format aus.

- [ ] Anmerkungen an einem Writer-PDF tragen die Szenenkennung
- [ ] Übergabe nach dem in V1.4-01 festgelegten Weg

## V1.5 Formulare, Seiten, Scans

Formulare, Unterschrift, Seiten bearbeiten, OCR und Scannen.

### V1.5-01 (#84) Formulare: Ausfüllen und flach speichern
Typ: Feature · Aufwand: normal · Kurzname: formulare · Abhängig: M6-10 · Bezug: umsetzungsplan 2.1, umsetzungsplan V1.5

Ausfüllen über PDFium mit `FPDF_INCREMENTAL` (kleine FFI-Funktion, begründetes `unsafe`), flach speichern als neue Datei.

- [ ] Formulare des Korpus lassen sich ausfüllen, `qpdf --check` sauber
- [ ] Patch für `pdfium-render` vorgeschlagen

### V1.5-02 (#85) Formulare: Unterschrift im Schlüsselbund
Typ: Feature · Aufwand: klein · Kurzname: unterschrift · Abhängig: V1.5-01 · Bezug: features

Unterschrift zeichnen, im Schlüsselbund ablegen und einsetzen.

- [ ] Unterschrift liegt nur im Schlüsselbund

### V1.5-03 (#86) Seiten: Drehen, löschen, umsortieren, einfügen, zusammenführen
Typ: Feature · Aufwand: normal · Kurzname: seiten-bearbeiten · Abhängig: M6-10 · Bezug: features, umsetzungsplan V1.5

Seiten drehen, löschen, umsortieren, einfügen, Dokumente zusammenführen, Seiten extrahieren, Begleitdaten ziehen mit um.

- [ ] Annotationen bleiben nach dem Umsortieren an ihren Seiten

### V1.5-04 (#87) OCR: Texterkennung mit Vision
Typ: Feature · Aufwand: normal · Kurzname: ocr-vision · Abhängig: M6-10 · Bezug: umsetzungsplan V1.5

OCR mit Vision, Textebene ins PDF oder nur in die Begleitdaten.

- [ ] Gescanntes Korpusdokument ist danach durchsuchbar und markierbar

### V1.5-05 (#88) Scannen: VisionKit und Continuity Camera
Typ: Feature · Aufwand: normal · Kurzname: scannen · Abhängig: V1.5-04 · Bezug: umsetzungsplan V1.5

Dokumente mit VisionKit auf dem iPad und mit Continuity Camera auf dem Mac scannen, OCR direkt danach.

- [ ] Scan landet als PDF in der Bibliothek

### V1.5-06 (#89) Engine: Rendern im XPC-Dienst auf dem Mac
Typ: Task · Aufwand: normal · Kurzname: render-xpc · Abhängig: M6-10 · Bezug: umsetzungsplan 2.1

Render-Worker auf dem Mac in einen eigenen XPC-Dienst verlegen, Absturz von PDFium reißt die App nicht mit.

- [ ] Absturz im Dienst wird abgefangen und der Dienst neu gestartet
- [ ] Zielwerte aus Umsetzungsplan 7 bleiben erreicht

## V1.6 Veröffentlichung

iPhone, WebDAV, geteilte Bibliothek, reMarkable-Import, Mac App Store und öffentliches Repo.

### V1.6-01 (#90) App: iPhone-Oberfläche
Typ: Feature · Aufwand: normal · Kurzname: iphone · Abhängig: M6-10 · Bezug: features

Gleiche App mit angepasster Oberfläche für das iPhone.

- [ ] Lesen, Markieren, Lernen und Export auf dem iPhone

### V1.6-02 (#91) Sync: WebDAV und Nextcloud direkt in der App
Typ: Feature · Aufwand: normal · Kurzname: webdav · Abhängig: M4-09 · Bezug: datenkonzept 6.4, datenkonzept 13

Bibliothek direkt über WebDAV, Zugangsdaten im Schlüsselbund, Markieren offline mit späterem Abgleich.

- [ ] Abgleich mit einer Nextcloud ohne Desktop-Client
- [ ] Offline-Markierungen kommen nach der Rückkehr an

### V1.6-03 (#92) Bibliothek: Metadaten, DOI und Handoff
Typ: Feature · Aufwand: normal · Kurzname: metadaten-doi · Abhängig: M6-10 · Bezug: features

Metadaten je Dokument, DOI-Abfrage, Literaturangaben, Handoff zwischen Mac, iPad und iPhone.

- [ ] DOI füllt die Metadaten
- [ ] Handoff öffnet das Dokument an der Lesestelle

### V1.6-04 (#93) Bibliothek: Geteilte Bibliothek mit Kommentar-Threads
Typ: Feature · Aufwand: normal · Kurzname: geteilte-bibliothek · Abhängig: M6-10 · Bezug: konzept 6.10

Hinweis beim ersten Öffnen einer fremden Bibliothek, Filter nach Autor, Kommentar-Threads, KI-Obergrenze.

- [ ] Zwei Personen kommentieren dieselbe Stelle im Thread

### V1.6-05 (#94) Store: Alte Logs löschen und Inhalte endgültig entfernen
Typ: Feature · Aufwand: normal · Kurzname: logs-aufraeumen · Abhängig: M4-06 · Bezug: datenkonzept 7

Beim Verdichten alte Logs löschen und Inhalte von `purge`-Objekten entfernen, Grabsteine bleiben.

- [ ] Endgültig gelöschter Text steht in keiner Datei der Bibliothek mehr

### V1.6-06 (#95) Export: XFDF und HTML-Zusammenfassung
Typ: Feature · Aufwand: normal · Kurzname: xfdf-html · Abhängig: M5-03 · Bezug: datenkonzept 12

XFDF-Import und -Export, HTML-Zusammenfassung, Export nur der annotierten Seiten.

- [ ] XFDF-Rundweg ohne Verlust für die unterstützten Arten

### V1.6-07 (#96) Import: Markierungen vom reMarkable
Typ: Feature · Aufwand: normal · Kurzname: remarkable-import · Abhängig: M3-12 · Bezug: umsetzungsplan V1.6

`.rmdoc` einlesen (Format v6, Parser in Rust): Markierungen mit markiertem Text als Markierungen, Handschrift als Freihand. Das bisherige Auswerte-Skript dient als Vergleich.

- [ ] Probedokument ergibt dieselben Markierungen wie das Skript
- [ ] Handschrift erscheint an der richtigen Stelle

### V1.6-08 (#97) Release: Mac App Store
Typ: Task · Aufwand: normal · Kurzname: mac-app-store · Abhängig: M6-07 · Bezug: umsetzungsplan V1.6

Zweiter Mac-Build in der Sandbox ohne MCP-Server, Befehl und Claude Code, Bibliothekszugriff über Security-Scoped Bookmarks.

- [ ] Store-Build besteht die Prüfung beim Hochladen
- [ ] Download-Version bleibt unverändert

### V1.6-09 (#98) Release: App-Store-Einreichung und öffentliches Repo
Typ: Task · Aufwand: normal · Kurzname: release-v1 · Abhängig: V1.6-01, V1.6-08 · Bezug: umsetzungsplan V1.6

Datenschutzerklärung ergänzen (KI, WebDAV), Einreichung für iPad, iPhone und Mac mit Review-Notes. Das Repo ist schon öffentlich.

- [ ] Apps sind im App Store
- [ ] Repo ist öffentlich, ohne Secrets in der Historie

## V2.1 Desktop-Hülle

Tauri-App für Windows und Linux mit Lesen, Annotieren, Sync und Export.

### V2.1-00 Kern: cargo test unter Windows
Typ: Task · Aufwand: klein · Kurzname: kern-windows · Abhängig: M1-01 · Bezug: umsetzungsplan 2.3

Der Kern wird auf einem eigenen Windows-Runner oder Build-Rechner getestet, ohne Workflow bei Push oder PR.

- [ ] `cargo test --workspace --locked` ist unter Windows grün

### V2.1-01 Engine: hayro als Renderer prüfen
Typ: Task · Aufwand: normal · Kurzname: hayro-pruefen · Abhängig: V1.6-09 · Bezug: umsetzungsplan 2.1

Stand von hayro bei Textextraktion, CID-Fallbacks und Formularen prüfen und entscheiden, ob es PDFium für das Rendern auf dem Desktop ergänzt.

- [ ] Entscheidung mit Messungen im Umsetzungsplan

### V2.1-02 Desktop: Tauri-Hülle mit Kachel-Canvas
Typ: Feature · Aufwand: normal · Kurzname: tauri-huelle · Abhängig: V1.6-09 · Bezug: umsetzungsplan V2.1

`apps/desktop` mit Tauri 2 und Svelte 5, Kacheln aus dem Kern auf einem Canvas, PDFium für Windows und Linux.

- [ ] Testdokument öffnet unter Windows und Linux

### V2.1-03 Desktop: Annotieren mit Maus und Stift
Typ: Feature · Aufwand: normal · Kurzname: desktop-annotieren · Abhängig: V2.1-02 · Bezug: umsetzungsplan V2.1

Alle Annotationsarten, Stift über Windows Ink und Wacom unter Linux.

- [ ] Annotationen sind mit Mac und iPad austauschbar

### V2.1-04 Desktop: Bibliothek und Sync
Typ: Feature · Aufwand: normal · Kurzname: desktop-sync · Abhängig: V2.1-02 · Bezug: umsetzungsplan V2.1

Bibliothek, Sync über Ordner (Nextcloud-Client, Syncthing) und direkt über WebDAV.

- [ ] Gleiche Bibliothek zwischen Windows, Linux und Mac

### V2.1-05 Desktop: Export und Einbetten
Typ: Feature · Aufwand: normal · Kurzname: desktop-export · Abhängig: V2.1-03 · Bezug: umsetzungsplan V2.1

Markdown-Export, Live-Export und Einbetten wie auf dem Mac.

- [ ] Export und Einbetten bestehen dieselben Tests wie auf dem Mac

### V2.1-06 Release: Pakete für Windows und Linux
Typ: Task · Aufwand: normal · Kurzname: desktop-pakete · Abhängig: V2.1-05 · Bezug: umsetzungsplan V2.1

Pakete als MSI, Flatpak und AppImage.

- [ ] Installation auf einem frischen System ohne Zusatzschritte

## V2.2 Desktop vollständig

Lernen, KI, MCP, Formulare, OCR und Updates auf Windows und Linux.

### V2.2-01 Desktop: Lernen und Karteikarten
Typ: Feature · Aufwand: normal · Kurzname: desktop-lernen · Abhängig: V2.1-06 · Bezug: umsetzungsplan V2.2

Lernprojekte, Leinwand, Mindmap und Karteikarten auf dem Desktop.

- [ ] Lerndaten sind mit Apple-Geräten austauschbar

### V2.2-02 Desktop: KI, MCP-Server und Befehl
Typ: Feature · Aufwand: normal · Kurzname: desktop-ki-mcp · Abhängig: V2.1-06 · Bezug: umsetzungsplan V2.2

KI-Anbieter, MCP-Server und Befehl `amiscara-annotate` auf Windows und Linux.

- [ ] MCP-Client verbindet sich unter Windows und Linux

### V2.2-03 Desktop: Formulare und OCR
Typ: Feature · Aufwand: normal · Kurzname: desktop-formulare-ocr · Abhängig: V2.1-06 · Bezug: umsetzungsplan V2.2

Formulare über PDFium, OCR mit Windows.Media.Ocr und Tesseract unter Linux.

- [ ] Gescanntes Korpusdokument ist danach durchsuchbar

### V2.2-04 Release: Updates auf dem Desktop
Typ: Task · Aufwand: normal · Kurzname: desktop-updates · Abhängig: V2.1-06 · Bezug: umsetzungsplan V2.2

Update-Mechanismus für Windows und Linux.

- [ ] Update von einer Vorversion funktioniert auf beiden Systemen

## V3.1 Android

Kotlin-App mit Lesen, Annotieren, Sync, Export und Stift.

### V3.1-01 Android: App mit Compose und Kern über UniFFI
Typ: Feature · Aufwand: normal · Kurzname: android-huelle · Abhängig: V2.2-04 · Bezug: umsetzungsplan V3.1

`apps/android` mit Kotlin und Compose, Kern über UniFFI, PDFium für Android.

- [ ] Testdokument öffnet auf einem Android-Tablet

### V3.1-02 Android: Bibliothek und Sync
Typ: Feature · Aufwand: normal · Kurzname: android-sync · Abhängig: V3.1-01 · Bezug: umsetzungsplan V3.1

Speicherzugriff über das Storage Access Framework, Sync über Ordner und WebDAV.

- [ ] Gleiche Bibliothek zwischen Android und Mac

### V3.1-03 Android: Annotieren mit Stift und Export
Typ: Feature · Aufwand: normal · Kurzname: android-annotieren · Abhängig: V3.1-01 · Bezug: umsetzungsplan V3.1

Alle Annotationsarten, Stift über Jetpack Ink, Markdown-Export.

- [ ] Annotationen sind mit den anderen Plattformen austauschbar

## V3.2 Android vollständig

Lernen, KI, Formulare, OCR und Play Store.

### V3.2-01 Android: Lernen und KI
Typ: Feature · Aufwand: normal · Kurzname: android-lernen-ki · Abhängig: V3.1-03 · Bezug: umsetzungsplan V3.2

Lernprojekte, Karteikarten und KI-Anbieter auf Android.

- [ ] Lerndaten sind mit den anderen Plattformen austauschbar

### V3.2-02 Android: Formulare und OCR
Typ: Feature · Aufwand: normal · Kurzname: android-formulare-ocr · Abhängig: V3.1-03 · Bezug: umsetzungsplan V3.2

Formulare über PDFium, OCR mit ML Kit.

- [ ] Gescanntes Korpusdokument ist danach durchsuchbar

### V3.2-03 Release: Play Store
Typ: Task · Aufwand: normal · Kurzname: play-store · Abhängig: V3.2-01, V3.2-02 · Bezug: umsetzungsplan V3.2

Signierter Build, Store-Eintrag, Datenschutzangaben.

- [ ] App ist im Play Store
