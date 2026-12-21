# PDF-Engine

Die Crate `annotate-engine` kapselt die PDF-Engine. Das Trait `PdfEngine` tauscht nur eigene Daten aus (Seitengröße, Kachel als RGBA-Bytes, Text mit Zeichenboxen, Suchtreffer), `PdfiumEngine` setzt es mit PDFium um. Keine andere Crate kennt PDFium. `image_rects` liefert die Bildflächen einer Seite in Punkten der angezeigten Seite, auch Bilder in Form-XObjects (über deren Matrix in den Raum der Seite gebracht), auf die Seite beschnitten und höchstens 1024 auf der Seite; der Nachtmodus spart sie aus (`docs/app.md`, Abschnitt „Darstellung“).

`page_text` liefert alle Zeichen einer Seite mit ihren Boxen in Punkten der angezeigten Seite und dazu `frame` (`PageFrame`): die Ecke unten links und die Größe des sichtbaren Ausschnitts (Crop-Box, auf die Media-Box beschnitten, auch geerbt) im PDF ohne Drehung und die Drehung der Seite (0, 90, 180 oder 270 Grad im Uhrzeigersinn). `PageFrame::to_display` rechnet einen Punkt des PDFs in die angezeigte Seite um, `to_pdf` zurück; die Engine nutzt dieselbe Rechnung für alle Boxen. Damit rechnet `annotate-anchor` die Vierecke eines Ankers in PDF-Punkte ohne Seitendrehung zurück (`docs/anker.md`). `PDFIUM_VERSION` nennt die PDFium-Version des Workspaces (`chromium/8165`), wie sie ein Anker in `engine` trägt; ein Test vergleicht sie mit der Zeile `tag` in `vendor/pdfium.lock`, beide ändern sich zusammen.

`outline` liefert die Gliederung des PDFs (die „Lesezeichen“) flach in Lesereihenfolge: Tiefe zuerst, ein Kind direkt nach seinem Eltern, `level` 0 für die obersten Einträge (UniFFI kennt keine rekursiven Records, den Baum baut die App). Jeder Eintrag hat Titel (fehlt er, leer) und ein Ziel `OutlineTarget { page, top }` oder keins. Das Ziel kommt aus dem Ziel des Eintrags, sonst aus einer Aktion „Gehe zu“ im selben Dokument; eine Seite außerhalb des Dokuments oder ein anderes Ziel ergibt keins. `top` ist die Oberkante in Punkten der angezeigten Seite, auf die Seite begrenzt, aus `/XYZ` mit Oberkante, `/FitH` und `/FitBH` (deren Oberkante 0 gilt als keine, weil PDFium `null` so meldet); bei anderen Zielen und auf Seiten, die um 90 oder 270 Grad gedreht sind (dort nennt das y des PDFs keine Oberkante), ist es `None`, die App springt dann an den Seitenanfang. Ab 10 000 Einträgen oder Tiefe 64 bricht das Lesen ohne Fehler ab, damit eine kaputte oder zyklische Gliederung nicht hängt. Der Render-Worker bietet sie über `call` an (Abschnitt „Render-Worker“).

`page_links` liefert die Links einer Seite in ihrer Reihenfolge, höchstens 1024 je Seite: die Fläche zum Klicken in Punkten der angezeigten Seite, auf die Seite beschnitten (leere fallen weg), und das Ziel (`LinkTarget`). Es entscheidet zuerst die Aktion des Links: `/GoTo` führt an eine Stelle im Dokument, `/URI` an eine Adresse (leere und solche über 8 KiB fallen weg), jede andere Aktion (andere Dateien mit `/GoToR`, Programme mit `/Launch`, Skripte) fällt weg, auch wenn PDFium dazu ein Ziel meldet. Ohne Aktion gilt `/Dest`, auch ein benanntes Ziel. Eine Zielseite ab der Seitenzahl fällt weg. Die Stelle (`LinkTarget::Page`) ist die Seite und der Punkt oben links der Ansicht, in Punkten der angezeigten Zielseite und auf sie begrenzt: `/XYZ` gibt x und y, `/FitH` und `/FitBH` nur y, `/FitV` und `/FitBV` nur x, `/FitR` die Ecke oben links des angezeigten Rechtecks (auf einer gedrehten Seite eine andere Ecke des Rechtecks im PDF), alles andere (und ein unlesbares Ziel) keins. Ziel und Ansicht liest die Engine für Links und Gliederung mit derselben Funktion (`/FitH 0` gilt auch hier als keine Oberkante). Eine Achse ohne Wert bleibt `None`, die Ansicht behält sie dann. Aufrecht und auf dem Kopf gibt x des PDFs die linke Kante und y die obere, um 90 oder 270 Grad gedreht umgekehrt. Den Zoom eines Ziels nimmt die Engine nie mit, der eingestellte bleibt. Jede Zielseite lädt sie je Aufruf einmal, um ihre Lage zu lesen. Welche Adressen die App öffnen darf (`http`, `https`, `mailto`), entscheidet `annotate_core::Document::link_at`.

