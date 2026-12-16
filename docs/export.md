# Export

Das Crate `annotate-export` schreibt die Annotationen eines Dokuments als Markdown, über eine Vorlage mit Platzhaltern, oder als JSON nach dem W3C-Standard für Web-Annotationen (Datenkonzept, Abschnitt 12; Konzept, Abschnitt 6.4). Der Kern sammelt dafür das Dokument (`LibraryMarkups::export_document` und `export_collection` in `crates/annotate-core/src/markups/export.rs`), die App zeigt Format, Vorschau und Vorlagen (`docs/app.md`, Abschnitt „Export“). Der Live-Export mit verwaltetem Bereich folgt mit #43.

## Was exportiert wird

- **Dokument:** Titel aus den Metadaten des PDFs (`Title`), ohne Titel der Dateiname ohne `.pdf`; Autoren aus `Author`; Dateiname; Rücksprung-Link auf das Dokument; Tag des Exports (`yyyy-mm-dd`, Ortszeit des Geräts).
- **Annotationen:** jede mit Zitat oder Notiz. Zuerst die Markierungen, die die Datei zeigt, in der Reihenfolge der Seite (Seite, oberer Rand); danach jede andere lebende Annotation mit Zitat oder Notiz als verwaist, nach Seite und Zeit der Anlage. Lesezeichen bleiben draußen, Notizen, Textfelder, Formen und Freihand nur mit Text (Freihand als Bild folgt mit V1).
- Je Annotation: Zitat, Notiz in Markdown, Seite ab 1, Farbe, Bedeutung der Farbe in der Bibliothek, Tags, Autorname, Tag der letzten Änderung, Rücksprung-Link, Anbieter oder Agent eines übernommenen Vorschlags (`generator`) und ob sie verwaist ist.
- Eine Datei, die noch kein Dokument ist, hat keine Annotationen und keinen Link; die App bietet den Export dann nicht an.

## JSON

`annotate_export::collection` (`crates/annotate-export/src/json.rs`) schreibt eine W3C `AnnotationCollection` mit einer Seite, eingerückt:

- `@context` wie bei einer Annotation (`http://www.w3.org/ns/anno.jsonld` und das Präfix `aa:`), `id` der Rücksprung-Link auf das Dokument, `type` `AnnotationCollection`, `label` der Titel wie beim Markdown, `total` die Zahl der Annotationen, `generated` die Zeit des Exports (`yyyy-mm-ddThh:mm:ssZ`, UTC), `generator` `{"type": "Software", "name": "Amiscara Annotate"}`.
- `first` ist die `AnnotationPage` mit `id` `<id>#1`, `startIndex` 0 und `items`: jede lebende Annotation des Dokuments genau so, wie sie im offenen Format steht (Datenkonzept 5.1), auch Lesezeichen, Formen und Freihand ohne Text, nach Seite, Zeit der Anlage und Kennung. JSON dient dem Austausch, deshalb fehlt dort nichts; die Auswahl nach Zitat oder Notiz gilt nur für Markdown.
- Das Schema steht in `schema/v1/collection.schema.json` (Draft 2020-12), jedes Element verweist auf `annotation.schema.json`.
- Eine Datei, die noch kein Dokument ist, hat kein JSON (`None`).

## Rechte des PDFs

Verbietet ein PDF das Kopieren von Text, gibt kein Export Zitate heraus (Datenkonzept 12). Die Engine liest das Recht mit `copy_allowed` (Bit 5 von `/P` über `FPDF_GetDocPermissions`, `docs/engine.md`); meldet sie dabei einen Fehler, gilt Kopieren als verboten. Eine Engine ohne eigene Abfrage meldet nach der Vorgabe des Traits „erlaubt“; jede neue Engine muss `copy_allowed` deshalb selbst umsetzen. Ohne Verschlüsselung und mit dem Besitzerpasswort geöffnet ist alles erlaubt.

- **Markdown:** Jedes Zitat ist leer, `quotes_withheld` in `ExportDocument` ist gesetzt. Welche Annotationen im Export stehen, entscheidet weiter das Zitat: Eine Markierung ohne Notiz bleibt mit Seite, Farbe, Tags und Link.
- **JSON:** Jeder `TextQuoteSelector` fällt weg, auch einer in einem anderen Selektor (etwa `refinedBy`) oder in einem Feld einer neueren Version, mit `type` oder `@type`, als Text oder Liste, mit Präfix `oa:` oder als volle IRI; ein Selektor mit einem Zitat als Anfang oder Ende (`RangeSelector`) fällt ganz weg. Zitattext in anderer Form erkennt der Export nicht, das Format hält ihn nur in `TextQuoteSelector`. Bleibt kein Selektor, fällt `selector` ganz weg. Notizen, Seite und alles andere bleiben.
- Notizen gehören dem Nutzer und gehen mit, auch eine aus `/Contents` einer übernommenen Annotation und der Name eines Lesezeichens (sein Vorschlag aus dem Inhaltsverzeichnis lässt sich ändern), ebenso der Titel aus den Metadaten.
- Die App liest den Text des PDFs weiter, zum Markieren, Suchen und Verankern. Sie zeigt unter der Vorschau „Dieses PDF erlaubt kein Kopieren von Text. Zitate fehlen im Export, Notizen sind dabei.“

## Rücksprung-Link

