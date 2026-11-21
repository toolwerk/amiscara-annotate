# Amiscara Annotate: Funktionsliste

Version 0.2, Stand 2026-11-21.

Diese Liste ordnet jede Funktion einer Stufe zu. Wie die Funktionen im Alltag
zusammenspielen, beschreibt das [fachliche Konzept](konzept.md), wo die Daten
liegen das [Datenkonzept](datenkonzept.md), in welcher Reihenfolge gebaut wird
der [Umsetzungsplan](umsetzungsplan.md). Grundlage ist eine Marktrecherche zu
bestehenden PDF-Werkzeugen und ein Vergleich der PDF-Engines
([Engine-Spike](../spikes/engines/README.md)). Was die Prüfung von Version 0.1
geändert hat, steht im [Prüfbericht](pruefbericht.md).

## Entscheidungen

- **Plattformen:** Mac, iPad, iPhone, Windows, Linux und Android. Reihenfolge: Mac und iPad zuerst, bis sie im Alltag tragen, dann iPhone, dann Windows und Linux, zuletzt Android.
- **Umfang:** Lesen und Annotieren als Kern, dazu Lernen (Auszüge, Leinwand, Mindmap, Karteikarten). PDF-Text und -Bilder bearbeiten und Office-Konvertierung gehören nicht dazu.
- **Preis:** kostenlos, ohne Abo, ohne Konto, ohne eigenen Server, ohne Telemetrie.
- **Annotationen gehören dem Nutzer:** Sie liegen in einem offenen Format (W3C Web Annotation als JSON) neben den PDFs und lassen sich jederzeit ins PDF schreiben. Das PDF selbst bleibt unverändert, bis man es anders will.
- **Sync über Dateien:** Eine Bibliothek ist ein Ordner. Synchronisiert wird über das, was den Ordner ohnehin abgleicht (iCloud Drive, Nextcloud, Syncthing), ab V1 auch über den direkten WebDAV-Zugang der App. Die Begleitdaten liegen im sichtbaren Unterordner `Amiscara Annotate`. Jedes Gerät schreibt eigene Änderungsdateien, deshalb entstehen keine Konfliktkopien.
- **KI:** optional und austauschbar. Lokale Modelle, Apple-Modelle auf dem Gerät, eigener API-Schlüssel oder ein bestehendes Abo. Ohne eingerichteten Anbieter keine KI-Oberfläche und kein Netzwerkzugriff.
- **Agenten:** Die Mac-App (Download-Version) und ab V2 die Desktop-App sind MCP-Server für die eigenen Bibliotheken, mit Agentenrechten je Bibliothek. Alles, was ein Agent anlegt, ist ein Vorschlag.
- **Engine:** PDFium für Rendern, Text, Suche und Formulare auf allen Plattformen, lopdf zum Einbetten der Annotationen. Ergebnis des Engine-Spikes, siehe [Umsetzungsplan](umsetzungsplan.md), Abschnitt 2.
- **Lizenz:** MIT. Passt zu allen gewählten Bibliotheken und zu beiden App Stores.

**Stufen**

- **MVP**: Mac und iPad, Lesen, Suchen, Annotieren, Bibliothek, Sync, Markdown-Export, Einbetten
- **V1**: Lernen, KI, Agenten, Formulare und Unterschrift, Seiten, OCR, Scannen, WebDAV, geteilte Bibliothek, iPhone
- **V2**: Windows und Linux
- **V3**: Android
- **Später**: sinnvoll, aber nicht geplant
- **Nein**: bewusst nicht vorgesehen

**Technische Grundlage:** Rust-Kern in einem Cargo-Workspace (Edition 2024),
SwiftUI auf Mac, iPad und iPhone über UniFFI, Tauri 2 mit Svelte 5 auf Windows
und Linux, Kotlin mit Compose über UniFFI auf Android. PDF-Engine nach dem
Ergebnis des Engine-Spikes: PDFium über `pdfium-render`, lopdf zum Schreiben.

---

## 1. Öffnen und Lesen

