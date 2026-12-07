# Export nach Markdown

Das Crate `annotate-export` schreibt die Annotationen eines Dokuments als Markdown, über eine Vorlage mit Platzhaltern (Datenkonzept, Abschnitt 12; Konzept, Abschnitt 6.4). Der Kern sammelt dafür das Dokument (`LibraryMarkups::export_document` in `crates/annotate-core/src/markups/export.rs`), die App zeigt Vorschau und Vorlagen (`docs/app.md`, Abschnitt „Export“). Der Live-Export mit verwaltetem Bereich folgt mit #43, JSON und die Rechte-Flags des PDFs mit #44.

## Was exportiert wird

- **Dokument:** Titel aus den Metadaten des PDFs (`Title`), ohne Titel der Dateiname ohne `.pdf`; Autoren aus `Author`; Dateiname; Rücksprung-Link auf das Dokument; Tag des Exports (`yyyy-mm-dd`, Ortszeit des Geräts).
- **Annotationen:** jede mit Zitat oder Notiz. Zuerst die Markierungen, die die Datei zeigt, in der Reihenfolge der Seite (Seite, oberer Rand); danach jede andere lebende Annotation mit Zitat oder Notiz als verwaist, nach Seite und Zeit der Anlage. Lesezeichen bleiben draußen, Notizen, Textfelder, Formen und Freihand nur mit Text (Freihand als Bild folgt mit V1).
- Je Annotation: Zitat, Notiz in Markdown, Seite ab 1, Farbe, Bedeutung der Farbe in der Bibliothek, Tags, Autorname, Tag der letzten Änderung, Rücksprung-Link, Anbieter oder Agent eines übernommenen Vorschlags (`generator`) und ob sie verwaist ist.
- Eine Datei, die noch kein Dokument ist, hat keine Annotationen und keinen Link; die App bietet den Export dann nicht an.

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

`cargo test -p annotate-export` (Sprache, Fehler mit Zeile, Front Matter, Link, Dateiname, Ablage im Temp-Ordner, Standardvorlage gegen die erwartete Datei) und `the_export_shows_markups_with_text_and_orphans_at_the_end` in `crates/annotate-core/src/markups/tests.rs` mit echtem PDFium (Reihenfolge, Bedeutung, Lesezeichen und Formen ohne Text draußen, Verwaiste am Ende, Titel aus dem Dateinamen).
