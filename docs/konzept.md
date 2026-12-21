# Amiscara Annotate: Fachliches Konzept

Version 0.2, Stand 2026-11-21.

Dieses Dokument beschreibt, wie Amiscara Annotate im Alltag funktioniert: für
wen es gedacht ist, welche Begriffe gelten, wie die wichtigsten Abläufe von
Anfang bis Ende aussehen und welche Risiken es gibt. Die einzelnen Funktionen
mit Stufe stehen in der [Funktionsliste](features.md), Dateiformate, Sync und
Speicherorte im [Datenkonzept](datenkonzept.md), die Oberfläche in den
[Mockups](mockups/index.html), Reihenfolge und Technik im
[Umsetzungsplan](umsetzungsplan.md). Was die Prüfung von Version 0.1 ergeben
hat, steht im [Prüfbericht](pruefbericht.md).

## 1. Ziel

Amiscara Annotate ist ein PDF-Leser zum Arbeiten mit Texten: lesen, markieren,
Notizen machen, Gelesenes weiterverwenden und lernen. Es läuft auf Mac, iPad,
iPhone, Windows, Linux und Android und kostet nichts.

Drei Probleme stehen im Mittelpunkt:

- **Annotationen sind eingesperrt.** Markierungen stecken entweder im PDF, wo zwei Geräte sich gegenseitig überschreiben, oder in der Cloud eines Anbieters. Wer das Programm wechselt oder kein Abo mehr hat, verliert den Zugriff.
- **Gelesenes bleibt im PDF.** Wer mit Notizen in Markdown arbeitet, kopiert Zitate von Hand und verliert den Weg zurück zur Stelle.
- **Kein Werkzeug für alle Geräte.** Gute Stift-Unterstützung auf dem Tablet gibt es meist nur auf einer Plattform, unter Linux fast gar nicht.

Die Antworten darauf sind die Grundsätze des Produkts:

1. **Dateien gehören dem Nutzer.** PDFs bleiben unverändert, Annotationen liegen in einem offenen Format daneben und lassen sich jederzeit ins PDF schreiben.
2. **Sync ohne Server.** Eine Bibliothek ist ein Ordner. Was den Ordner abgleicht (iCloud Drive, Nextcloud, Syncthing), gleicht auch die Annotationen ab, ohne Konfliktkopien.
3. **Alles führt zurück zur Stelle.** Jedes Zitat im Export, jede Karteikarte und jede KI-Antwort trägt einen Link auf Seite und Annotation.
4. **KI hilft, entscheidet aber nicht.** Was eine KI oder ein Agent anlegt, ist zuerst ein Vorschlag.

## 2. Zielgruppen

| Gruppe | Typischer Einsatz | Schwerpunkt |
|---|---|---|
| Studierende, Schüler | Skripte und Bücher durcharbeiten, Karteikarten, Prüfung | Lernen, iPad mit Stift |
| Forschende, Autoren | Literatur auswerten, Zitate nach Markdown, Literaturangaben | Export, Bibliothek, Metadaten |
| Wissensarbeiter mit Notizsystem | Fachartikel und Berichte lesen, Erkenntnisse in den eigenen Vault | Live-Export, Rücksprung-Links |
| Entwickler und Admins | Spezifikationen, Handbücher, Agenten werten Dokumente aus | Suche, MCP, Befehl `amiscara-annotate` |
| Vereine und kleine Teams | Protokolle und eigene Vorlagen gemeinsam kommentieren über Nextcloud | Geteilte Bibliothek, Kommentar-Threads |
| Linux-Nutzer | Annotationsprogramm für Linux | Desktop ab V2 |

## 3. Begriffe

Die Oberfläche verwendet nur diese Begriffe und keine Synonyme.