| Funktion | Stufe | Umsetzung |
|---|---|---|
| PDF öffnen aus Finder, Dateien-App, Teilen-Menü, Drag-and-drop | MVP | Auf dem Mac Standard-Programm für PDF auf Wunsch, Frage beim ersten Start. iPadOS kennt kein Standard-Programm für PDF |
| Fortlaufendes Scrollen vertikal und horizontal, Einzelseite, Doppelseite, Doppelseite mit Deckblatt | MVP | Darstellung je Dokument gemerkt |
| Zoom: Seitenbreite, ganze Seite, frei, Pinch und Trackpad | MVP | Kacheln in mehreren Auflösungen, scharf bei jedem Zoom |
| Themes hell, dunkel, Sepia, Nachtmodus mit invertierten Seiten | MVP | Invertierung schont Bilder (nur Text und Flächen) |
| Seitenleiste mit Seitenminiaturen, Inhaltsverzeichnis, Annotationen, Lesezeichen | MVP | |
| Lesestelle je Dokument, auf allen Geräten | MVP | Teil der Begleitdaten, siehe Datenkonzept |
| Tabs (Mac, iPad) und mehrere Fenster | MVP | |
| Zwei Dokumente oder zwei Stellen desselben Dokuments nebeneinander | MVP | iPad über Split View und eigene geteilte Ansicht |
| Links im PDF folgen, mit Zurück-Sprung | MVP | |
| Lesezeichen setzen und benennen | MVP | |
| Inhaltsverzeichnis anlegen und bearbeiten, wenn das PDF keins hat | V1 | Als Begleitdaten, ins PDF schreibbar |
| Lesemodus: Text neu umbrechen, auch bei zwei Spalten | Später | Hängt an guter Leserichtungs-Erkennung |
| Präsentationsmodus mit Laserpointer und Zeichnen auf der Folie | V1 | Externer Bildschirm am iPad |
| Vorlesen mit Systemstimmen, Wort-Hervorhebung | V1 | AVSpeechSynthesizer bzw. Plattform-TTS |
| Sehr große Pläne flüssig verschieben (Hand-Werkzeug) | MVP | Kacheln und Vorschau in niedriger Auflösung |
| EPUB lesen und annotieren | Später | Nur wenn die gewählte Engine es kann |
| Barrierefreiheit: VoiceOver, Dynamische Schrift in der Oberfläche, Tastatur vollständig | MVP | Seiteninhalt für Screenreader über die Textebene |

## 2. Suchen

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Suche im Dokument mit Trefferliste und Kontext | MVP | Groß- und Kleinschreibung, ganze Wörter, Umlaute tolerant |
| Suche in der ganzen Bibliothek, auch in Annotationen und Notizen | MVP | Volltextindex im Cache (Tantivy), nur für Dateien, die auf dem Gerät vorhanden sind; Treffer nennen, was nicht durchsucht wurde |
| Suche in handschriftlichen Notizen | V1 | Erkennung über Plattform-APIs, Text in den Begleitdaten |
| Semantische Suche („wo ging es um Fristen?“) mit lokalem Modell | V1 | Embeddings auf dem Gerät (auf Apple über das System, ohne Download), Index im Cache |
| Filter nach Farbe, Typ, Autor, Tag, Datum | MVP | |

## 3. Annotieren

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Hervorheben, Unterstreichen, Durchstreichen, Wellenlinie | MVP | An Textauswahl gebunden, mit Textzitat als Anker |
| Farben frei wählbar, Farbpalette mit Bedeutung („Rot = Widerspruch“) | MVP | Bedeutung je Bibliothek, für Export und Filter |
| Notiz an einer Markierung, Pop-up-Notiz an beliebiger Stelle, Textfeld auf der Seite | MVP | Notiztext in Markdown |
| Freihand mit Stift, Marker, Füller, Radierer (ganzer Strich oder pixelgenau), Lasso | MVP | iPad: PencilKit; Glättung und Druck; Handballen erkennt das System. Nur Stiftarten, die überall und beim Einbetten gleich aussehen |
| Formen: Linie, Pfeil, Rechteck, Ellipse, Polygon, Wolke, Callout | MVP | |
| Formerkennung: krakelige Linie wird gerade, Kreis wird Kreis | V1 | Halten nach dem Zeichnen |
| Stempel (mitgeliefert und eigene aus Bild oder Text) | V1 | |
| Bild auf die Seite legen | V1 | |
| Tags an Annotationen | MVP | Für Filter, Export und Lernen |
| Rücklink von einer Annotation auf eine andere, auch in einem anderen Dokument | V1 | An beiden Enden sichtbar |
| Annotationen kopieren, verschieben, Farbe ändern, mehrere auf einmal | MVP | |
| Rückgängig und Wiederholen über die ganze Sitzung | MVP | |
| Anpassbare Werkzeugleiste und Werkzeugsätze (Stift-Favoriten) | MVP | iPad: schwebende Palette |
| Apple Pencil: Doppeltipp, Squeeze, Hover-Vorschau, Haptik | MVP | Systemverhalten, einstellbar |
| Handschrift in Text umwandeln | V1 | Plattform-Erkennung, Ergebnis als Notiz |
| Audio-Notiz an einer Stelle | Später | |
| Leerraum am Seitenrand für Notizen einfügen (Seite optisch verbreitern) | V1 | Nur in der Ansicht und den Begleitdaten, beim Einbetten als zusätzliche Fläche |
| Leere Notizseite zwischen zwei PDF-Seiten einfügen | V1 | |
| Vorhandene Annotationen im PDF anzeigen und bearbeiten | MVP | Werden beim ersten Öffnen in die Begleitdaten übernommen, Herkunft bleibt vermerkt |
| Kommentar-Threads mit Antworten, Status erledigt | V1 | Für geteilte Bibliotheken |

