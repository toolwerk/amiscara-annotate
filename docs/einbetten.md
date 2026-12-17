# Einbetten

Das Crate `annotate-pdfwrite` schreibt Annotationen der App als PDF-Annotationen mit eigenem Erscheinungsbild in ein PDF, damit andere Programme sie so zeigen wie die App (Datenkonzept, Abschnitte 5.3 und 5.4; Umsetzungsplan, Abschnitt 2.1). Das Crate kennt weder Engine noch Modell noch Store; der Kern sammelt die Annotationen eines Dokuments und ruft es auf (`LibraryMarkups::embed_copy` in `crates/annotate-core/src/markups/embed.rs`).

Bis #47 schreibt die App nur in eine Kopie, nie ins Original: Ein zweites Einbetten ins Original erzeugte sonst doppelte Annotationen, weil das Ersetzen nach `/NM` erst mit #47 kommt. Den Knopf in der App bringen #47 und #48; über die FFI ist das Einbetten noch nicht erreichbar.

## API

- `append_annotations(pdf, items) -> Result<Vec<u8>, WriteError>` in `annotate-pdfwrite`: die Bytes von `pdf` unverändert, danach ein inkrementelles Update mit den neuen Annotationen, ihren Erscheinungsbildern, den geänderten Seiten, einem Querverweisteil und einem Trailer (mit `lopdf`). `/Annots` einer Seite darf direkt in der Seite stehen, als Verweis oder fehlen. Eine leere Liste gibt `pdf` unverändert zurück. Fehler: `Parse` (lopdf kann die Datei nicht lesen), `Encrypted`, `PageMissing` (geprüft, bevor etwas gebaut wird), `Save`; ein Teilergebnis gibt es nie.
- `EmbedAnnotation`: Seite ab 0, `nm`, Autor, Änderungszeit (`yyyy-mm-ddThh:mm:ssZ`), Farbe, Deckkraft, Notiz in Markdown (beim Textfeld sein Text), Betreff und die Art mit ihrer Lage in PDF-Punkten der ungedrehten Seite (`EmbedShape`: Markierung mit Vierecken, Notiz, Textfeld, Rechteck oder Ellipse, Linie oder Pfeil, Freihand mit Strichen und Stiftart).
- `LibraryMarkups::embed_copy(handle, document, source, target) -> Result<Embedded, MarkupError>`: schreibt eine Kopie von `source` nach `target` mit allen Markierungen, die `LibraryMarkups::markups` zeigt. Die Kopie entsteht über eine temporäre Datei neben `target` und wird dann umbenannt. `Embedded` nennt die geschriebenen und die ausgelassenen Annotationen. Ohne etwas zu schreiben entsteht keine Datei. In die Begleitdaten und ins Fehlerprotokoll schreibt das Einbetten nichts.
- Fehler von `embed_copy`: `MarkupError::Invalid`, wenn `target` dieselbe Datei wie `source` ist; `MarkupError::FileChanged`, wenn der SHA-256 von `source` nicht mehr der Fassung entspricht, als die die Datei erkannt wurde; `MarkupError::Io` für Dateifehler; `MarkupError::Embed` für einen Fehler von `annotate-pdfwrite`.

## Regeln