`page_annotations` liefert die Annotationen einer Seite in der Reihenfolge von `/Annots`, höchstens 4096, alle Arten (auch Links, Formularfelder und Pop-ups), Lagen in PDF-Punkten ohne Seitendrehung (`PdfAnnotation`): Stelle in `/Annots` (`index`), Art (`AnnotationSubtype` aus `/Subtype`, sonst `Other`), `/NM`, `/Contents`, `/T`, `/M` wie geschrieben, ob das PDF sie versteckt (`Hidden` oder `NoView`), `/Rect`, Farbe, Deckkraft (`/CA`), Linienbreite, Schriftgröße und Textfarbe aus `/DA`, Vierecke (`/QuadPoints`), Striche (`/InkList`), Linie (`/L`) und Eckpunkte (`/Vertices`). PDFium liest `/C` nicht, wenn die Annotation eine Darstellung hat; dann gilt die erste Farbe, die ihre Darstellung setzt (Füllung bei Hervorheben, Notiz, Textfeld und Einfügezeichen, sonst Strich), ebenso die erste Linienbreite (`w`), sonst die Breite aus `/Border`. `/BS /W` und Linienenden (`/LE`) liest PDFium nicht. Je Annotation höchstens 1000 Vierecke, 1000 Striche und 10.000 Punkte je Strich, je Seite höchstens 10.000 Vierecke, 100.000 Punkte und 4 MiB Darstellung; der Rest fällt weg. `hide_annotations(doc, seite, stellen)` setzt `Hidden` an diesen Stellen nur im Speicher: Die Datei wird nie geschrieben, das nächste Öffnen zeigt sie wieder. Das Flag hält auch über neu geladene Seiten (Test `hidden_annotations_stay_hidden_in_memory`). Weil PDFium beim ersten Zeichnen einer Seite Annotationen ohne Darstellung eine erzeugt und dabei `/Rect` (eine Notiz auf ihr Symbol) und die gemeldete Farbe ändert, liest die Engine die Annotationen einer Seite vor ihrer ersten Kachel und gibt danach diese Fassung zurück; so liest dieselbe Datei immer gleich. Je Dokument hält sie höchstens 64 MiB (`PdfAnnotation::weight`); eine Seite darüber liest sie bei jedem Aufruf neu, nach ihrer ersten Kachel mit dem, was das Zeichnen geändert hat, und vor jeder Kachel nur einmal. Texte liest sie je Seite höchstens 1 MiB. Ohne `/C` meldet sie keine Farbe statt des Schwarz, das PDFium dann nennt. Eine so ausgeblendete Annotation meldet `page_annotations` weiter als nicht versteckt. Beides liest das Modul `raw` über PDFium direkt (Begründung dort), der Testkorpus prüft die Arten je Seite (Prüfung `annots` in `tests/corpus/expected.txt`), `tests/fixtures/annots.pdf` alle Felder.

`file_id` liefert den ersten Teil der PDF-Dokument-ID (`/ID` im Trailer) als Bytes, `info_text(doc, key)` den Text unter einem Schlüssel des Info-Wörterbuchs (die App liest dort ihre eingebettete Kennung `/AmiscaraDocID`); fehlt der Eintrag oder ist er leer, kommt `None`, ebenso für Werte über 64 KiB. Beide braucht das Erkennen von Dokumenten (Datenkonzept, Abschnitt 4, `docs/store.md`, Abschnitt „Dokumente“). Das Trait gibt für beide `None` vor, damit eine Engine ohne sie trotzdem passt; der Render-Worker bietet sie mit Vorrang an (`file_id`, `info_text`). `pdfium-render` umhüllt die beiden PDFium-Aufrufe nicht, ihre rohen Bindungen sind `unsafe fn`. Deshalb ist das Modul `raw` der Engine die einzige Stelle des Workspaces mit unsicherem Code: Die Crate senkt `unsafe_code` von `forbid` auf `deny`, nur `raw` erlaubt ihn, mit Begründung oben im Modul und `SAFETY` an jedem Block. Getestet mit `tests/fixtures/ids.pdf` (`/ID` mit Null-Byte, `/AmiscaraDocID`, Titel als UTF-16) und `plain.pdf` (beides fehlt).

