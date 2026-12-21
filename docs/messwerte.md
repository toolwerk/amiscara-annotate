# Messwerte

Die Zielwerte aus dem [Umsetzungsplan, Abschnitt 7](umsetzungsplan.md) werden je Release
gemessen (#52). Auf dem Mac misst `scripts/bench.sh` selbsttätig, auf dem iPad wird nach der
Anleitung unten von Hand gemessen. Unten steht je Release ein Abschnitt, der neueste oben.

## Mac: `scripts/bench.sh`

```sh
scripts/bench.sh            # messen und als Tabelle zeigen
scripts/bench.sh --bericht  # dazu einen neuen Abschnitt oben in diese Datei schreiben
```

Voraussetzungen wie für `scripts/check.sh` (Xcode, xcodegen, PDFium, Testkorpus aus
`scripts/fetch-corpus.sh`). Das Skript läuft nicht in `scripts/check.sh`, weil Zeiten auf
einem beschäftigten Mac schwanken und die Messläufe die App steuern. Ein Wert über dem Ziel
steht als „über Ziel“ in der Tabelle und lässt Exit 0; eine Messung ohne Wert gibt Exit 1
mit ihrem Namen, und `--bericht` schreibt dann keinen Abschnitt. Es gehört mit `--bericht` zur Vorbereitung jedes Releases ([`release.md`](release.md)):
`scripts/release.sh` verlangt hier einen Abschnitt der Version, startet die Messung aber nicht
selbst, weil der Bericht erst eingecheckt sein muss.

Gemessen wird die **Messfassung „Amiscara Annotate Bench“**: die Konfiguration `Bench` aus
`apps/AmiscaraAnnotate/project.yml` (Release mit der Kennung
`net.staude.amiscara.annotate.bench`; `BENCH` gibt ihr auch eigene Ordner für Bibliotheken,
Gerät, Index und Titelseiten, `AppFolders` in `Library/ThumbnailCache.swift`). Eine
installierte App und ihre Bibliotheken bleiben unberührt: Das Skript prüft vor dem ersten
Start die Kennung des gebauten Programms, löscht vor und nach dem Lauf nur Datenordner,
Caches, Einstellungen und gespeicherte Fenster der Messfassung, verweigert jede andere
Kennung, meldet die Messfassung danach bei Launch Services ab und löscht das gebaute
Programm (Links und PDFs gehen weiter an die installierte App) und endet mit Exit 1 ohne Bericht, wenn sich Datenordner, Cache oder
Einstellungen der normalen App während des Laufs geändert haben. Nur die Messfassung kennt
das Startargument `-benchLibrary <ordner>`, das den Ordner als Bibliothek einträgt
(`App/BenchLaunch.swift`).

Vorher die installierte App beenden: Sie schreibt sonst selbst in ihre Daten, und das Skript
bricht ab. Beim ersten Lauf fragt macOS, ob das Testprogramm die App steuern darf: erlauben. Während des
Laufs (rund 10 Minuten) Maus und Tastatur ruhen lassen, die Messläufe klicken und scrollen
selbst.

| Messung | Weg auf dem Mac |
|---|---|
| Kaltstart bis Bibliothek sichtbar | `test1ColdStart` (fünf Starts, dazu `XCTApplicationLaunchMetric`), Wert aus dem Protokoll: „Bibliothek sichtbar nach N ms“ (Median der fünf Messstarts, ohne den Vorstart, der die Bibliothek einträgt, und ohne Aufwärmlauf) |
| Dokument öffnen bis erste Seite scharf | `test2Open`: `iso32000.pdf`, `scan_cu31924028972333.pdf`, `usgs_sf_north.pdf`, `columns/tracemonkey.pdf`, `f1040.pdf` je dreimal, Wert aus den ersten 15 Einträgen „Erste Seite scharf nach N ms“ (Median, dazu das Maximum; weniger als 15 gelten als kein Wert) |
| Blättern ohne leere Kachel | `test3Scroll` in `iso32000.pdf`: „Blättern: N von M Bildern mit leerer Kachel“, dazu Bildrate und Ruckeln aus `XCTOSSignpostMetric.scrollingAndDecelerationMetric`, wenn macOS sie liefert |
| Stiftlatenz | nur iPad, von Hand |
| Markierung bis Eintrag im Log | `scripts/ffi-smoke.sh` (50 Markierungen, Median) |
| Änderung eines anderen Geräts sichtbar | `bench_other_device_visible` in `crates/annotate-core/src/markups/tests.rs` (Release, 20 Markierungen über einen echten Ordner, Median) plus 300 ms, die der Beobachter des Ordners wartet (`FolderWatcher.latency`) |
| Suche in 500 PDFs | Index-Messtest `crates/annotate-index/tests/bench.rs` (längste von 20 Suchen; bleibt auch in `scripts/check.sh`) |
| Speicher beim großen Plan | `test4LargePlanMemory`: `usgs_sf_north.pdf` auf 400 %, darin scrollen, höchster Wert „Memory Peak Physical“ der drei Durchgänge aus `XCTMemoryMetric`; auf dem Mac nur ein Anhaltspunkt, das Ziel gilt für das iPad |

Die Messläufe stehen in `apps/AmiscaraAnnotate/Tests/AmiscaraAnnotateBenchTests/BenchTests.swift`
(Schema `AmiscaraAnnotateBench`, in der Reihenfolge der Nummern); ein Wert zählt nur, wenn
sein Messlauf bestanden hat. Die Bibliothek mit 500 PDFs legt das Skript mit
`scripts/make-test-library.sh` unter `target/bench/bibliothek` an. Protokoll der App und
Ausgabe von `xcodebuild` bleiben in `target/bench/` (`app.log`, `xcodebuild.log`).

### Einträge im Protokoll

Die App schreibt drei Einträge (Subsystem `net.staude.amiscara.annotate`, Stufe Info), in
jeder Fassung, damit auch das iPad messbar ist; am Verhalten ändern sie nichts:

- Kategorie `startup`: „Bibliothek sichtbar nach N ms“, ab dem Start des Prozesses (laut
  Kern) bis die Bibliotheksansicht zum ersten Mal erscheint, einmal je Prozess.
- Kategorie `reading`: „Erste Seite scharf nach N ms“, ab dem Beginn des Öffnens bis die
  Kachelansicht für die erste sichtbare Seite alle sichtbaren Kacheln in der Skala des Zooms
  hat.
- Kategorie `tiles`: „Blättern: N von M Bildern mit leerer Kachel“, beim Wechsel des
  Dokuments und wenn die Ansicht geht (Tab schließen). Gezählt wird jede Bewegung des
  Ausschnitts, sobald die erste Seite scharf ist (das Öffnen misst der Eintrag davor); leer ist ein Bild, in dem eine sichtbare Seite weder ihre Vorschau noch
  Kacheln der vorigen Skala noch alle sichtbaren Kacheln zeigt.

## iPad: von Hand

Auf einem iPad Pro mit der Testbibliothek (`scripts/make-test-library.sh`, per iCloud Drive
oder Dateien-App ganz geladen) und der Messfassung: in Xcode das Schema
`AmiscaraAnnotateBench` auf dem iPad ausführen (Konfiguration `Bench`, eigene Kennung). Die
installierte App und ihre Bibliotheken bleiben so unberührt; ein normaler Build aus Xcode
würde sie ersetzen. In der Messfassung die Testbibliothek mit „Bibliothek wählen“ hinzufügen.

1. Konsole.app auf dem Mac öffnen, das iPad wählen, Suche `subsystem:net.staude.amiscara.annotate`,
   Menü „Aktion“ › „Info-Meldungen einschließen“.
2. **Kaltstart:** App beenden (aus dem App-Umschalter wischen), starten, „Bibliothek sichtbar
   nach N ms“ ablesen; fünfmal, Median eintragen.
3. **Öffnen:** die fünf Dokumente aus der Tabelle oben je dreimal öffnen und schließen,
   „Erste Seite scharf nach N ms“ ablesen, Median und Maximum eintragen.
4. **Blättern:** `iso32000.pdf` öffnen, eine Minute in normalem Tempo wischen, Tab schließen,
   „Blättern: N von M Bildern mit leerer Kachel“ eintragen.
5. **Markierung bis Eintrag im Log:** zehn Wörter markieren, „Markierung im Log nach N ms“
   (Kategorie `markups`) ablesen, Median eintragen.
6. **Änderung eines anderen Geräts:** auf dem Mac in einem Dokument der Bibliothek markieren,
   auf dem iPad die Zeile „Abgleich …: 1 Änderungen, N ms nach …“ (Kategorie `library`)
   ablesen; der Wert gilt ab der Meldung des Systems, dass die Datei da ist.
7. **Suche:** Die Zeit misst der Index-Messtest im Kern, die App schreibt sie nicht ins
   Protokoll. Auf dem iPad in der Bibliothek ein seltenes und ein häufiges Wort suchen und
   prüfen, dass die Treffer ohne spürbare Wartezeit erscheinen; sonst „über Ziel“ vermerken.
8. **Speicher:** die Messfassung aus Xcode starten, `usgs_sf_north.pdf` öffnen, auf 400 % zoomen und
   scrollen; den höchsten Wert der Speicheranzeige im Debug-Navigator eintragen (Ziel unter
   600 MB, ohne erweitertes Speicherlimit).
9. **Stiftlatenz:** mit der Zeitlupe nach [`spikes/stift/README.md`](../spikes/stift/README.md)
   messen, App gegen die reine PencilKit-Fläche des Spikes, Unterschied eintragen.

Die Werte kommen in die Spalte „iPad“ des Abschnitts des Releases, der Status in die Spalte
„Status“, wenn das iPad schlechter liegt als der Mac.

## Berichte

<!-- bench.sh: neue Berichte unter dieser Zeile -->
