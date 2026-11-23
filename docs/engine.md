# PDF-Engine

Die Crate `annotate-engine` kapselt die PDF-Engine. Das Trait `PdfEngine` tauscht nur eigene Daten aus (Seitengröße, Kachel als RGBA-Bytes, Text mit Zeichenboxen, Suchtreffer), `PdfiumEngine` setzt es mit PDFium um. Keine andere Crate kennt PDFium. `image_rects` liefert die Bildflächen einer Seite in Punkten der angezeigten Seite, auch Bilder in Form-XObjects (über deren Matrix in den Raum der Seite gebracht), auf die Seite beschnitten und höchstens 1024 auf der Seite; der Nachtmodus spart sie aus (`docs/app.md`, Abschnitt „Darstellung“).

`outline` liefert die Gliederung des PDFs (die „Lesezeichen“) flach in Lesereihenfolge: Tiefe zuerst, ein Kind direkt nach seinem Eltern, `level` 0 für die obersten Einträge (UniFFI kennt keine rekursiven Records, den Baum baut die App). Jeder Eintrag hat Titel (fehlt er, leer) und ein Ziel `OutlineTarget { page, top }` oder keins. Das Ziel kommt aus dem Ziel des Eintrags, sonst aus einer Aktion „Gehe zu“ im selben Dokument; eine Seite außerhalb des Dokuments oder ein anderes Ziel ergibt keins. `top` ist die Oberkante in Punkten der angezeigten Seite, auf die Seite begrenzt, aus `/XYZ` mit Oberkante, `/FitH` und `/FitBH` (deren Oberkante 0 gilt als keine, weil PDFium `null` so meldet); bei anderen Zielen und auf Seiten, die um 90 oder 270 Grad gedreht sind (dort nennt das y des PDFs keine Oberkante), ist es `None`, die App springt dann an den Seitenanfang. Ab 10 000 Einträgen oder Tiefe 64 bricht das Lesen ohne Fehler ab, damit eine kaputte oder zyklische Gliederung nicht hängt. Der Render-Worker bietet sie noch nicht an (#113).

## Render-Worker

PDFium verträgt keine gleichzeitigen Aufrufe, die App fragt aber aus vielen Stellen gleichzeitig Kacheln, Miniaturen und Text an. `RenderWorker` (Modul `annotate_engine::worker`) nimmt deshalb alle Anfragen entgegen und führt jeden Engine-Aufruf auf einem eigenen Thread `annotate-render` aus, einen nach dem anderen.

- **Start:** `RenderWorker::start(factory, config)` startet den Thread und legt die Engine dort mit `factory` an, sie wechselt nie den Thread. `start` kehrt zurück, sobald die Engine steht. Scheitert die Factory oder bricht sie mit einer Panik ab, liefert `start` den Fehler, und es bleibt kein Thread übrig.
- **Dokumente:** Der Worker vergibt eigene Kennungen (`WorkerDocument`), die nie wiederverwendet werden. Die Zuordnung zu den Dokumenten der Engine lebt nur im Worker-Thread.
- **Anfragen:** Jede Methode liefert sofort ein `Ticket<T>`: `wait()` wartet auf das Ergebnis, `wait_timeout(dauer)` wartet höchstens so lange, `cancel()` bricht ab. Das Ergebnis lässt sich einmal abholen.

### Vorrang

Drei Stufen, die höhere überholt wartende niedrigere, innerhalb einer Stufe gilt die Reihenfolge des Eingangs:

| Stufe | Wofür |
|---|---|
| `Visible` | sichtbare Kacheln, Öffnen, Seitenzahl und Seitengröße |
| `Thumbnail` | Miniaturen |
| `Background` | Text für Index und Verankerung, Suche (Standard) |

Kacheln, Text und Suche nehmen die Stufe als Argument, `Priority::default()` ist `Background`. Schließen (`close`) läuft vor allen wartenden Anfragen; wartende Anfragen des Dokuments enden mit `Cancelled`, seine Kacheln verlassen den Cache.

### Abbruch

Eine abgebrochene Anfrage liefert nie ein Ergebnis, nur `JobError::Cancelled`. Abbrechen heißt `Ticket::cancel()` oder das Ticket fallen lassen, bevor das Ergebnis abgeholt ist.

- Wartet die Anfrage noch, ruft der Worker die Engine für sie nicht auf.
- Läuft sie schon, verwirft der Worker das Ergebnis. Eine so gerenderte Kachel kommt trotzdem in den Cache, weil sie beim Zurückscrollen gleich wieder gebraucht wird.
- Schließen läuft auch dann, wenn sein Ticket fallen gelassen wird; nur das Ergebnis entfällt.
- Ein Dokument, das für ein abgebrochenes Öffnen geöffnet wurde, schließt der Worker wieder, weil niemand seine Kennung kennt.
- Nach `close` kommen keine Kacheln des Dokuments mehr in den Cache, auch nicht von einer Kachel, die gerade noch gerendert wird.

### Kacheln

Seiten werden in quadratischen Kacheln von 512 Pixeln gerendert (`TILE_SIZE`). Eine Kachel adressiert `TileCoord { doc, page, scale, col, row }`, die Skala in Pixeln je Punkt.

- Seite in Pixeln: `round(Punkte * Skala)` wie in der Engine, Spalten und Zeilen: `ceil(Pixel / 512)`, Kacheln in der letzten Spalte und Zeile sind kleiner. `TileGrid::new(seitengröße, skala)` berechnet das Raster.
- Die Skala wird auf Tausendstel gerundet, mit dieser Skala gerendert und im Cache-Schlüssel geführt (`TileKey`).
- Eine Skala, die nicht endlich oder nicht positiv ist oder auf 0 rundet, und Spalte oder Zeile außerhalb des Rasters enden mit `JobError::InvalidRequest`. Was die Engine selbst ablehnt, etwa eine Seite außerhalb des Dokuments oder eine Skala über 64 bei PDFium, endet mit `JobError::Engine`.

### Kachel-Cache

Gerenderte Kacheln bleiben im Arbeitsspeicher, bis die Grenze `WorkerConfig::cache_bytes` erreicht ist; dann gehen die am längsten nicht benutzten zuerst. Die Grenze zählt die Pixel-Bytes der Kacheln.

- Standard 256 MiB (`DEFAULT_CACHE_BYTES`), beim Start einstellbar, `0` schaltet den Cache ab.
- Eine Kachel größer als die Grenze wird nicht gespeichert.
- Ein Treffer wird im aufrufenden Thread beantwortet, ohne Auftrag an den Worker. `cache_usage()` zeigt Zahl und Bytes der Kacheln.
- Einen Cache auf der Platte gibt es noch nicht.

### Fehler und Stopp

`JobError` kennt `Cancelled`, `Stopped`, `UnknownDocument`, `InvalidRequest`, `Engine` (Fehler der Engine) und `EnginePanicked`.

- Eine Panik in einem Engine-Aufruf endet als `EnginePanicked`, der Worker läuft weiter. Ein Absturz in PDFium selbst bleibt ein Absturz.
- `shutdown()` oder das Fallenlassen des Workers: wartende Anfragen enden mit `Stopped`, die laufende endet normal, der Thread wird gejoint. Spätere Anfragen liefern sofort `Stopped`.