`copy_allowed` sagt, ob das PDF das Kopieren von Text erlaubt: Bit 5 (`0x10`) der Rechte aus `/P`, gelesen mit `FPDF_GetDocPermissions` im Modul `raw`. Ohne Verschlüsselung meldet PDFium alle Rechte, ebenso nach dem Öffnen mit dem Besitzerpasswort. `pdfium-render` bietet `can_extract_text_and_graphics`, prüft aber bei Sicherheitsverfahren ab Revision 3 Bit 10 (Auszug für Barrierefreiheit), das die meisten gesperrten PDFs weiter erlauben; deshalb liest die Engine das Bit selbst. Das Trait gibt `true` vor. Der Kern lässt damit Zitate aus jedem Export weg (`docs/export.md`, Abschnitt „Rechte des PDFs“), und die App sperrt „Kopieren“ für Text aus dem PDF (`docs/app.md`, Abschnitt „Markieren“, #284); `Document::may_copy` wertet dabei ein nicht lesbares Recht als Verbot. Getestet mit `plain.pdf`, `aes256.pdf` und `rc4-128.pdf` (erlaubt), `owner-only.pdf` und `annots-locked.pdf` (verboten, Letztere mit erlaubtem Bit 10), `annots-locked.pdf` und `copy-locked.pdf` mit Besitzerpasswort (erlaubt) und `copy-locked.pdf` mit Benutzerpasswort (verboten).

`open_file` und `open_bytes` melden `FileNotFound`, `InvalidPdf` oder `Password` aus dem letzten Fehler von PDFium. Den gibt es nur einmal je Prozess, und `pdfium-render` liest ihn in einem eigenen Aufruf nach dem gescheiterten Laden. Deshalb lädt `PdfiumEngine` Dokumente unter einer Sperre für alle Engines des Prozesses (`LOAD`), damit zwei Engines, deren Öffnen zur selben Zeit scheitert, nicht den Grund der anderen bekommen (`open_errors_do_not_mix_across_threads`).

## Render-Worker

PDFium verträgt keine gleichzeitigen Aufrufe, die App fragt aber aus vielen Stellen gleichzeitig Kacheln, Miniaturen und Text an. `RenderWorker` (Modul `annotate_engine::worker`) nimmt deshalb alle Anfragen entgegen und führt jeden Engine-Aufruf auf einem eigenen Thread `annotate-render` aus, einen nach dem anderen.

- **Start:** `RenderWorker::start(factory, config)` startet den Thread und legt die Engine dort mit `factory` an, sie wechselt nie den Thread. `start` kehrt zurück, sobald die Engine steht. Scheitert die Factory oder bricht sie mit einer Panik ab, liefert `start` den Fehler, und es bleibt kein Thread übrig.
- **Dokumente:** Der Worker vergibt eigene Kennungen (`WorkerDocument`), die nie wiederverwendet werden. Die Zuordnung zu den Dokumenten der Engine lebt nur im Worker-Thread.
- **Anfragen:** Jede Methode liefert sofort ein `Ticket<T>`: `wait()` wartet auf das Ergebnis, `wait_timeout(dauer)` wartet höchstens so lange, `cancel()` bricht ab. Das Ergebnis lässt sich einmal abholen. `Ticket::canceller()` gibt einen `Canceller`, der die Anfrage aus einem anderen Thread abbricht, auch während dort `wait()` blockiert; das braucht die Swift-Anbindung (`AnnotateTileJob`).
- **Beliebige Aufrufe:** `call(doc, vorrang, f)` führt `f` mit der Engine und deren Kennung des Dokuments im Worker-Thread aus, für Aufrufe ohne eigene Methode (Gliederung, Links, Bildboxen, Annotationen des PDFs, eine ganze Seite außerhalb des Rasters). Es gelten dieselben Regeln wie für jede Anfrage: abgebrochen und wartend kein Aufruf, unbekanntes Dokument `UnknownDocument`, Panik `EnginePanicked`, `close` bricht wartende ab; in den Kachel-Cache kommt nichts.
- **Annotationen ausblenden:** `hide_annotations(doc, seite, positionen, vorrang)` blendet sie in der Engine aus und entfernt danach im Worker-Thread die gemerkten Kacheln der Seite, die sie noch zeigen; scheitert das Ausblenden, bleibt der Cache.

### Vorrang

Drei Stufen, die höhere überholt wartende niedrigere, innerhalb einer Stufe gilt die Reihenfolge des Eingangs:

| Stufe | Wofür |
|---|---|
| `Visible` | sichtbare Kacheln, Öffnen, Seitenzahl und Seitengröße |
| `Thumbnail` | Miniaturen, in der App auch Vorschauen und Kacheln im Vorlauf und in den Nachbarzeilen |
| `Background` | Text für Index und Verankerung, Suche (Standard) |

Kacheln, Text und Suche nehmen die Stufe als Argument, `Priority::default()` ist `Background`. Öffnen und Seitenzahl laufen mit `Visible`, `open_file_with`, `open_bytes_with`, `page_count_with` und `page_size_with` nehmen die Stufe als Argument (die Titelseiten der Bibliothek öffnen und messen mit `Thumbnail`): Der Volltextindex öffnet seine Dokumente mit `Background`, damit sie nie ein Dokument auf dem Bildschirm aufhalten (`docs/index.md`). Schließen (`close`) läuft vor allen wartenden Anfragen; wartende Anfragen des Dokuments enden mit `Cancelled`, seine Kacheln verlassen den Cache.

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
- Die Seitengröße fragt der Worker je Dokument und Seite nur einmal bei der Engine ab und merkt sie im Worker-Thread, auch für `page_size`; ein Fehler wird nicht gemerkt, `close` vergisst die Größen des Dokuments.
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