`amiscara-annotate://open?lib=<bibliothek>&doc=<dokument>&page=<n>&annot=<annotation>`: Kennungen als UUID in Kleinbuchstaben mit Bindestrichen (ohne `urn:uuid:`), `lib` die Kennung aus `library.json`, `page` ab 1. Der Link auf das Dokument hat nur `lib` und `doc`; ohne lesbare `library.json` fehlt `lib`. Gebaut wird der Link mit `OpenLink` in `annotate-model`, das ihn auch liest; das Öffnen an der Stelle beschreibt `docs/app.md`, Abschnitt „Links aus dem Export“ (#45).

## Vorlagen

Eine kleine Vorlagensprache ohne Logik (`crates/annotate-export/src/template.rs`):

| Schreibweise | Wirkung |
|---|---|
| `{{name}}` | schreibt den Wert; Tags als `a, b`, `annotations` als Anzahl, `orphaned` als `true` oder nichts |
| `{{#name}}…{{/name}}` | je Eintrag einer Liste (`annotations`, `tags`), sonst einmal, wenn der Wert nicht leer ist |
| `{{^name}}…{{/name}}` | nur, wo `{{#name}}` nichts schriebe |
| `{{.}}` | der aktuelle Tag in `{{#tags}}` |
| `{{tag}}` | derselbe Tag, wie der Notiz-Vault ihn nimmt (Leerraum innen als `-`) |
| `{{! … }}` | Kommentar |

- Platzhalter: `title`, `authors`, `file`, `link`, `date`, `tags`, `hashtags`, `annotations`; je Annotation `quote`, `note`, `page`, `color`, `color_meaning`, `tags`, `hashtags`, `author`, `date`, `link`, `generator`, `orphaned`. In einem Abschnitt `{{#annotations}}` gelten zuerst die Werte der Annotation, dann die des Dokuments; `tags` und `hashtags` des Dokuments sind alle Tags in der Reihenfolge ihres ersten Auftretens. `hashtags` schreibt `#tag`, Leerraum in einem Tag wird `-`. Werte, die von Natur aus eine Zeile sind (`title`, `authors`, `file`, `quote`, `color_meaning`, `author`, `generator`, ein Tag), stehen auf einer Zeile: Zeilenumbrüche und andere Steuerzeichen außer dem Tab werden Leerzeichen, damit ein Titel aus dem PDF oder ein Name von einem anderen Gerät keinen eigenen Markdown-Block beginnt. Nur `note` bleibt, wie sie ist.
- Ein unbekannter Name ist ein Fehler mit Zeilennummer, ebenso ein offener Abschnitt, ein schließender ohne Abschnitt und `{{` ohne `}}` in derselben Zeile. Eine Vorlage hat höchstens 64 KiB.
- Eine Zeile, auf der nur ein Abschnitts- oder Kommentar-Tag steht, fällt samt Zeilenumbruch weg.
- Nichts wird maskiert, außer im Front Matter (von einer ersten Zeile `---` bis zur nächsten Zeile `---`): Dort stehen Werte für einen YAML-Text in doppelten Anführungszeichen (`\` und `"` mit `\`, Zeilenumbrüche und andere Steuerzeichen außer dem Tab als Leerzeichen).

## Standardvorlage

`crates/annotate-export/src/standard.md`, in der App „Standard (Obsidian)“: Front Matter mit `title`, `author` (nur mit Autoren), `source` (Link auf das Dokument), `file`, `tags` als Liste (mit `{{tag}}`, also ohne Leerraum im Tag) und `exported`; darunter Titel, Quellenangabe und je Annotation das Zitat als Zitatblock, darunter `S. n` als Link mit Bedeutung der Farbe, Tags, Autor, `verwaist` und `KI: <Anbieter>`, dann die Notiz. Die erwartete Ausgabe steht in `crates/annotate-export/tests/standard.md`; nach einer gewollten Änderung schreibt `UPDATE_EXPECTED=1 cargo test -p annotate-export --test standard` sie neu.

## Eigene Vorlagen

Je Vorlage eine Datei `<Name>.md` im Ordner `templates/` des Datenordners der App (Datenkonzept, Abschnitt 10), nur auf diesem Gerät (`TemplateStore`). Der Name hat 1 bis 80 Zeichen, ohne `/`, `\`, `:` und Steuerzeichen, beginnt nicht mit `.` und heißt nicht `Standard`. Gesichert wird nur ein gültiger Text, atomar über eine temporäre Datei. Andere Dateien im Ordner zählen nicht als Vorlage.

## Dateiname

Aus dem Titel: `/`, `\`, `:` und Steuerzeichen werden `-`, ein führender Punkt ebenso, höchstens 120 Zeichen, ohne Titel `Annotationen`, dazu `.md`.

## Tests

`cargo test -p annotate-export` (Sprache, Fehler mit Zeile, Front Matter, Link, Dateiname, Ablage im Temp-Ordner, Standardvorlage gegen die erwartete Datei; in `tests/json.rs` die Sammlung mit dem Beispiel aus Datenkonzept 5.1 und leer gegen das Schema, ohne Zitate kein `TextQuoteSelector`) und mit echtem PDFium in `crates/annotate-core/src/markups/tests.rs` `the_export_shows_markups_with_text_and_orphans_at_the_end` (Reihenfolge, Bedeutung, Lesezeichen und Formen ohne Text draußen, Verwaiste am Ende, Titel aus dem Dateinamen) und `exports_withhold_quotes_when_the_pdf_denies_copying` (`annots-locked.pdf` ohne Zitate, mit Notiz, Seite und Link, `annots.pdf` mit Zitaten).