| Begriff | Bedeutung |
|---|---|
| **Dokument** | Ein PDF, das Amiscara Annotate kennt. Wird über eine eigene Kennung erkannt, auch wenn es umbenannt oder verschoben wird. |
| **Fassung** | Ein bestimmter Stand der Datei eines Dokuments. Einbetten, Formulare und Änderungen durch andere Programme erzeugen neue Fassungen. |
| **Bibliothek** | Ein Ordner mit Dokumenten und Unterordnern, den die App verwaltet. Enthält den Ordner `Amiscara Annotate` mit den Begleitdaten. |
| **Einzeldokument** | Ein PDF außerhalb jeder Bibliothek. Seine Begleitdaten liegen im Datenordner der App und synchronisieren nicht. |
| **Begleitdaten** | Alles, was die App zu einem Dokument speichert: Annotationen, Lesezeichen, Lesestelle, Auszüge, Lerndaten. |
| **Änderungsdatei** | Datei, in die ein Gerät seine Änderungen an einer Bibliothek schreibt (technisch: Log). Jedes Gerät hat eigene Änderungsdateien. |
| **Lesestelle** | Wo der Nutzer in einem Dokument zuletzt gelesen hat, über alle Geräte. |
| **Annotation** | Eine Markierung, Notiz, Zeichnung, Form oder ein Stempel auf einer Seite. |
| **Markierung** | Annotation an einer Textstelle: Hervorheben, Unterstreichen, Durchstreichen, Wellenlinie. Trägt das markierte Zitat. |
| **Notiz** | Text in Markdown an einer Annotation oder frei auf der Seite. |
| **Zeichnung** | Freihand-Strich mit Stift oder Marker. |
| **Farbbedeutung** | Was eine Farbe in einer Bibliothek heißt, z. B. „Gelb = wichtig, Rot = Widerspruch“. |
| **Kommentar-Thread** | Notiz mit Antworten mehrerer Personen und dem Status erledigt (V1). |
| **Rücksprung-Link** | Link aus einem Export, einer Karteikarte oder einer KI-Antwort zurück an die Stelle im PDF. |
| **Rücklink** | Verweis zwischen zwei Annotationen, an beiden Enden sichtbar. |
| **Auszug** | Eine Stelle, die in ein Lernprojekt übernommen wurde: eine Markierung oder ein Bildausschnitt. Bleibt mit der Stelle verbunden. |
| **Lernprojekt** | Sammlung von Auszügen aus einem oder mehreren Dokumenten einer Bibliothek, mit Leinwand, Mindmap und Karteikarten. |
| **Leinwand** | Freie Fläche eines Lernprojekts, auf der Auszüge und Notizen angeordnet und verbunden werden. Eine Mindmap ist eine Leinwand mit Baum-Layout. |
| **Karteikarte** | Frage und Antwort, Lückentext oder Bild mit verdeckten Teilen, meist aus einem Auszug. Wird nach Plan wiederholt. |
| **Wiederholung** | Die tägliche Abfrage fälliger Karteikarten. |
| **Lerndaten** | Lernprojekte, Leinwände, Karteikarten und Bewertungen. |
| **Einbetten** | Annotationen als echte PDF-Annotationen ins PDF schreiben, damit andere Programme sie sehen. |
| **Einbett-Gerät** | Das eine Gerät einer Bibliothek, das einbettet. |
| **Export** | Annotationen als Markdown, XFDF, JSON oder PDF ausgeben. **Live-Export** schreibt bei jeder Änderung neu. |
| **Vorschlag** | Annotation, Auszug oder Karteikarte, die eine KI oder ein Agent angelegt hat und die noch angenommen werden muss. |
| **Agentenrecht** | Was ein Agent über MCP in einer Bibliothek darf: Keine, Lesen oder Vorschlagen. |
| **Agenten-Protokoll** | Liste aller Zugriffe von Agenten, im Datenordner der App. |
| **Gerät** | Eine Installation der App. Jedes Gerät hat eine zufällige Kennung und einen Anzeigenamen. |

## 4. Personen und Rechte

Amiscara Annotate hat keine Konten. Wer die App benutzt, ist der Nutzer.

### 4.1 Autor

