# Export

Das Crate `annotate-export` schreibt die Annotationen eines Dokuments als Markdown, über eine Vorlage mit Platzhaltern, oder als JSON nach dem W3C-Standard für Web-Annotationen (Datenkonzept, Abschnitt 12; Konzept, Abschnitt 6.4). Der Kern sammelt dafür das Dokument (`LibraryMarkups::export_document` und `export_collection` in `crates/annotate-core/src/markups/export.rs`), die App zeigt Format, Vorschau und Vorlagen (`docs/app.md`, Abschnitt „Export“). Den Live-Export mit verwaltetem Bereich beschreibt der Abschnitt „Live-Export“ (#43).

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

## Live-Export

Der Live-Export (#43) schreibt die Markdown-Datei jedes annotierten Dokuments einer Bibliothek in einen Zielordner dieses Geräts, etwa einen Ordner des Notiz-Vaults, und schreibt sie nach, sobald sich etwas geändert hat, auch nach Änderungen anderer Geräte. Eingeschaltet wird er je Bibliothek und Gerät (`docs/app.md`, Abschnitt „Live-Export“). Er schreibt nur Markdown, weil JSON keinen Platz für eigenen Text hat.

- **Verwalteter Bereich** (`crates/annotate-export/src/live.rs`): Die App schreibt nur die Zeilen zwischen `<!-- amiscara-annotate:begin -->` und `<!-- amiscara-annotate:end -->`. Die erste Zeile im Bereich ist die Kennung `<!-- amiscara-annotate:device=<gerät> doc=<dokument> -->` (UUIDs in Kleinbuchstaben). Text davor und danach bleibt Byte für Byte, Zeilenumbrüche mit `\r\n` bleiben es auch im Bereich, eine Byte-Reihenfolge-Marke am Anfang ebenso. Eine Zeile des Exports, die selbst wie eine Marke aussieht (etwa in einer Notiz), bekommt ein `\` davor und bleibt so Text.
- **Eine neue Datei** ist das Front Matter der Vorlage, dann der Bereich mit dem Rest der Vorlage. Das Front Matter steht vor dem Bereich, weil ein Notiz-Vault es nur am Anfang der Datei liest. Die App ersetzt es nur, solange es so ist, wie sie es zuletzt geschrieben hat (Prüfsumme in `exports.json`); eine eigene Eigenschaft im Front Matter hält es fest. Eine Datei ohne Front Matter bekommt keins.
- **Nicht geschrieben** wird eine Datei, deren Bereich ein anderes Gerät bedient (die App nennt es), eine Datei mit kaputtem Bereich (nicht genau eine Anfangs- und danach eine Endmarke, keine Kennungszeile), eine, aus der die Marken verschwunden sind, und eine, die kein UTF-8 ist. Eine eigene frühere Gerätekennung zählt als eigene und wird ersetzt. Eine fremde Datei gleichen Namens ohne Bereich oder mit einem anderen Dokument bleibt unberührt; die App nimmt dann `<Name> 2.md` bis `<Name> 99.md`. Schalten zwei Geräte den Live-Export für denselben Ordner ein, bevor der Sync-Dienst des Vaults die erste Datei verteilt hat, legen beide sie an, und der Sync-Dienst macht eine Konfliktkopie; danach schreibt nur das Gerät, dessen Kennung in der Datei steht.
- **Dateiname:** beim ersten Schreiben aus dem Titel wie beim Export, danach bleibt er, auch nach einem neuen Titel. Gemerkt wird er in `exports.json`; fehlt der Eintrag (neues Gerät, anderes Ziel und zurück, zurückgesetzte `exports.json`), sucht der Lauf nur unter dem Namen aus dem aktuellen Titel. Hat sich der Titel seit dem ersten Schreiben geändert, entsteht dann eine zweite Datei für dasselbe Dokument, auf einem zweiten Gerät auch mit dessen Kennung; die Suche nach der Kennungszeile im Ziel folgt mit #293.
- **Lauf** (`LibraryMarkups::live_export` in `crates/annotate-core/src/markups/live.rs`): je lebendem Dokument mit Annotationen oder einer früheren Exportdatei ein Fingerabdruck aus Annotationen, Ankern, Farben, Fassung und Pfad der Datei, Kennung der Bibliothek und Vorlagentext; ist er unverändert, liest der Lauf das PDF nicht. Ein Dokument, das nicht geschrieben wurde (anderes Gerät, kaputter Bereich, Passwort), merkt sich der Lauf samt Fingerabdruck, solange die App läuft: Unverändert nennt der nächste Lauf es wieder, ohne das PDF zu lesen; erst eine Änderung des Dokuments oder „Jetzt alle schreiben“ sieht neu nach. Ein Dokument oder eine Exportdatei, die nur in der Wolke liegt, lädt die App nicht und sieht jeder Lauf neu an; sobald sie auf dem Gerät ist, schreibt der nächste Lauf (nach einer Änderung oder „Jetzt alle schreiben“) die Datei. Sonst erkennt er die Datei, öffnet sie mit niedrigstem Vorrang und mischt den Export in die Datei. Direkt vor dem Ersetzen liest er sie noch einmal und mischt bei einer Änderung neu, weil ein Notiz-Programm laufend speichert. Dokumente, die nur in der Wolke liegen oder ein Passwort brauchen, überspringt er und nennt sie; geladen wird nichts. Ein Fehler eines Dokuments steht im Bericht, der Lauf geht weiter. Je Bibliothek läuft ein Lauf zugleich.
- **Ablage:** `exports.json` im Datenordner der App (Datenkonzept, Abschnitt 10, `crates/annotate-export/src/exports.rs`): `{"v":1,"exports":[{"library","bookmark","path","template","enabled","documents":{"<dokument>":{"file","fingerprint","front_matter"}}}]}`. Ein Ziel an einem anderen Pfad beginnt ohne Einträge. Geschrieben wird atomar; eine unlesbare Datei wird `exports.json.broken-<ms>`, eine mit höherem `v` bleibt unangetastet und meldet, dass sie von einer neueren Version stammt.

## Tests

`cargo test -p annotate-export` (Sprache, Fehler mit Zeile, Front Matter, Link, Dateiname, Ablage im Temp-Ordner, Standardvorlage gegen die erwartete Datei; in `tests/json.rs` die Sammlung mit dem Beispiel aus Datenkonzept 5.1 und leer gegen das Schema, ohne Zitate kein `TextQuoteSelector`) und mit echtem PDFium in `crates/annotate-core/src/markups/tests.rs` `the_export_shows_markups_with_text_and_orphans_at_the_end` (Reihenfolge, Bedeutung, Lesezeichen und Formen ohne Text draußen, Verwaiste am Ende, Titel aus dem Dateinamen) und `exports_withhold_quotes_when_the_pdf_denies_copying` (`annots-locked.pdf` ohne Zitate, mit Notiz, Seite und Link, `annots.pdf` mit Zitaten). Der Live-Export: `cargo test -p annotate-export` (Bereich, Front Matter, fremdes Gerät und Dokument, kaputte Marken, CRLF, frühere eigene Kennung, `exports.json` mit Rundweg, kaputter und neuerer Datei) und `the_live_export_writes_only_its_region_and_only_for_its_device` in `crates/annotate-core/src/markups/tests.rs` mit echtem PDFium (erster Lauf schreibt, zweiter nicht, neue Notiz mit erhaltenem eigenem Text, zweites Gerät schreibt nicht und nennt das erste, auch ohne das PDF erneut zu lesen) und `the_live_export_leaves_foreign_broken_and_busy_files_alone` (fremde Notiz gleichen Namens, auch erst beim Anlegen, bleibt und die Datei heißt `Skript 2.md`; Speichern eines Notiz-Programms zwischen Lesen und Ersetzen geht nicht verloren; Front Matter folgt, bis der Nutzer es ändert; fehlende Marken und Datei ohne UTF-8 werden genannt und nicht geschrieben; Datei nur in der Wolke wird bei jedem Lauf genannt und danach geschrieben).
