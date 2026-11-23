# Volltextindex

Der Volltextindex findet eine Stelle in allen PDFs einer Bibliothek zugleich. Er liest im Hintergrund den Text jedes PDFs, das auf dem Gerät liegt, führt ihn bei neuen, geänderten und gelöschten Dateien nach und beantwortet eine Suche mit Treffern je Dokument, Seite, Ausschnitt und genauer Stelle. Er liegt im Cache der App (`docs/datenkonzept.md`, Abschnitt 11), nicht in der Bibliothek, und lässt sich jederzeit neu aufbauen.

Suchfeld, Trefferliste, Vorschau und Sprung an die Fundstelle in der App beschreibt `docs/app.md`, Abschnitt „Suche“ (#127).

## Aufbau

- **`annotate-index`:** `TextIndex` hält den Index mit Tantivy in einem Ordner. Die Crate kennt weder Engine noch Dateizugriff: Sie bekommt je Datei die Texte der Seiten und beantwortet Suchen. Je PDF gibt es einen Eintrag für die Datei (Pfad, Größe, Änderungszeit, bei einem Fehler der Grund) und je Seite einen mit ihrem Text. `put` ersetzt alles, was zu einem Pfad gespeichert war, `put_failed` merkt einen Fehler, `remove` löscht, `files` listet, was der Index kennt.
- **`annotate-core`, Modul `index`:** `LibraryIndex` hält den Index auf dem Stand der Bibliothek. Der Thread `annotate-index` gleicht die Dateien ab und liest neue und geänderte PDFs. Gesucht wird im aufrufenden Thread, eine Suche wartet nie auf das Indizieren.
- **`annotate-core`, Modul `session`:** `Document::text_rects(page, start, count)` macht aus den Zeichen eines Treffers Rechtecke, eins je Zeile (ein Zeichen gehört zur laufenden Zeile, wenn es sie senkrecht um mindestens die Hälfte der kleineren Höhe überdeckt und waagrecht höchstens eine Zeichenhöhe daneben liegt; erzeugte Zeichen ohne Box fallen weg). `Session::page_preview(path, page, max_edge_px, hit)` rendert eine Seite ganz wie die Titelseite und gibt mit dem Bild ihre Größe und die Rechtecke des Treffers zurück.
- **`annotate-ffi`:** `AnnotateSession.openIndex(files:dir:)` öffnet den Index mit dem Dateizugriff der Bibliothek (`LibraryFiles`) und einem Cache-Ordner und gibt `AnnotateLibraryIndex` zurück, mit `update(files:)`, `search(query:maxDocuments:)`, `searchDocument(query:path:)` und `status()`. Dazu `AnnotateSession.pagePreview(path:page:maxEdgePx:hit:)` und `AnnotateDocument.textRects(page:start:count:)` mit `PagePreview` und `PageRect`.

Der Ordner gehört dem Index allein. Darin liegt die Datei `schema-version` mit `SCHEMA_VERSION`. Fehlt sie, weicht sie ab oder lässt sich der Index nicht öffnen (auch wenn nur eine Segmentdatei fehlt oder kaputt ist), leert `TextIndex::open` den Ordner und legt den Index neu an; hält ein anderer Schreiber den Ordner oder meldet das Dateisystem einen Fehler, der vorübergehen kann (kein Zugriff, voll), meldet es nur den Fehler. Die Bibliothek wird dann beim nächsten Abgleich neu gelesen. Eine Änderung am Aufbau des Index erhöht `SCHEMA_VERSION`.

## Ablauf

1. Die Hülle öffnet den Index einmal je Bibliothek und reicht nach jedem `refresh` der Bibliothek deren Dateien mit `update` weiter. `update` kehrt sofort zurück; eine Liste, die noch nicht aufgenommen ist, ersetzt die nächste.
2. Der Thread nimmt die neueste Liste. PDF ist jeder Pfad auf `.pdf` (Groß- und Kleinschreibung egal) außerhalb des Begleitordners `Amiscara Annotate/`.
3. Was der Index kennt, aber nicht mehr in der Liste steht, löscht er.
4. Ein lokales PDF liest er, wenn der Index es nicht oder mit anderem Fingerabdruck kennt. Der Fingerabdruck ist `(size, modified)` aus `FileEntry`; `modified` ist die Änderungszeit in Millisekunden seit 1970, `0`, wenn die Hülle sie nicht kennt (dann zählt nur die Größe).
5. Gelesen wird über `LibraryFiles::read_from(path, 0)`, geöffnet aus dem Speicher über einen Render-Worker mit `Priority::Background`, je Seite `page_text`, gespeichert mit `put`, dann geschlossen.
6. Kommt mitten in einer Datei eine neue Liste, liest er die Datei zu Ende und gleicht dann mit der neuen Liste ab.
7. Beim Freigeben (`Drop`) hält der Thread an, sobald die laufende Anfrage fertig ist (Lesen der Datei, Öffnen oder Text einer Seite), und wird beendet.

`status()` liefert `IndexStatus`: `indexed` (aktueller Text im Index), `pending` (noch zu lesen), `failed` (nicht lesbar), `not_downloaded` (nicht auf dem Gerät) und `busy`. Nach dem Neuöffnen zählt er, was der Index kennt, bis die erste Liste kommt.

## Randfälle

| Fall | Verhalten |
|---|---|
| Ausgelagert (`NotDownloaded`, `Downloading`) | zählt als `not_downloaded`, wird nie angefordert; ein älterer Stand im Index bleibt durchsuchbar |
| Zwischen Auflisten und Lesen verschwunden oder Lesefehler | übersprungen, bleibt `pending`, das nächste `update` versucht es erneut |
| Passwort, kaputtes PDF, Fehler der Engine | mit Grund als fehlgeschlagen gemerkt (`failed`), erneut erst bei neuem Fingerabdruck |
| Größer als 256 MiB | wie ein Fehler: Die Datei käme ganz in den Speicher, und der ist auf dem iPad knapp |
| Datei gelöscht | Einträge entfernt, keine Treffer mehr |
| Index kann nicht speichern (Platte voll) | der Abgleich endet, die übrigen Dateien bleiben `pending`, das nächste `update` versucht es erneut |

Eine Suche meldet in `not_searched`, wie viele PDFs sie nicht durchsuchen konnte (`pending + failed` und ausgelagerte PDFs ohne älteren Text im Index), damit die Trefferliste das anzeigen und das Laden anbieten kann (`docs/datenkonzept.md`, Abschnitt 11).

## Suchregeln

- Groß- und Kleinschreibung und Umlaute zählen nicht: „Schatzer“ findet „Schätzer“, „uberanpassung“ findet „Überanpassung“.
- Jedes Wort der Anfrage zählt als Wortanfang: „Konfidenz“ findet „Konfidenzintervall“, „intervall“ findet es nicht.
- Alle Wörter müssen auf derselben Seite stehen.
- Wörter ab 40 Bytes (UTF-8) nimmt der Index nicht auf: Sie sind nicht auffindbar, auch nicht über ihren Anfang. Eine Anfrage mit einem solchen Wort findet nichts, ebenso eine leere (auch nur Satzzeichen).

Text und Anfrage zerlegt derselbe Analysator `aa_text`: Wörter aus Buchstaben und Ziffern, Wörter ab 40 Bytes (UTF-8, vor dem Falten) fallen weg, Kleinschreibung, Umlaute und Akzente auf ASCII gefaltet. Je Wort der Anfrage sucht ein `FuzzyTermQuery` mit Abstand 0 als Präfix, alle verknüpft mit „muss“.

## Treffer

- `search(query, max_documents)` sucht alle Seiten der Bibliothek. Dokumente mit mehr Trefferseiten stehen vorn, bei Gleichstand nach Pfad. Je Dokument kommen die Zahl der Trefferseiten und die ersten drei Trefferseiten aufsteigend, dazu die Gesamtzahl der Dokumente und Seiten mit Treffer, auch über `max_documents` hinaus.
- `search_document(query, path)` liefert alle Trefferseiten eines Dokuments aufsteigend, für das Weiterblättern im Dokument.
- `PageHit` trägt `page`, `char_start` und `char_count` des ersten Treffers der Seite: das ganze Wort, das mit einem Wort der Anfrage beginnt, in Zeichen (Unicode-Skalarwerte) von `PageText::chars` der Engine. Damit springt die App an die Stelle und holt die Rechtecke über die Zeichenboxen.
- `snippet` ist der Text um den ersten Treffer: bis zu 60 Zeichen davor und 100 danach, an Leerzeichen gekürzt, `…` an gekürzten Enden, Zeilenumbrüche und andere Steuerzeichen als Leerzeichen. `highlights` sind alle Treffer im Ausschnitt als Zeichenbereiche des Ausschnitts. Der Ausschnitt entsteht selbst, weil Tantivy für Präfixsuchen keine Terme an den Ausschnittgenerator gibt.

## Messtest

`crates/annotate-index/tests/bench.rs` baut einen Index aus 500 erzeugten Dokumenten mit je 30 Seiten zu rund 2000 Zeichen (fester Wortschatz mit Umlauten, feste Zufallsfolge) und misst 20 Anfragen mit `search(q, 100)`: häufige und seltene Wörter, Wortanfänge, zwei Wörter, Umlaute ohne Umlaut. Die längste muss unter 200 ms bleiben. Er läuft nur mit `--ignored` und im Release-Build, als Schritt „Index-Messtest“ von `scripts/check.sh`:

```bash
cargo test -p annotate-index --release --test bench --locked -- --ignored --nocapture
```

Der Aufbau des Index dauert dabei rund eine Minute, weil jede Datei einzeln gespeichert wird wie in der App. Auf einem Mac mit Apple Silicon liegt die längste Suche bei rund 30 bis 90 ms, die meisten unter 10 ms.

## Übergang bis #113

Die Sitzung ruft die Engine bis #113 noch direkt auf. Der Index liest deshalb über einen eigenen `RenderWorker` mit einem zweiten `PdfiumEngine`, den die Sitzung mit dem ersten `open_index` startet und für alle Indizes teilt (ohne Kachel-Cache). Beide Engines nutzen dieselbe Bindung an PDFium, die Aufrufe serialisiert. Eine Kachel kann deshalb um die Textauslese einer Seite warten. Mit #113 läuft die Sitzung über einen Render-Worker, und der Index teilt ihn; dann überholt jede sichtbare Kachel das Indizieren.