Jede Annotation trägt einen Autor: den Namen, den der Nutzer in den
Einstellungen hinterlegt, und das Gerät. Das Namensfeld ist beim ersten Start
leer; ohne Namen steht „Ich“ in der eigenen Ansicht und nichts in der Datei. In
einer geteilten Bibliothek sieht man, wer was markiert hat, und kann nach Person
filtern. Beim ersten Öffnen einer Bibliothek mit Annotationen anderer Personen
zeigt die App einmal: „Andere Personen mit Zugriff auf diesen Ordner sehen Ihren
Autornamen und Ihre Annotationen.“

Ändern darf jeder, der Schreibzugriff auf den Ordner hat. Eine Rechteverwaltung
zwischen Personen gibt es nicht, das regelt die Ordnerfreigabe (zum Beispiel in
Nextcloud nur lesen).

### 4.2 Agenten und KI

Agenten greifen über den MCP-Server der Mac-App zu (Download-Version, siehe
Umsetzungsplan V1.4), ab V2 auch der Desktop-App für Windows und Linux. Die
Version aus dem Mac App Store, die iPad- und die iPhone-App haben keinen
MCP-Zugang, auch nicht über einen Mac im selben Netz. Rechte
gelten je Bibliothek und liegen in den Einstellungen der App, nie im
Bibliotheksordner. Ein Agent kann seine Rechte so nicht selbst erhöhen, und eine
fremde Bibliothek bringt keine Rechte mit.

| Agentenrecht | Darf |
|---|---|
| **Keine** (Standard) | nichts, die Bibliothek ist für Agenten unsichtbar |
| **Lesen** | Dokumente auflisten, Text, Annotationen und Auszüge lesen, suchen, Export als Antwort abrufen |
| **Vorschlagen** | wie Lesen, dazu Vorschläge für Annotationen, Auszüge und Karteikarten anlegen, in Grenzen (Datenkonzept 9) |

Ein Recht, Annotationen ohne Annahme zu schreiben oder zu löschen, gibt es
nicht. Jeder Zugriff landet im Agenten-Protokoll.

Für KI-Anbieter gilt je Bibliothek eine **KI-Regel**: alle eingerichteten
Anbieter, nur lokale Anbieter oder keine KI. Lokal heißt: Modell auf diesem
Gerät (Apple-Modelle, Ollama oder LM Studio unter einer Adresse auf diesem
Rechner).

- Steht eine Bibliothek auf „nur lokal“ oder „keine KI“, sind Agentenrechte dort gesperrt. Ein Agent ist meist ein Modell in der Cloud, und Lesen würde die Regel umgehen.
- Eine Bibliothek kann als Vorgabe eine **KI-Obergrenze** tragen, zum Beispiel „nur lokal“ für eine geteilte Vereinsbibliothek. Sie schränkt die Regel jedes Geräts ein, erweitern kann sie nie.
- Bevor ein Anbieter zum ersten Mal Text bekommt, stimmt der Nutzer ausdrücklich zu: welcher Anbieter, welche Daten, wofür. Betrifft eine Anfrage Annotationen anderer Personen, weist die App darauf hin.

## 5. Status

**Annotation:** Aktiv oder Gelöscht (30 Tage im Papierkorb, danach endgültig
gelöscht). Daneben **Verwaist**: Die Textstelle wurde in einer neuen Fassung
nicht mehr gefunden (6.7). Vorschläge sind eigene Objekte mit den Status offen,
angenommen und abgelehnt.

**Dokument:** Bekannt, Neue Fassung (Annotationen werden neu verankert), Kopie
(zweite Datei desselben Dokuments, der Nutzer entscheidet) und Fehlt (Datei
nicht mehr da, Begleitdaten bleiben). Die Regeln stehen im Datenkonzept,
Abschnitt 4.

**Karteikarte:** Neu, Lernen, Wiederholen. Daneben Ausgesetzt. Der Lernstand
folgt dem FSRS-Verfahren (Stabilität, Schwierigkeit, nächster Termin).