## 4. Bibliothek und Dateien

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Bibliothek als Ordner: lokal, iCloud Drive, über Dateien-App eingebundene Anbieter | MVP | Eine Bibliothek kennt nur ihre eigenen Unterordner. Begleitdaten im sichtbaren Ordner `Amiscara Annotate` |
| Mehrere Bibliotheken nebeneinander | MVP | |
| Einzelne PDFs außerhalb einer Bibliothek öffnen und annotieren | MVP | Begleitdaten im Datenordner der App, siehe Datenkonzept |
| Ansicht als Raster oder Liste, Sortieren, Farb-Tags, Favoriten, Zuletzt | MVP | |
| Ordner anlegen, umbenennen, verschieben, PDFs importieren | MVP | Änderungen von außen erkennt ein Dateibeobachter |
| Metadaten: Titel, Autoren, Jahr, DOI, Zitierschlüssel | V1 | Aus dem PDF gelesen, DOI-Abfrage nur auf Wunsch |
| Literaturangabe kopieren (BibTeX, CSL-JSON, APA) | V1 | |
| WebDAV und Nextcloud direkt in der App (ohne Dateien-App) | V1 | Für Linux, Windows und Android nötig, auf Apple optional |
| Offline verfügbar markieren | V1 | Bei direktem WebDAV |
| Papierkorb der App mit 30 Tagen | MVP | Gelöschte Annotationen wiederherstellbar |

## 5. Sync und Geräte

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Annotationen, Lesestelle, Lesezeichen und Lerndaten über den Bibliotheksordner synchron | MVP | Je Gerät eigene Änderungsdateien, Zusammenführen ohne Konfliktkopien, siehe Datenkonzept |
| Live-Aktualisierung, wenn ein anderes Gerät ändert | MVP | Auf Apple-Geräten über `NSFilePresenter` und Download ausgelagerter Dateien, sonst Dateibeobachter |
| Sync-Prüfung: Hinweis, wenn ein bekanntes Gerät sieben Tage nichts liefert | MVP | Siehe Datenkonzept 6.6 |
| Konfliktkopien von PDFs erkennen und als Kopie anbieten | MVP | Siehe Datenkonzept 4 |
| Anzeige, welches Gerät zuletzt geändert hat | MVP | |
| Übergabe zwischen Geräten (Handoff: auf dem iPad an derselben Stelle weiterlesen) | V1 | Apple Handoff, sonst über die Lesestelle |
| Geteilte Bibliothek mit mehreren Personen (Ordnerfreigabe in Nextcloud) | V1 | Autor je Annotation, Filter nach Person, Hinweis beim ersten Öffnen, KI-Obergrenze als Vorgabe |
| Echtzeit-Zusammenarbeit im selben Dokument | Später | Bräuchte einen Server |

## 6. Seiten

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Seiten drehen, löschen, umsortieren, einfügen (leer, aus Datei, aus Kamera) | V1 | Schreibt ein neues PDF, Begleitdaten werden umgezogen |
| Dokumente zusammenführen, Seiten extrahieren, aufteilen | V1 | |
| Scannen mit iPad und iPhone (VisionKit), Zuschneiden, Entzerren | V1 | |
| Scan vom iPhone direkt in die Mac-App (Continuity Camera) | V1 | |
| Seitenzahlen, Wasserzeichen, Bates-Nummern | Später | |

## 7. Formulare und Unterschrift

| Funktion | Stufe | Umsetzung |
|---|---|---|
| AcroForm-Felder ausfüllen: Text, Checkbox, Radio, Auswahl, Datum | V1 | Werte ins PDF schreiben, das ist hier gewollt |
| Formular ohne Felder: Text frei auf die Seite setzen | V1 | Textfeld-Annotation, beim Einbetten flach |
| Formular flach speichern | V1 | |
| Unterschrift zeichnen oder als Bild, speichern und wiederverwenden | V1 | Im Schlüsselbund bzw. Secret Store, nicht in der Bibliothek |
| Digitale Signatur mit Zertifikat (PAdES) | Später | |
| XFA-Formulare | Nein | Veraltet, Engines unterstützen es kaum |

