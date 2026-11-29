# Anker

Eine Textmarkierung muss auf jedem Gerät an genau derselben Stelle liegen. Dafür hat sie zwei Teile: in der Annotation das Zitat mit Kontext (`TextQuoteSelector`) und die Seite (`FragmentSelector`), die über alle Fassungen der Datei gelten, und je Fassung einen Anker mit Seite, Zeichenbereich und Vierecken (Datenkonzept, Abschnitt 5.2). Die Crate `annotate-anchor` berechnet beides aus einer Textauswahl und findet die Stelle in derselben Fassung exakt wieder. Die App nutzt sie für die Markierungen (`annotate_core::markups`, `docs/app.md`), auch zum Neu-Verankern in geänderten Fassungen (#37, Abschnitt „Neu verankern“).

## Seitentext

Grundlage ist der Seitentext der Engine (`PdfEngine::page_text`): alle Zeichen der Seite in der Reihenfolge der Engine, mit Box in Punkten der angezeigten Seite, und dazu `frame`, die Lage der angezeigten Seite im PDF (sichtbarer Ausschnitt und Drehung, `docs/engine.md`). Die Stelle eines Zeichens in dieser Liste ist sein Zeichenindex, `chars` im Anker zählt in ihr.

Zitat und Kontext entstehen aus dem Seitentext mit vereinheitlichtem Leerraum (`annotate_anchor::normalize`, `Normalized`):

- Zeichen, die die Engine erzeugt hat (Leerzeichen und Zeilenumbrüche zwischen Textstücken), und Leerraum nach Unicode sind Leerraum. Jede Folge davon wird ein `' '`.
- U+0002, das PDFium für einen Trennstrich am Zeilenende meldet, wird `'-'`.
- Andere Steuerzeichen unter U+0020 entfallen.
- Sonst ändert sich nichts, auch keine Unicode-Normalform. Ein Zeichen ohne Unicode-Wert bleibt U+FFFD.

Dieselbe Regel gilt für Zeichenketten, etwa beim Vergleich eines gespeicherten Zitats. So bleibt das Zitat im Export lesbar, und ein Zeilenumbruch zwischen zwei Wörtern an anderer Stelle einer neuen Fassung stört das Wiederfinden nicht. Ein am Zeilenende getrenntes Wort bleibt dagegen getrennt (`com-pile`, PDFium fügt nach U+0002 keinen Umbruch ein); steht es in einer neuen Fassung ungetrennt da, findet es erst die Suche ohne Leerraum und Trennstriche beim Neu-Verankern.

## Auswählen

`position_at(text, x, y, toleranz)` gibt die Grenze zwischen zwei Zeichen an einem Punkt der angezeigten Seite, von 0 (vor dem ersten Zeichen) bis zur Zahl der Zeichen (nach dem letzten): Enthält die Box eines Zeichens den Punkt, zählt das erste solche in der Reihenfolge der Seite, in der linken Hälfte seiner Box die Grenze davor, in der rechten die danach. Sonst entscheidet das Zeichen mit der nächsten Box ebenso nach ihrer Mitte, wenn es höchstens `toleranz` Punkte entfernt ist. Erzeugte Zeichen ohne Box entscheiden nie. Aus zwei solchen Grenzen entsteht die Auswahl, die `mark` dann kürzt.

## Markieren

`mark(text, page, start, end, annotation, sha256, engine)` nimmt die Zeichen `start..end` (Ende ausschließlich) der Seite `page` (ab 0):

1. Ein Bereich außerhalb des Texts oder mit Anfang nach Ende ist `OutOfRange`.
2. Der Bereich wird an beiden Enden auf das erste und letzte gezeichnete Zeichen gekürzt, das kein Leerraum ist. Bleibt keins, ist es `EmptySelection`.
3. `exact` ist der vereinheitlichte Text des gekürzten Bereichs, `prefix` und `suffix` sind die 32 Zeichen (`CONTEXT_CHARS`) davor und danach im vereinheitlichten Seitentext, am Seitenrand weniger, leer entfallen sie.
4. `quads` sind die Zeilen des Bereichs (`line_rects`: ein Zeichen gehört zur laufenden Zeile, wenn es sie senkrecht um mindestens die Hälfte der kleineren Höhe überdeckt und waagrecht höchstens eine Zeichenhöhe daneben liegt; erzeugte Zeichen ohne Box fallen weg), je Zeile ein Viereck aus den angezeigten Ecken oben links, oben rechts, unten links und unten rechts, über `frame` in PDF-Punkte ohne Seitendrehung zurückgerechnet und auf 1/100 Punkt gerundet (`-0.0` als `0.0`). Senkrechter Satz ergibt ein Viereck je Zeichen.
5. Der Anker bekommt `source: created`, `engine` ist die Engine-Version (`annotate_engine::PDFIUM_VERSION`). Verletzt er eine Regel des Modells (etwa kein Zeichen mit Box, also kein Viereck), ist es `Invalid`.

Zurück kommen Anker, Seitenselektor (`page=<page + 1>`, `conformsTo` `http://tools.ietf.org/rfc/rfc3778`) und Zitat. Die Rundung macht den Anker unabhängig von winzigen Rechenunterschieden: Mac und iPad mit derselben PDFium-Version berechnen für dieselbe Datei denselben Anker und schreiben damit dasselbe Objekt (Kennung aus Annotation und Fassung).

## Wiederfinden

`resolve(text, page, quote, stored, engine)` sucht eine Annotation auf einer Seite derselben Fassung:

- `Exact`: Der gespeicherte Anker gilt noch, wenn seine Seite die Seite ist, sein Bereich im Text liegt und dort vereinheitlicht `exact` steht. Hat die Engine `engine`, die den Text gelesen hat, den Anker berechnet, gilt er auch ohne passendes Zitat, solange sein Bereich nicht leer ist und im Text liegt: Dieselbe Engine liest dieselbe Datei gleich, und nach dem Neu-Setzen einer verwaisten Markierung nennt das Zitat den Text einer späteren Fassung. Seine Vierecke gelten unverändert.
- `Found`: sonst findet `find_quote` das Zitat auf der Seite. Gesucht werden alle Stellen, an denen das vereinheitlichte `exact` ohne Leerraum am Rand steht (Leerraum am Rand zählt zum Kontext). Jede Stelle bekommt Punkte: wie viele Zeichen vor ihr wie das Ende von `prefix` lauten, plus wie viele nach ihr wie der Anfang von `suffix`. Die Stelle mit den meisten Punkten gewinnt, bei Gleichstand die erste. Die Vierecke werden neu berechnet.
- `NotFound`: Das Zitat steht nicht auf der Seite.

`resolve` prüft `sha256` nicht: Den Anker der lokalen Fassung wählt der Aufrufer. Nur exakte Treffer zählen.

## Neu verankern

In einer anderen Fassung der Datei (Datenkonzept 4 und 5.2, Konzept 6.7) sucht `locate(seiten, quote, start, frühere)` die Stelle über alle Seiten der Fassung (`PageSource`), in dieser Reihenfolge:

1. **Position:** ein Anker einer anderen Fassung (`frühere`, der Anker der Fassung, auf die das Dokument zeigte, zuerst), dessen Seite es gibt und dessen Bereich dort vereinheitlicht `exact` zitiert (`How::Position`).
2. **Zitat:** `find_quote` auf der Seite `start` (die Seite davor), dann auf den Seiten um sie herum nach außen, bei gleichem Abstand die kleinere zuerst; die erste Seite mit Treffer gewinnt, auf ihr entscheidet der Kontext (`How::Quote`).
3. **Ohne Leerraum und Trennstriche:** dasselbe mit `find_quote_loose`, das Zitat, Kontext und Seite ohne `' '` und `'-'` vergleicht. So findet `com-pile` das ungetrennte `compile` und umgekehrt, und Wörter, deren Zeilenumbruch gewandert ist (`How::Loose`).
4. **Ähnlich:** `find_similar` auf `start` und `SIMILAR_PAGES` (2) Seiten zu jeder Seite: der Teil der Seite mit dem kleinsten Bearbeitungsabstand (Levenshtein, je Zeichen einfügen, weglassen oder ändern 1) zum vereinheitlichten `exact` ohne Leerraum am Rand, nur für Zitate von `SIMILAR_MIN_CHARS` (4) bis `SIMILAR_MAX_CHARS` (1000) Zeichen und nur ab einer Übereinstimmung `1 - abstand / länge` von `SIMILAR_MIN` (0,8); auf Leerraum gekürzt, bei Gleichstand die erste Stelle, über die Seiten die beste. Das ist nur ein Vorschlag (`Located::Similar`), kein Anker.
5. Sonst `NotFound`.

Ein `start` hinter der letzten Seite zählt als letzte Seite, eine Seite, die sich nicht lesen lässt, wird übergangen. Die Vierecke berechnet `locate` aus dem Text der gefundenen Seite, `anchor_at` baut daraus den Anker (`source: reanchored`) und prüft ihn. Was der Kern daraus macht (Anker schreiben, verwaiste Markierungen, die neue Fassung als bekannt), steht in `docs/store.md`, Abschnitt „Markierungen“.

Liefern zwei Geräte mit nicht eingebetteten Schriften leicht verschiedene Zeichenboxen, schreiben beide unter derselben Kennung; das Zusammenführen behält die jüngere Fassung, die Markierung verschiebt sich höchstens um Bruchteile eines Punkts.

## Tests

- Einheitstests in `crates/annotate-anchor` mit gebautem Seitentext: Vereinheitlichen, Kürzen, Fehlerfälle, Kontext am Rand, Vierecke je Drehung, `resolve` mit passendem, verschobenem und fehlendem Anker und mit geändertem Zitat bei gleicher und anderer Engine, doppelte Stelle, dazu eine Eigenschaft (`proptest`): ein Anker aus `mark` gibt immer `Exact`. Zum Neu-Verankern: getrenntes und ungetrenntes Wort, gewanderter Umbruch, ähnliche Stelle (95 %), zu verschieden, zu kurz und zu lang, die Reihenfolge von `locate` (Position, nächste Seite, kleinere bei Gleichstand, ohne Trennstrich, unlesbare Seite, Start hinter der letzten), Vorschläge nur auf den Nachbarseiten, `anchor_at`. Den Weg durch den Kern mit echtem PDFium prüfen die Tests in `annotate-core` (`markups`).
- Korpustest `crates/annotate-anchor/tests/corpus.rs` (nur über `scripts/check.sh`, Schritt „Anker-Korpus“): die Fälle aus `tests/corpus/anchors.txt` auf echten Seiten (die PDF-Norm mit einer Wendung über einen Zeilenumbruch und einem doppelten Wort, ein zweispaltiger Fachartikel, ein gescanntes Buch, Chinesisch, Japanisch, Koreanisch und senkrechter Satz). Für Dateien mit Prüfsumme vergleicht er Zeichen, Vierecke, Zitat und Kontext mit den festen Werten in `tests/corpus/anchors.json`, `AMISCARA_CORPUS_BLESS=1` schreibt sie neu. Die auf dem Mac erzeugte CJK-Datei hat keine Prüfsumme und prüft nur Hin- und Rückweg, unter Linux entfällt sie.
- Der Vergleich auf einem echten iPad ist eine Prüfung von Hand: dieselbe Datei auf Mac und iPad markieren und die Anker-Zeilen beider Logs vergleichen (Sammel-Issue der Prüfungen von Hand zu #27).