## 6. Abläufe

### 6.1 Erster Start

1. Auf dem Mac fragt die App, ob sie Standard-Programm für PDF werden soll. Auf iPad und iPhone gibt es diese Wahl nicht, dort öffnet man PDFs über die Dateien-App und das Teilen-Menü.
2. Sie schlägt eine Bibliothek vor: auf Apple-Geräten ein Ordner in iCloud Drive, sonst im Dokumente-Ordner. Ein anderer Ordner lässt sich wählen, auch ein bestehender mit PDFs.
3. Optional einen Autornamen eintragen.
4. Ein Beispieldokument zeigt die Werkzeuge. Keine Anmeldung, kein Konto.

### 6.2 Lesen und markieren

1. Dokument öffnen, die App steht an der Lesestelle dieses Geräts. War der Nutzer zuletzt auf einem anderen Gerät weiter, bietet sie „Weiterlesen auf Seite …“ an.
2. Text auswählen, im Menü Farbe oder Art wählen. Auf dem iPad mit Pencil: Marker-Werkzeug über den Text ziehen, die Markierung rastet am Text ein.
3. Zu jeder Annotation lässt sich eine Notiz schreiben.
4. Jede Änderung steht sofort in der Änderungsdatei des Geräts. Es gibt kein „Speichern“ für Annotationen.
5. Das PDF bleibt unverändert, bis der Nutzer einbettet (6.6).

### 6.3 Weiterlesen auf einem anderen Gerät

1. Mac und iPad nutzen dieselbe Bibliothek in iCloud Drive.
2. Auf dem Mac markiert der Nutzer drei Stellen. iCloud überträgt die Änderungsdatei des Macs.
3. Das iPad bemerkt die geänderte Datei, lädt sie bei Bedarf herunter und führt die Änderungen zusammen. Ist das Dokument offen, erscheinen die Markierungen ohne Neuladen.
4. Haben beide Geräte offline dieselbe Annotation geändert, gilt je Feld die spätere Änderung. Bei Notiztexten bleibt die ältere Fassung in der Änderungsdatei und wird an der Notiz als „Andere Fassung“ angeboten.
5. Liefert ein bekanntes Gerät sieben Tage lang nichts, weist die App darauf hin, dass der Ordner dort vielleicht nicht synchronisiert wird.

### 6.4 Export nach Markdown

1. In den Einstellungen der Bibliothek wird ein Exportziel gewählt, zum Beispiel ein Ordner im Obsidian-Vault, und eine Vorlage.
2. Live-Export an: Je Dokument entsteht eine Markdown-Datei mit Metadaten, Quellenangabe, allen Markierungen als Zitat mit Notiz, Seite, Farbbedeutung, Tags und einem Rücksprung-Link `amiscara-annotate://open?...`.
3. Bei jeder Änderung schreibt die App nur den Bereich zwischen `<!-- amiscara-annotate:begin -->` und `<!-- amiscara-annotate:end -->` neu. Text außerhalb bleibt erhalten.
4. Ein Exportziel gehört einem Gerät. Liegt der Vault in einem synchronisierten Ordner, exportiert nur dieses Gerät dorthin, die anderen bekommen die Datei über den Sync des Vaults.
5. Ein Klick auf den Link im Vault öffnet das Dokument an der Annotation.

### 6.5 Lernen

1. Der Nutzer legt ein Lernprojekt an, etwa „Statistik Klausur“, und ordnet ihm Dokumente zu.
2. Beim Lesen macht er aus einer Markierung oder einem Bildausschnitt einen Auszug (Kürzel oder Menü). Der Auszug erscheint auf der Leinwand des Projekts.
3. Auf der Leinwand ordnet er Auszüge, verbindet sie und schreibt eigene Notizen dazu. Die Mindmap ist mit dem Inhaltsverzeichnis vorbelegt.
4. Aus einem Auszug wird eine Karteikarte: Frage und Antwort oder Lückentext, bei dem die markierten Wörter die Lücke sind. Bei einem Auszug aus einem Bildausschnitt lassen sich Bildteile verdecken.
5. Die tägliche Wiederholung zeigt fällige Karteikarten. Bei jeder Karteikarte lässt sich die Stelle im PDF öffnen. Bewertet wird mit Nochmal, Schwer, Gut, Leicht.
6. Lerndaten synchronisieren wie Annotationen.