## 8. Export und Teilen

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Annotationen als Markdown: Zitat, Notiz, Seite, Farbbedeutung, Tags, Rücksprung-Link, Quellenangabe | MVP | Vorlage anpassbar (Platzhalter), Standardvorlage für Obsidian. KI-erzeugte Annotationen gekennzeichnet |
| Live-Export in einen Ordner (z. B. Obsidian-Vault): Datei je Dokument wird bei jeder Änderung neu geschrieben | MVP | Nur der verwaltete Bereich wird neu geschrieben, Text außerhalb bleibt. Ein Exportziel gehört einem Gerät |
| Rechte-Flags des PDFs beachten: kein Export von Zitaten, keine KI, kein MCP-Text, wenn das PDF Kopieren verbietet | MVP | Lesen und Annotieren bleiben möglich |
| Rücksprung-Link aus dem Export: `amiscara-annotate://open?lib=…&doc=…&page=…&annot=…` | MVP | Öffnet das Dokument an der Annotation |
| PDF mit eingebetteten Annotationen exportieren oder Original aktualisieren | MVP | Inkrementelles Speichern mit lopdf. Das Original schreibt nur das Einbett-Gerät der Bibliothek, andere Geräte exportieren als Kopie. Automatisch einbetten standardmäßig aus |
| Nur annotierte Seiten als PDF | V1 | |
| XFDF importieren und exportieren | V1 | Austausch mit anderen PDF-Programmen |
| W3C Web Annotation (JSON-LD) exportieren | MVP | Das ist ohnehin das Speicherformat |
| HTML-Zusammenfassung zum Teilen | V1 | |
| Freihand im Markdown-Export als Bild (Ausschnitt der Seite) | V1 | |
| Karteikarten nach Anki exportieren (`.apkg`) | V1 | |

## 9. Lernen

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Auszug: Markierung oder Bildausschnitt wird Teil eines Lernprojekts, mit Rücksprung-Link | V1 | Ein Auszug ist Element auf der Leinwand und Grundlage für Karteikarten |
| Lernprojekt über mehrere Dokumente einer Bibliothek | V1 | Objekt in den Änderungsdateien der Bibliothek |
| Leinwand: Auszüge frei anordnen, gruppieren, verbinden, eigene Notizen dazu | V1 | Unendliche Fläche, Zoom; Klick auf Auszug springt ins PDF |
| Mindmap aus Auszügen, automatisch nach Inhaltsverzeichnis vorbelegt | V1 | Leinwand mit Baum-Layout |
| Karteikarten aus Auszügen: Frage und Antwort, Lückentext aus Markierung | V1 | Lückentext per Tastenkürzel aus markierter Stelle |
| Wiederholen nach FSRS mit täglicher Übersicht | V1 | Bewertungen je Karteikarte in den Begleitdaten, auf allen Geräten |
| Karteikarten mit Bildausschnitt und Verdecken von Bildteilen (Beschriftungen in Grafiken) | V1 | |
| Lernstatistik: fällige Karteikarten, Behaltensquote | V1 | |
| Quiz zu einem Kapitel durch KI | V1 | Ergebnis als Vorschlag, siehe KI |
| Audio-Aufnahme synchron zu Notizen | Später | |

## 10. KI

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Fragen an das Dokument mit Quellenangaben, Klick springt zur Fundstelle | V1 | Antworten zitieren Seiten und Textstellen |
| Fragen an mehrere Dokumente oder die ganze Bibliothek | V1 | Abruf über den lokalen semantischen Index |
| Zusammenfassen: Dokument, Kapitel, Auswahl, eigene Annotationen | V1 | |
| Erklären und Übersetzen der Auswahl | V1 | |
| Ganzes PDF übersetzen | Später | |
| Karteikarten und Quizfragen vorschlagen | V1 | Landen als Vorschläge, nichts entsteht ohne Annahme. Angenommenes bleibt als KI-erzeugt gekennzeichnet |
| Markierungen vorschlagen („markiere Definitionen gelb“) | V1 | Als Vorschläge sichtbar, einzeln oder gesamt annehmen |
| Aktionen als Markdown-Dateien (Prompt mit Front Matter) | V1 | Format wie bei Amiscara Edit |
| Anbieter: Apple-Modelle auf dem Gerät, Ollama, LM Studio, API-Schlüssel (Anthropic, OpenAI), Sign in with ChatGPT | V1 | Schnittstelle aus Amiscara Edit, dem Markdown-Editor der Familie, als eigene Kopie übernommen. Apple-Modelle nur, wo das Gerät sie anbietet (ab iPadOS und macOS 26) |
| Claude über ein bestehendes Claude-Abo (Claude Code) | V1 | Nur Aufruf des vom Nutzer installierten, unveränderten Programms, nur als Build-Option, nie in Store-Builds, im Release aus bis zur Bestätigung durch Anthropic |
| KI-Regel je Bibliothek: alle, nur lokal oder keine KI; „nur lokal“ und „keine KI“ sperren Agentenrechte | V1 | KI-Obergrenze als Vorgabe einer geteilten Bibliothek, nur einschränkend |
| Zustimmung je Anbieter vor der ersten Weitergabe | V1 | Wer, welche Daten, wofür |
| Vor dem Senden anzeigen, welcher Text gesendet wird | V1 | |