- **Auswahl:** wie in der Ansicht. Markierungen an Text mit den Vierecken ihres Ankers (oder, wo der Anker nicht mehr passt, der Fundstelle ihres Zitats), Notizen, Textfelder und Formen aus `aa:geometry`, Freihand aus `aa:ink`. Ausgelassen werden aus dem PDF übernommene Annotationen (`aa:pdf.origin` `pdf`, ihr Original steht in der Datei; das Ersetzen geänderter kommt mit #47), verwaiste, solche auf einer Seite, die die Datei nicht hat, Lesezeichen, Verknüpfungen, Stempel, Vielecke, Wolken und Arten einer neueren Version.
- **`/NM`:** `aa-` und die 32 Hex-Ziffern der Kennung, für jede Annotation, auch wenn `aa:pdf.nm` noch die kurze Form vor #167 trägt (Datenkonzept 5.1). `aa:pdf.nm` bleibt unverändert.
- **Felder:** `/Subtype` nach Datenkonzept 5.3, `/Rect` als Umriss des Bilds, `/NM`, `/T` (Autor; bei einem angenommenen Vorschlag der Anbieter oder Agent aus `generator`, sonst der Autor), `/M` (`D:YYYYMMDDHHmmSSZ`, Änderungszeit, sonst Zeit der Anlage), `/C`, `/CA`, `/F` (4, Drucken; eine Notiz 28, dazu ohne Zoom und Drehung, wie die Norm Notizen ohnehin behandelt), `/P`, `/AP /N`. Eine Notiz in Markdown wird `/Contents` als Klartext (eine Zeile je Absatz, Überschrift, Listenpunkt und Zeile, Listenpunkte mit `- `) und `/RC` als XHTML mit `<p>`, `<b>` und `<i>`; ein Textfeld hat nur `/Contents` mit seinem Text. Ein angenommener Vorschlag bekommt `/Subj` „KI-erzeugt“. Texte außerhalb von ASCII stehen als UTF-16BE mit Byte-Order-Mark.
- **Je Art:** Markierungen an Text mit `/QuadPoints`; `/Text` mit `/Name /Comment` und `/Open false`; `/FreeText` mit `/DA` und `/Q 0`; `/Line` mit `/L`, `/BS` und beim Pfeil `/LE [/None /OpenArrow]`; `/Square` und `/Circle` mit `/BS` und `/RD` (halbe Linienbreite); `/Ink` mit `/InkList` (die Mittellinien der Striche) und `/BS` (größte Breite).
- **Erscheinungsbild:** mit den Maßen der App (`MarkupLayer.swift`): Hervorheben als Fläche mit `/BM /Multiply` und der Deckkraft als `/ca`; Unterstreichen knapp über der unteren Kante, Durchstreichen durch die Mitte, Welle an der unteren Kante, jeweils ein Zwölftel der Zeilenhöhe breit, mindestens 0,5 Punkt; Notiz als abgerundetes Quadrat von 16 Punkten mit drei Zeilen; Formen mit runden Enden, die Ellipse aus vier Bézierkurven, die Pfeilspitze 4 Breiten und 4 Punkte lang, 30 Grad zur Linie.
- **Textfeld:** Helvetica (Type1, `WinAnsiEncoding`, nicht eingebettet) in der Farbe des Felds, ohne Rahmen und Hintergrund, Rand 2 Punkte, erste Grundlinie 0,95 Schriftgrößen unter dem Rand, Zeilenabstand 1,2, Umbruch an Leerzeichen nach den Breiten von Helvetica, ein zu langes Wort zwischen Zeichen. Zeichen ohne `WinAnsiEncoding` (etwa Chinesisch) fehlen im Bild, der Text in `/Contents` bleibt vollständig. Was unten nicht mehr ins Feld passt, wird abgeschnitten. Auf einer gedrehten Seite (`/Rotate`, auch geerbt) dreht `/Matrix` den Text aufrecht, wie die App ihn zeigt. Die App zeichnet das Feld in ihrer Systemschrift; der Umbruch kann daher leicht abweichen.
- **Freihand:** ein Umriss je Annotation, gefüllt mit der Nonzero-Regel, damit überlappende Striche und Stücke nicht dunkler werden, auch beim durchscheinenden Marker. Jeder Punkt hat eine Spitze: beim Stift ein Kreis der Breite `width × Druck`, bei Marker und Füller eine Ellipse von `width × Druck` mal `height × Druck`, um den Azimut gedreht (ohne `height` ist sie ein Kreis). Jedes Stück zwischen zwei Punkten ist die konvexe Hülle ihrer Spitzen (als Vielecke mit 16 Ecken), alle gegen den Uhrzeigersinn. Der Inhalt ist mit Flate komprimiert.

## Grenzen

- Verschlüsselte PDFs nimmt das Crate nicht an, auch nicht solche, die nur Nutzungsrechte einschränken und sich ohne Passwort öffnen lassen (`WriteError::Encrypted`). Sie bleiben ohne eingebettete Annotationen, bis ein eigenes Issue das löst. Im Testkorpus betrifft das `iso32000.pdf`.
- Ein linearisiertes PDF ist nach dem Update nicht mehr linearisiert; das ist bei jedem inkrementellen Update so.
- Die Kopie trägt noch keine `/AmiscaraDocID` und ersetzt keine Annotationen mit gleichem `/NM`; beides kommt mit #47. Wird eine eingebettete Kopie selbst zur Datei des Dokuments (etwa über das Original gelegt), schreibt ein weiteres `embed_copy` jede Annotation ein zweites Mal mit demselben `/NM`, und das Einlesen übernimmt ältere Annotationen mit kurzem `aa:pdf.nm` noch einmal aus dem PDF, weil es das lange `/NM` ohne `/AmiscaraDocID` nicht als eigenes erkennt. Neue Annotationen erkennt es über `aa:pdf.nm`.
- Die Kopie bekommt die Rechte des Originals. Die temporäre Datei neben `target` wird neu angelegt, eine Datei oder ein Link gleichen Namens wird vorher entfernt, nicht verfolgt.
- Die Abweichungen der Freihand zum Bild der App mit PencilKit: Die Stücke zwischen zwei Punkten sind gerade statt geglättet, die Höhe des Stifts zum Blatt (`altitude`) ändert die Spitze nicht, und der Füller wird nicht mit der Zugrichtung breiter oder schmaler. Bei dicht gesetzten Punkten, wie sie der Stift auf dem iPad liefert, ist das kaum zu sehen.
- Das kleine Notizsymbol, das die App an einer Markierung, Form oder Freihand mit Notiz zeigt, steht nicht im Bild; andere Programme zeigen die Notiz aus `/Contents` auf ihre Weise.

## Tests

- `cargo test -p annotate-pdfwrite`: je Art neu geladen (`/NM`, `/AP`, `/Rect`, das Original als Anfang der Datei), `/Annots` als Verweis und fehlend, ein zweites Update, gedrehte und geerbt gedrehte Seiten, verschlüsselte PDFs (mit und ohne Passwort zum Öffnen), fehlende Seite, Umbruch, Markdown und Umriss der Freihand.
- `cargo test -p annotate-core embed`: Sitzungstests mit PDFium. Je Art eine Annotation, die Kopie mit PDFium geöffnet, jede Art mit ihrem `/NM` gelesen; zwei gleiche kurze `aa:pdf.nm` ergeben zwei verschiedene `/NM`; eine geänderte Datei und die Kopie auf das Original werden abgelehnt. Mit `AMISCARA_EMBED_OUT` legt der erste Test die Kopie dort als `alle-arten.pdf` ab.
- `scripts/check.sh`, Schritt „Einbetten“: schreibt `target/einbetten/alle-arten.pdf` und mit dem `#[ignore]`-Test `crates/annotate-pdfwrite/tests/corpus.rs` eine Hervorhebung in jede Datei des Testkorpus (`target/einbetten/corpus/`, verschlüsselte ausgelassen), dann `qpdf --check` je Datei: `alle-arten.pdf` ohne Warnung, eine Korpus-Kopie mit höchstens so vielen Warnungen wie ihr Original (einige Korpus-Dateien sind schon beschädigt). Ohne `qpdf` scheitert `check.sh` mit dem Hinweis `brew install qpdf`.

## Vergleich

`target/einbetten/alle-arten.pdf` mit 144 dpi gerendert mit PDFium, Poppler (`pdftoppm -r 144`), PDFKit (`spikes/engines/pdfkit/bench-pdfkit.swift`, Befehl `pngs`) und MuPDF (Engine-Spike), dazu dieselbe Datei mit Seitendrehung 90 und 270 Grad. Stand 2026-12-07: PDFium `chromium/8165` aus dem Engine-Spike, Poppler 26.10, PDFKit von macOS 27; gelesen hat die Kopie zusätzlich das PDFium der App im Sitzungstest.

| Art | PDFium | Poppler | PDFKit | MuPDF |
|---|---|---|---|---|
| Hervorheben | wie die App, Deckkraft 0,4 | gleich | gleich | gleich |
| Unterstreichen, Durchstreichen, Welle | wie die App | gleich | gleich | gleich |
| Notiz | Symbol mit drei Zeilen, auf gedrehter Seite aufrecht | gleich | etwas größer gezeichnet; auf gedrehter Seite mit der Seite gedreht | gleich wie PDFium |
| Textfeld | Helvetica statt Systemschrift, auf gedrehter Seite aufrecht | gleich | gleich | gleich |
| Rechteck, Ellipse | wie die App | gleich | gleich | gleich |
| Linie, Pfeil | wie die App | gleich | gleich | gleich |
| Freihand Stift | Umriss mit Druck | gleich | gleich | gleich |
| Freihand Marker | flache Spitze, durchscheinend 0,4, ohne dunklere Überlappung | gleich | gleich | gleich |
| Freihand Füller | Umriss mit Druck | gleich | gleich | gleich |

Die Deckkraft wird nicht doppelt angewandt: Die Fläche der Hervorhebung und des Markers hat in allen vier Programmen den Farbwert von 0,4 Deckkraft über Weiß, obwohl `/CA` und `/ca` im Erscheinungsbild beide gesetzt sind. Der Vergleich mit der App selbst ist eine Prüfung von Hand (Sammel-Issue zum PR).