### 6.6 Einbetten ins PDF

1. „In PDF schreiben“ für ein Dokument. Je Bibliothek bettet nur das Einbett-Gerät ein, standardmäßig das Gerät, das die Bibliothek angelegt hat. Auf anderen Geräten heißt der Befehl „Als Kopie exportieren“, oder sie bitten das Einbett-Gerät, es beim nächsten Mal zu tun.
2. „Automatisch einbetten“ ist standardmäßig aus. Eingeschaltet bettet das Einbett-Gerät sofort ein, wenn ein Dokument geschlossen wird (Tab, Fenster, Hälfte, andere Datei in der Hälfte, Beenden auf dem Mac). Die Einstellung gilt für die ganze Bibliothek, umgeschaltet wird sie auf dem Einbett-Gerät.
3. Die App hängt die Annotationen als inkrementelles Update an das PDF an. Der ursprüngliche Inhalt bleibt Byte für Byte erhalten. Die neue Fassung gilt auf allen Geräten als bekannt und löst keine Neu-Verankerung aus.
4. Zurücknehmen lässt sich das Update, solange niemand die Datei danach geändert hat. Sonst entfernt die App ihre Annotationen in einem weiteren Update.
5. Eingebettete Annotationen tragen eine Kennung, über die die App sie beim nächsten Öffnen ihren Begleitdaten zuordnet. Doppelte Annotationen entstehen so nicht.
6. Was das PDF-Format nicht abbilden kann (Auszüge, Lerndaten, Rücklinks, Farbbedeutung), bleibt nur in den Begleitdaten.
7. Ist das PDF schreibgeschützt oder signiert, bettet die App nicht ein und bietet einen Export als Kopie an.

### 6.7 PDF wurde von außen geändert

1. Die App erkennt eine neue Fassung über die Kennung im PDF, den Ort, die Dokument-ID oder den Text-Fingerabdruck, obwohl der Inhalt sich geändert hat.
2. Sie verankert jede Markierung neu: zuerst über Seite und Position, dann über das Zitat und den Text davor und danach. Der neue Anker gilt für diese Fassung, die alte Fassung behält ihren.
3. Markierungen, deren Text nicht mehr gefunden wird, werden **verwaist**: Sie erscheinen in einer Liste und lassen sich von Hand neu setzen oder löschen.

### 6.8 KI fragen

1. Der Nutzer stellt in der Seitenleiste eine Frage zum Dokument oder zum Lernprojekt.
2. Beim ersten Mal stimmt er der Weitergabe an den gewählten Anbieter zu. Bei jeder Anfrage an einen Anbieter außerhalb des Geräts zeigt die App, welcher Text gesendet wird.
3. Die Antwort zitiert Stellen mit Seitenangabe, ein Klick springt hin.
4. „Karteikarten vorschlagen“ oder „Definitionen markieren“ legt Vorschläge an. Sie erscheinen gestrichelt im PDF und auf der Leinwand und werden einzeln oder gesammelt angenommen. Angenommene Vorschläge bleiben als KI-erzeugt gekennzeichnet.
5. Verbietet das PDF das Kopieren von Inhalt, bietet die App keine KI-Funktionen für dieses Dokument an.

### 6.9 Agent arbeitet mit der Bibliothek

1. Der Nutzer gibt einer Bibliothek das Agentenrecht „Vorschlagen“ und trägt die Mac-App als MCP-Server im Agenten ein (Einstellungen zeigen die Konfiguration zum Kopieren).
2. Der Agent sucht in der Bibliothek, liest Text und Annotationen und legt Vorschläge an.
3. In der App erscheinen die Vorschläge mit Hinweis auf den Agenten, auch auf dem iPad. Der Nutzer nimmt sie an oder lehnt sie ab.