## 11. Agenten, Automatisierung

| Funktion | Stufe | Umsetzung |
|---|---|---|
| MCP-Server der Mac-App: Bibliothek auflisten, Text lesen, Annotationen lesen, suchen, Export als Antwort | V1 | Nur in der Download-Version. Streamable HTTP auf 127.0.0.1 mit Token. Agentenrechte je Bibliothek: Keine, Lesen, Vorschlagen |
| Agent legt Annotationen und Karteikarten an | V1 | Immer als Vorschlag, Mensch nimmt an. Begrenzt in Zahl und Größe |
| Befehl `amiscara-annotate`: export, search, list, embed | V1 | Spricht mit der laufenden App und hat dieselben Rechte wie ein Agent oder ausdrücklich „wie Nutzer“; dient auch als stdio-Brücke für MCP |
| Kurzbefehle (Shortcuts) und App Intents | V1 | |
| Stream-Deck-Aktionen (Werkzeug wählen, Farbe, Seite) | Später | Linie der Stream-Deck-Plugins |
| URL-Schema für Öffnen, Suchen, Export | MVP | Auch Ziel der Rücksprung-Links |

## 12. Sicherheit und Datenschutz

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Passwortgeschützte PDFs öffnen | MVP | Passwort optional im Schlüsselbund |
| PDF mit Passwort versehen | V1 | |
| Schwärzen (Text und Bild wirklich entfernen) | Später | Muss Inhalt aus dem PDF löschen, nicht nur überdecken |
| Keine Telemetrie, keine Konten, kein eigener Server | MVP | |
| Fehlerberichte nur auf ausdrücklichen Wunsch, mit Vorschau | MVP | |

## 13. OCR

| Funktion | Stufe | Umsetzung |
|---|---|---|
| Texterkennung für Scans, Ergebnis als unsichtbare Textebene im PDF oder nur in den Begleitdaten | V1 | Apple: Vision; Windows: Windows.Media.Ocr; Linux und Android: Tesseract bzw. ML Kit |
| Erkennung automatisch beim Import, abschaltbar | V1 | |

## 14. Plattformen

| Plattform | Stufe | Hülle |
|---|---|---|
| Mac (ab macOS 15) | MVP | SwiftUI, UniFFI, Developer ID, Sparkle; ab V1.6 zusätzlich Mac App Store ohne MCP-Server, Befehl und Claude Code |
| iPad (ab iPadOS 18) | MVP | SwiftUI, UniFFI, App Store |
| iPhone | V1 | Gleiche App wie iPad, angepasste Oberfläche |
| Windows 11 | V2 | Tauri 2, Svelte 5 |
| Linux (Flatpak, AppImage) | V2 | Tauri 2, Svelte 5 |
| Android (Smartphone, Tablet, Stift) | V3 | Kotlin, Compose, UniFFI |
| Web | Nein | Kein Server vorgesehen |
| Vision Pro | Später | |

## 15. Bewusst nicht vorgesehen

| Funktion | Stufe | Grund |
|---|---|---|
| PDF-Text und -Bilder bearbeiten | Nein | Außerhalb des Umfangs, Engines dafür sind schwach |
| Konvertieren nach und aus Word, Excel, PowerPoint | Nein | Außerhalb des Umfangs |
| Eigene Cloud, Konto, Abo | Nein | Widerspricht dem Grundsatz „Dateien gehören dem Nutzer“ |
| Messwerkzeuge für Baupläne | Später | Eigene Zielgruppe |
| Dokumentvergleich | Später | |
| PDF/A-Prüfung, Barrierefreiheits-Tagging | Später | |

## Offene Fragen

- Datenformat und Übergabe der Schnittstelle zu Amiscara Writer (zuerst Lektorat am Druck-PDF zurück an die Szene), siehe Konzept, Abschnitt 10.
