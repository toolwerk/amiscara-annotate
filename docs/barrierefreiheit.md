# Barrierefreiheit

Dokumente lassen sich mit VoiceOver lesen und markieren, die App lässt sich ganz mit der Tastatur bedienen, und Texte der Bedienung haben genug Kontrast (#51). Diese Seite beschreibt, was es gibt, wie es gebaut ist und wo die Grenzen liegen.

## VoiceOver

Der Seiteninhalt kommt aus der Textebene des PDFs (`Document::page_lines` im Kern: je Zeile Text, Zeichenbereich, Rechteck und Kanten der Zeichen). Gelesen wird er erst, wenn eine Hilfstechnik danach fragt; ohne sie kostet es nichts. Eine Seite ohne Textebene meldet sich als „Seite 3, ohne Text“.

| | Mac | iPad |
|---|---|---|
| Seite | ein Textbereich „Seite 1 von 4“ mit dem ganzen Text; VoiceOver liest ihn nach Zeichen, Wörtern und Zeilen | eine Überschrift „Seite 1 von 4“ (Rotor „Überschriften“) und je Zeile ein Element |
| Markieren | freie Auswahl mit VO+⇧ und Pfeilen, dann ein Befehl aus dem Menü „Markieren“ | ganze Zeilen über die Aktionen des Elements: „Gelb markieren“ (zuletzt gewählte Farbe), „Markieren mit …“ für die übrigen, „Notiz“ |
| Annotationen | Knöpfe hinter dem Text ihrer Seite | ebenso |

- **Annotationen** heißen nach Farbe, Bedeutung und Zitat („Gelb, Wichtig: Die Varianz misst …“), andere Arten zusätzlich nach ihrer Art, Formen und Freihand nur nach Art und Farbe („Rechteck, Rot“). Die Notiz ist auf dem iPad der Wert, auf dem Mac steht sie im Namen, weil VoiceOver den Wert eines Knopfs dort nicht immer vorliest. Auslösen öffnet das Menü, die Aktionen sind „Notiz bearbeiten“ (am Textfeld „Text bearbeiten“) und „Löschen“, sobald das Dokument Markierungen annimmt.
- **Ansagen:** „Markiert: Gelb, Hervorheben“ nach dem Anlegen, „Gelöscht“ nach dem Löschen über VoiceOver, der Name des Werkzeugs nach einem Buchstaben.
- **Blättern:** Fortlaufend sind die sichtbare Seite und ihre Nachbarn lesbar, das Vorlesen scrollt mit. In Einzel- und Doppelseite blättert das iPad mit drei Fingern oder am Ende der Seite von selbst; auf dem Mac blättert ⌥⌘↓.
- **Aufbau:** `PageAccessibility` hält je Kachelansicht Text und Elemente und behält sie, solange sich ihr Inhalt nicht ändert, damit VoiceOver seine Stelle nicht verliert. Änderungen an Ausschnitt und Zoom meldet es gesammelt nach 150 ms. Was VoiceOver auslöst, geht als `CanvasAccessibilityEvent` an `MarkupModel.perform`. Der Kern zählt Zeichen als Unicode-Skalarwerte, das System in UTF-16; `ReadablePage` rechnet um.

## Tastatur

Alles, was ein Menü mit Kürzel hat, steht in der Menüleiste (auf dem iPad beim Halten von ⌘). Dazu kommen die Tasten der Seite; sie gelten nur, solange die Seite den Fokus hat, damit kein Buchstabe einem Textfeld fehlt. Schließt sich ein Menü, eine Notiz oder ein Textfeld, bekommt die Seite den Fokus zurück.

### Auf der Seite

| Taste | Wirkung |
|---|---|
| ⌥← ⌥→ | Einfügestelle um ein Wort versetzen, zuerst erscheint sie als blauer Strich an der ersten sichtbaren Zeile |
| ⌥↑ ⌥↓ | Einfügestelle um eine Zeile versetzen |
| ⇧← ⇧→ | Auswahl um ein Zeichen ab der Einfügestelle, ohne sie ab der ersten sichtbaren Zeile; nach dem Markieren steht sie hinter der Markierung, auf dem Mac setzt auch VoiceOver sie |
| ⇧⌥← ⇧⌥→ | Auswahl um ein Wort |
| ⇧↑ ⇧↓ | Auswahl um eine Zeile; an der letzten bis zum Ende der Seite, an der ersten bis zum Anfang |
| Eingabetaste | Menü der Auswahl oder der Annotation, zu der die Liste zuletzt gesprungen ist; mit einem Werkzeug zum Markieren gleich die Markierung; mit Notiz, Textfeld oder Form dieses in der Mitte der sichtbaren Seite |
| Rückschritt, Entf | löscht die ausgewählte Annotation oder die mit offenem Menü |
| Escape | schließt eine offene Notiz, sonst Menü und Auswahl, legt das Werkzeug weg |
| V, H | Auswahl, Hand (nur Mac) |
| P, M, F, E | Stift, Marker, Füller, Radierer |
| N, T | Notiz, Textfeld |
| R, O, L, A | Rechteck, Ellipse, Linie, Pfeil |
| Pfeile, Bild auf/ab, Leertaste | scrollen und blättern (`docs/app.md`, Abschnitt „Ansicht und Zoom“) |

### Menüs

| Menü | Befehle |
|---|---|
| Markieren | Hervorheben ⇧⌘H, Unterstreichen ⇧⌘U, Durchstreichen, Wellenlinie; Farbe ⌃1 bis ⌃5 in der Reihenfolge der Bibliothek; „Notiz zur Auswahl“ oder „Notiz auf der Seite“ ⌥⌘N; „Textfeld auf der Seite“ ⇧⌥⌘T |
| Werkzeuge | alle Werkzeuge ohne Kürzel |
| Gehe zu | Zurück ⌘[, Vorwärts ⌘], Nächste und Vorige Seite ⌥⌘↓ und ⌥⌘↑, „Seite…“ ⌥⌘G, „Links auf der Seite…“ ⌥⌘L, „Andere Hälfte“ ⌥⌘A, Lesezeichen ⌘D |

Eine Art aus „Markieren“ gilt der Auswahl oder der Annotation mit offenem Menü, ohne beides schaltet sie das Werkzeug zum Markieren. Eine Farbe markiert ebenso die Auswahl oder färbt die Annotation mit offenem Menü und gilt immer auch der nächsten Markierung. Ein Befehl direkt nach den Pfeiltasten wartet, bis die Auswahl steht. In Einzel- und Doppelseite hebt Blättern die Auswahl auf.

„Links auf der Seite…“ zeigt die Links der aktuellen Seite (in der Doppelseite beider), die die App öffnet, mit Text (höchstens 200 Zeichen) und Ziel (`Document::links` im Kern, `PageLinksSheet`); die Eingabetaste folgt dem gewählten. Webadressen fragen wie beim Klick erst nach.

### Außerhalb der Seite

- **Bibliothek:** Das Raster ist ein Halt der Tabulatortaste; Pfeile wechseln das Dokument, die Eingabetaste öffnet es. In der Liste öffnet ebenfalls die Eingabetaste.
- **Tableiste und Trennlinie:** Ein Tab lässt sich mit Eingabe- oder Leertaste wählen, die Trennlinie der geteilten Ansicht mit den Pfeilen verschieben; VoiceOver verstellt sie wie einen Regler.
- **Menü einer Markierung:** Mit der Eingabetaste geöffnet, hat die erste Farbe den Fokus. Eine Notiz hat den Knopf „Bearbeiten“.
- Ob die Tabulatortaste auf dem Mac auch Knöpfe erreicht, bestimmt das System: „Tastatur“ › „Tastaturnavigation“ in den Systemeinstellungen, auf dem iPad „Bedienungshilfen“ › „Tastaturen“ › „Tastatursteuerung“.

## Kontrast

Texte und Symbole der Bedienung erreichen mindestens 4,5:1, Rahmen gewählter Zustände 3:1 (WCAG 2.2, Stufe AA). Die Systemfarben für Nebentext, Rot, Orange und Gelb liegen im hellen Modus darunter (Nebentext 3,2:1 bis 4,0:1, Rot 3,5:1), deshalb hat die App eigene in `Views/ReadableColors.swift`:

| Farbe | Hell | Kontrast | Dunkel | Kontrast |
|---|---|---|---|---|
| Nebentext (`readableSecondary`) | `#54545A` | 5,5 bis 7,5 | `#BCBCC2` | 6,2 bis 11,1 |
| Nebentext mit „Kontrast erhöhen“ | `#3A3A3C` | 8,3 bis 11,3 | `#DADAE0` | 8,4 bis 15,1 |
| Rot (`readableRed`) | `#B3170D` | 5,0 bis 6,9 | `#FF918A` | 5,4 bis 9,7 |
| Orange (`readableOrange`) | `#8A4600` | 5,2 bis 7,1 | `#FFB340` | 6,5 bis 11,8 |
| Gelb (`readableYellow`) | `#7A5900` | 4,7 bis 6,4 | `#FFD60A` | 8,3 bis 14,9 |
| Akzentfarbe auf dem iPad | `#0058C7` | 4,8 bis 6,5 | `#5CAEFF` | 5,0 bis 9,0 |

Gemessen gegen Weiß, `#F2F2F7`, `#ECECEC`, `#E5E5EA` und eine gewählte Fläche (`#CCDEF4`), dunkel gegen Schwarz, `#1C1C1E`, `#1E1E1E`, `#2C2C2E`, `#323232` und eine gewählte Fläche (`#293A4B`). `ContrastTests` rechnet das bei jedem Testlauf nach. Auf dem iPad sind die Farben zusätzlich in Bildschirmfotos nachgemessen (Hell und Dunkel: Dokument, Bibliothek, Einstellungen, erster Start).

- **Anwenden:** Text der Bedienung nimmt `.readableSecondary` statt `.secondary`, ebenso die Überschriften und Fußnoten von Abschnitten (`TitledSection`), Zahlen am Zeilenende (`readableBadge`), Platzhalter und auf dem iPad die Werte von Auswahlen in Formularen (`readablePicker`). Hervorgehobene Knöpfe nehmen `prominentButton()` (Weiß auf `#0058C7`, 6,5:1), Knöpfe zum Löschen `DestructiveButton`.
- **Flächen:** Palette, Menüs und Hinweise über der Seite sind deckend (`overlaySurface`), Popover ebenso (`opaquePopover`), weil das Glas des Systems über einer weißen Seite den Kontrast verändert.
- **Nicht nur Farbe:** Gewählte Knöpfe haben zur Tönung einen Rahmen in der Akzentfarbe, Farbpunkte einen Ring.

## Grenzen

- Freihand, das Aufziehen, Verschieben und die Größe von Formen gehen nur mit Maus, Finger oder Stift. Eine Form entsteht mit der Eingabetaste in Standardgröße in der Mitte der Seite.
- Links auf der Seite sind für VoiceOver keine eigenen Elemente; erreichbar sind sie über „Gehe zu“ › „Links auf der Seite…“, auf dem iPad also mit einer Tastatur oder der Menüleiste des Systems.
- Verbietet ein PDF das Kopieren, bleibt „Kopieren“ gesperrt (`docs/app.md`, Abschnitt „Markierungen“), Hilfstechniken bekommen den Text der Seite trotzdem: Vorlesen ist kein Kopieren. Eine andere App mit der Freigabe für Bedienungshilfen kann ihn auf dem Mac so ebenfalls lesen.
- Die Lesereihenfolge ist die der Textebene. Ein PDF mit falscher Reihenfolge liest sich so auch vor, Tags des PDFs wertet die App nicht aus. Eine Auswahl geht nicht über das Ende der Seite.
- In der Doppelseite gelten die Tasten der linken Seite, solange auf ihr Text steht; für die rechte hilft „Einzelseite“ oder „Fortlaufend“.
- Im Raster der Bibliothek wählen und öffnen die Tasten; das Kontextmenü eines Dokuments (Favorit, „Im Finder zeigen“ und weitere) erreichen dort Zeiger und VoiceOver, mit der Tastatur die Listenansicht.
- Auf dem iPad markiert VoiceOver ganze Zeilen; mit der Tastatur geht eine Auswahl ab jeder Wortgrenze oder Zeile, ihr Ende ist zeichengenau.
- Die Farben der Markierungen auf der Seite sind Inhalt und nicht geprüft. Das gilt auch für die Farbpunkte.
- Der Mac behält die Akzentfarbe des Nutzers; bei einer hellen (etwa Gelb) liegt der Kontrast ihrer Knöpfe beim System. Ausgegraute Bedienelemente, Rückfragen, Menüs und das Suchfeld (Lizenzliste) des Systems bleiben, wie sie sind.

## Prüfung

- Rust: `lines` in `crates/annotate-anchor/src/tests.rs` (Zeilen, Zeichen- und Wortgrenzen, Nachbarzeilen), die Links einer Seite in `crates/annotate-core/src/session.rs`, Swift-Probelauf `scripts/ffi-smoke.sh`.
- App: `PageAccessibilityTests`, `TextCaretTests`, `KeyboardMoveTests`, `ContrastTests`, dazu Fälle in `CanvasKeyTests` (Tasten, Einfügestelle, Rahmen auf dem Bildschirm), `CanvasControllerTests` (Blättern, sichtbarer Teil), `MarkupLayerTests` und `ReadingPlaceTests`.
- Von Hand: VoiceOver auf Mac und iPad und eine Runde ohne Maus, Schritte im Sammel-Issue zu #51.