### 6.10 Geteilte Bibliothek (V1)

1. Eine Nextcloud-Freigabe wird auf zwei Rechnern eingebunden und in der App als Bibliothek geöffnet.
2. Jede Person schreibt in die Änderungsdatei ihres Geräts. Die App zeigt Annotationen beider mit Autor.
3. Kommentar-Threads erlauben Antworten und „erledigt“.
4. Wer die Bibliothek angelegt hat, kann eine KI-Obergrenze setzen, etwa „nur lokal“.

## 7. Oberfläche

- **Bibliothek:** Seitenleiste mit Bibliotheken, Ordnern, Lernprojekten, Wiederholung und Tags. Rechts Raster oder Liste der Dokumente mit Lesestelle in Prozent.
- **Dokument:** Werkzeugleiste oben (Mac) oder schwebende Palette (iPad), Seitenleiste links (Miniaturen, Inhalt, Annotationen, Lesezeichen), rechts aufklappbar Notizen, KI und Lernprojekt.
- **Lernprojekt:** Leinwand mit Auszügen, Umschalter Leinwand, Mindmap, Karteikarten.
- **Wiederholung:** Vollbild, eine Karteikarte, darunter vier Knöpfe, Rücksprung-Link zur Stelle.
- **Einstellungen:** Allgemein, Bibliotheken (Ort, Einbett-Gerät, Export, KI-Regel, Agentenrecht), Werkzeuge, KI-Anbieter, Agenten, Sync, Erweitert.

Die Oberfläche folgt auf jeder Plattform deren Konventionen. Farben, Abstände
und Icons kommen aus dem gemeinsamen Design der Amiscara-Apps.

## 8. Stufenplan

| Stufe | Inhalt | Ergebnis |
|---|---|---|
| **MVP** | Mac und iPad: Lesen, Suchen, Annotieren, Bibliothek, Sync über Ordner, Markdown-Export mit Rücksprung-Link, Einbetten | Der Maintainer liest und markiert alle PDFs damit |
| **V1** | Lernen, KI, MCP und Befehl, Formulare und Unterschrift, Seiten, OCR, Scannen, direkter WebDAV-Zugang, geteilte Bibliothek mit Kommentar-Threads, iPhone | Vollständige Apple-Version, erste Veröffentlichung |
| **V2** | Windows und Linux mit allen Funktionen aus MVP und V1, soweit die Plattform es erlaubt | Desktop vollständig |
| **V3** | Android für Smartphone und Tablet | Alle Plattformen |

Kein Schritt vor V2 darf von der Desktop-Hülle abhängen. Kern, Datenformat und
Sync sind von Anfang an plattformneutral und werden auf allen Plattformen
getestet, auf denen der Kern läuft.

## 9. Risiken

| Kategorie | Risiko | Gegenmaßnahme |
|---|---|---|
| Technik | Die Engine rendert einzelne PDFs falsch oder langsam | Engine-Spike mit Testkorpus, Engine hinter einer Schnittstelle im Kern, Vergleichstests gegen eine zweite Engine |
| Technik | Neu-Verankerung nach geänderten PDFs schlägt fehl | Mehrfacher Anker (Position, Zitat, Kontext) je Fassung, verwaiste Annotationen gehen nicht verloren |
| Technik | Dateisync liefert Änderungsdateien verspätet, unvollständig oder gar nicht (versteckte Ordner, ausgelagerte Dateien in iCloud) | Sichtbarer Ordner, nur anhängen, Prüfsumme je Zeile, Download durch die Swift-Hülle, Sync-Prüfung mit Hinweis |
| Technik | Zwei Geräte schreiben in dieselbe Änderungsdatei (wiederhergestelltes Gerät) | Gerätekennung von Sicherungen ausgeschlossen, fortlaufende Nummer je Zeile, neue Kennung bei Widerspruch |
| Technik | Stiftgefühl auf dem iPad schlechter als bei spezialisierten Apps | PencilKit nutzen statt eigener Strichengine auf Apple, Spike in M1, Latenz messen |
| Plattform | App Review lehnt die App ab (MCP-Server, Dateizugriff, KI) | MCP nur in der Download-Version für den Mac, iPad-App ohne Server-Funktionen, Zustimmung je KI-Anbieter (Guideline 5.1.2) |
| Plattform | Mac-App-Store-Sandbox schränkt Bibliotheksordner ein | Vertrieb zuerst mit Developer ID, Store später mit Security-Scoped Bookmarks |
| Recht | Lizenz der Engine erzwingt eine Lizenz für die ganze App (AGPL) | PDFium (BSD-3) und lopdf (MIT) gewählt, MuPDF und Poppler ausgeschlossen; Lizenztexte aller Bibliotheken in der App |
| Recht | Urheberrecht: KI-Anbieter und Exporte bekommen Text aus fremden Werken | Zustimmung und Anzeige vor dem Senden, KI-Regel je Bibliothek, Rechte-Flags des PDFs werden für Export, KI und MCP beachtet, Quellenangabe im Export |
| Recht | DSGVO in geteilten Bibliotheken: Autornamen, Löschen | Autorname leer ab Werk, keine Gerätenamen in Dateien, Hinweis beim Öffnen, Inhalte gelöschter Objekte verschwinden beim Verdichten |
| Recht | Kennzeichnung KI-erzeugter Inhalte (EU AI Act, Art. 50) | Herkunft bleibt nach dem Annehmen erhalten, Export und Einbetten kennzeichnen sie |
| Datenrecht | Bedingungen der KI-Abos (Claude Code, Sign in with ChatGPT) | Claude Code nur als Aufruf des vom Nutzer installierten, unveränderten Programms, nur als Build-Option und nie in Store-Builds; Sign in with ChatGPT nach dessen Bedingungen mit PKCE |
| Reputation | Annotationen gehen bei einem Fehler oder einem gelöschten Ordner verloren | Nur anhängende Änderungsdateien, Papierkorb, tägliche Sicherung des zusammengeführten Stands im Datenordner |
| Reputation | Kostenlos ohne Geschäftsmodell, Pflege hängt an einer Person | Open Source, offene Formate: Daten bleiben auch ohne die App nutzbar |

## 10. Offene Fragen

- Wie die Schnittstelle zu Amiscara Writer im Einzelnen aussieht. Zuerst kommt der Rückweg des Lektorats: Ein Druck-PDF aus Writer wird in Annotate markiert und kommentiert, und die Anmerkungen landen an der passenden Szene im Manuskript. Dafür muss Writer Szenen im PDF kennzeichnen (zum Beispiel über benannte Ziele), und Annotate liefert die Annotationen mit dieser Kennung im offenen Format. Der umgekehrte Weg (Auszüge aus Quellen nach Writer) kommt später. Datenformat und Übergabe werden vor V1.4 festgelegt, zusammen mit dem Konzept von Writer.

Entschieden am 2026-11-21:

- Mindestversionen macOS 15 und iPadOS 18. Apple-Modelle auf dem Gerät nur dort, wo das System sie anbietet.
- Die Mac-App gibt es als Download und zusätzlich im Mac App Store. Die Store-Version läuft in der Sandbox und hat keinen MCP-Server, keinen Befehl `amiscara-annotate` und kein Claude Code.
- iPad und iPhone bekommen keinen MCP-Zugang.
- „Automatisch einbetten“ ist standardmäßig aus.
- Die KI-Schicht ist eine eigene Kopie aus Amiscara Edit, keine gemeinsame Crate.
- Markierungen vom reMarkable werden in Annotate eingelesen (V1.6). Das bestehende Auswerte-Skript bleibt bis dahin eigenständig.
