# Amiscara Annotate: Datenkonzept

Version 0.2, Stand 2026-11-24.

Dieses Konzept beschreibt, welche Daten Amiscara Annotate speichert, in
welchem Format, wo sie liegen, wie sie zwischen Geräten synchronisieren und wann
sie wieder verschwinden. Es baut auf dem [fachlichen Konzept](konzept.md) und
der [Funktionsliste](features.md) auf. Amiscara Annotate betreibt keinen Server
und hat keine Konten. Alle Daten liegen auf den Geräten des Nutzers und in
Ordnern, die er selbst wählt. Was die Prüfung von Version 0.1 geändert hat,
steht im [Prüfbericht](pruefbericht.md).

## 1. Grundsätze

1. **PDFs werden nur in festen Fällen geschrieben:** beim Einbetten, beim Ausfüllen von Formularen, beim Bearbeiten von Seiten, beim Einfügen einer OCR-Textebene, beim Setzen eines Passworts und beim Schreiben eines Inhaltsverzeichnisses. Dann nur durch inkrementelles Speichern oder als neue Datei.
2. **Offene Formate.** Annotationen sind W3C Web Annotations in JSON. Wer die App nicht mehr nutzt, kann seine Daten mit jedem JSON-Werkzeug lesen.
3. **Ein Schreiber je Datei.** Jedes Gerät hängt seine Änderungen nur an seine eigenen Dateien an. Kein Gerät schreibt je in die Datei eines anderen, und keine Datei hat zwei Schreiber. Ein Dateisync erzeugt dadurch keine Konfliktkopien.
4. **Der Kern kennt keine Plattformpfade und keine Plattform-APIs für Dateien.** Die Hülle übergibt die Ordner und stellt auf Apple-Geräten den Dateizugriff selbst bereit (Abschnitt 6.4).
5. **Alles im Cache ist neu aufbaubar.** Was verloren gehen darf, liegt im Cache, sonst nirgends.

## 2. Speicherorte

| Ort | Inhalt | Synchronisiert |
|---|---|---|
| Bibliotheksordner, Unterordner `Amiscara Annotate/` | Begleitdaten aller Dokumente der Bibliothek, Lernprojekte, Bildausschnitte | über den Ordner (iCloud Drive, Nextcloud, Syncthing) oder ab V1 über den direkten WebDAV-Zugang der App |
| Datenordner der App | Einstellungen, Liste der Bibliotheken, Gerätekennung, Begleitdaten von Einzeldokumenten, Agenten-Protokoll, Sicherungen | nein |
| Cache der App | Seitenkacheln, Miniaturen, Volltextindex, semantischer Index, lokaler Stand | nein |
| Schlüsselbund bzw. Secret Store | API-Schlüssel, PDF-Passwörter, Unterschriften, WebDAV-Zugänge | nein (iCloud-Schlüsselbund auf Wunsch) |

| Art | Mac | iPad, iPhone | Windows | Linux | Android |
|---|---|---|---|---|---|
| Daten | `~/Library/Application Support/net.staude.amiscara.annotate/` | App-Container, `Application Support` | `%LOCALAPPDATA%\net.staude.amiscara.annotate\Data\` | `$XDG_DATA_HOME/net.staude.amiscara.annotate/` | interner App-Speicher `files/` |
| Cache | `~/Library/Caches/net.staude.amiscara.annotate/` | App-Container, `Caches` | `%LOCALAPPDATA%\net.staude.amiscara.annotate\Cache\` | `$XDG_CACHE_HOME/net.staude.amiscara.annotate/` | `cache/` |
| Konfiguration | im Datenordner, `settings.toml` | im Datenordner | im Datenordner | `$XDG_CONFIG_HOME/amiscara-annotate/settings.toml` | im Datenordner |

Auf Apple-Geräten merkt sich die App Bibliotheksordner außerhalb ihres
Containers über Security-Scoped Bookmarks, unter Android über das Storage
Access Framework (persistente URI-Rechte).

## 3. Aufbau einer Bibliothek

```
Bibliothek/
├── Statistik/Skript Kapitel 1.pdf
├── Statistik/Übungsblatt 3.pdf
├── Fachartikel/....pdf
└── Amiscara Annotate/
    ├── library.json                     Kennung und Formatversion, nach dem Anlegen unveränderlich
    ├── LIESMICH.txt                     kurze Erklärung, was der Ordner ist und dass er nicht gelöscht werden sollte
    ├── devices/<geraet>.json            Plattform, Formatversion, zuletzt aktiv (Datum), Vorgängerkennung, nur das Gerät selbst schreibt
    ├── log/<geraet>/<jjjj-mm>.jsonl     Änderungsdateien dieses Geräts, nur anhängen
    ├── log/<geraet>/adopted-<pruefsumme>.jsonl  übernommene Zeilen einer eigenen Konfliktkopie (6.5), einmal geschrieben
    ├── state/<geraet>.jsonl.zst         verdichteter Stand dieses Geräts (Abschnitt 7), nur das Gerät selbst schreibt
    └── assets/<sha256>.<ext>            Bildausschnitte, Stempel, Bilder auf Seiten
```

- **Der Ordner ist sichtbar.** Versteckte Ordner synchronisiert der Nextcloud-Client je nach Einstellung nicht, und die Dateien-App blendet sie aus. Ein sichtbarer Ordner synchronisiert mit jedem Dienst. Die App erkennt ihn an `library.json` und zeigt ihn in der Bibliothek nicht als Ordner mit Dokumenten an.
- `library.json` entsteht beim Anlegen der Bibliothek und wird danach nie mehr geschrieben. Angelegt wird die Bibliothek mit dem ersten Schreiben eines Geräts, aber nur in einem Begleitordner ohne Geräteeinträge und Logs, oder auf ausdrücklichen Wunsch in der Ansicht „Sync“ (#193). Liegen dort schon Geräteeinträge oder Logs, ist `library.json` unterwegs oder verloren: Das Gerät wartet dann auf sie, zeigt die Markierungen aller Geräte und schreibt seine Logs und seinen Geräteeintrag ohne sie; nur die Vorgaben der Bibliothek (unten) warten auf die Kennung. Ein Begleitordner kann so eine Weile ohne `library.json` bestehen; das Format der Dateien bleibt. Sie enthält eine Zeile `{"v":1,"id":"<uuid>"}`: die Formatversion der Bibliothek (Abschnitt 16) und ihre Kennung (UUIDv7 ohne `urn:uuid:`). Vorgaben der Bibliothek (Farbbedeutungen, KI-Obergrenze, Einbett-Gerät) stehen als Änderungen vom Typ `library` in den Logs.
- **`library.json` entsteht exklusiv** (6.4): Ein Gerät legt sie nur an, wenn noch keine da ist, auch keine ausgelagerte; wer zu spät kommt, übernimmt die vorhandene Kennung. Über Geräte hinweg kann kein Sync-Dienst das garantieren: Legen zwei Geräte die Bibliothek an, bevor der Dienst die Datei des anderen gebracht hat (zwei neue Bibliotheken zugleich, ein Begleitordner, der erst nach der ersten Markierung ankommt, oder eine Kennung, die der Nutzer neu angelegt hat, während die alte noch unterwegs war), gilt die `library.json`, die der Dienst behält. Die andere bleibt als Konfliktkopie liegen und wird nie gelesen; die Ansicht „Sync“ erklärt sie. Die Farbbedeutungen, die das unterlegene Gerät bis dahin geändert hat, zeigt die App danach nicht mehr. Dieselbe Regel gilt auf Netzlaufwerken (SMB, NFS), die exklusives Anlegen nicht überall verlässlich einhalten (`docs/store.md`, „Grenzen“).
- **Vorgaben der Bibliothek** sind ein Objekt vom Typ `library` mit der Kennung der Bibliothek als `urn:uuid:<id aus library.json>`, ohne `doc` (Schema `schema/v1/library.schema.json`, Beispiele in `crates/annotate-model/tests/fixtures/valid/library.jsonl`). Bisher hat es drei Felder. `colors`: die Farben der Markierungen in der Reihenfolge, in der die App sie anbietet, je mit `color` als `#RRGGBB` und optional `meaning` (1 bis 100 Zeichen), 1 bis 12 Farben, keine doppelt (auch nicht in anderer Schreibung der Hex-Ziffern). Beim Zusammenführen (6.3) ist `colors` ein Feld: Ändern zwei Geräte gleichzeitig Bedeutungen, gilt die spätere Liste als Ganzes. Das Gerät, das `library.json` anlegt, schreibt die Standardfarben einmal als `put`: Gelb `#FFD60A` „Wichtig“, Grün `#30D158` „Definition“, Blau `#0A84FF` „Frage“, Rot `#FF453A` „Widerspruch“, Violett `#BF5AF2` ohne Bedeutung; ein Gerät, das `library.json` schon vorfindet, schreibt keine. Eine Änderung ist ein `patch` mit `colors`. Fehlt das Objekt (etwa weil das Anlegen dazwischen abbrach), zeigt die App die Standardfarben. `embed_device` (optional, #48): die Kennung des Einbett-Geräts (5.4) als UUID in Kleinbuchstaben mit Bindestrichen, nie `null`. Das Gerät, das die Bibliothek anlegt, nennt sich im `put` selbst; ohne das Feld (Bibliotheken von vor #48) ist das Gerät Einbett-Gerät, das den `put` geschrieben hat. Ändert ein Gerät die Farben, bevor die Vorgaben des Anlegers da sind, schreibt es einen `patch` statt eines `put`, damit es das Einbett-Gerät nicht verdrängt. „Dieses Gerät wird Einbett-Gerät“ schreibt einen `patch` mit der eigenen Kennung; wechseln zwei Geräte gleichzeitig, gilt der spätere Wechsel (6.3). `auto_embed` (optional, #49): ob das Einbett-Gerät beim Schließen eines Dokuments einbettet (5.4), `true` oder `false`, nie `null`; ohne das Feld ist es aus. Umschalten schreibt einen `patch` nur mit diesem Feld; die Einstellung bleibt, wenn ein anderes Gerät Einbett-Gerät wird. Weitere Vorgaben kommen als neue optionale Felder ohne neue Formatversion.

```json
{"v":1,"seq":2,"op":"patch","t":"library","id":"urn:uuid:01937b00-0000-7000-8000-00000000000a","hlc":[1795180100000,0,"01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e"],"data":{"colors":[{"color":"#FFD60A","meaning":"Wichtig"},{"color":"#30D158","meaning":"Definition"},{"color":"#0A84FF","meaning":"Prüfung"},{"color":"#FF453A","meaning":"Widerspruch"},{"color":"#BF5AF2"}]},"crc":"b5397d32"}
```
- `devices/<geraet>.json` enthält keinen Gerätenamen und keinen Personennamen, nur `{"v":1,"platform":"macos","format":1,"active":"2026-11-23"}`: Betriebssystem, Formatversion der Logzeilen und den Tag in UTC, an dem das Gerät zuletzt aktiv war. Hat das Gerät eine neue Kennung genommen (6.1), nennt der Eintrag der neuen die alte im optionalen Feld `replaces` (`{"v":1,"platform":"ios","format":1,"active":"2026-11-24","replaces":"<alte uuid>"}`), damit die alte keinen Hinweis der Sync-Prüfung auslöst (6.6). Das Gerät schreibt die Datei beim Öffnen der Bibliothek und einmal am Tag ganz neu („ersetzen“, 6.4), nur wenn sich etwas geändert hat; Schema `schema/v1/device.schema.json`, Regeln in `docs/store.md`, Abschnitt „Geräteeintrag“. Für die Anzeige gibt jedes Gerät sich einen Anzeigenamen, den der Nutzer ändern kann; er steht als Änderung vom Typ `device` im Log.
- Die Logs sind nach Monat geteilt, damit keine einzelne Datei unbegrenzt wächst und Sync-Dienste nur kleine Dateien übertragen.
- `adopted-<pruefsumme>.jsonl` (die ersten 16 Hex-Ziffern des SHA-256 ihres Inhalts) schreibt ein Gerät nur in den Ordner einer eigenen Kennung, wenn es eine eigene Konfliktkopie übernimmt (6.5), und danach nie wieder. Jedes Gerät liest sie wie eine Konfliktkopie. Den verdichteten Stand einer früheren eigenen Kennung löscht das Gerät, sobald sein eigener auf dem Gerät liegt (7.1).
- `assets/` ist inhaltsadressiert. Gleiche Bilder liegen nur einmal da, eine Datei wird nie geändert.
- Eine Bibliothek in einer anderen Bibliothek ist nicht erlaubt. Die App prüft das beim Hinzufügen.

## 4. Dokumente erkennen

Begleitdaten hängen an einer **Dokument-Kennung** (UUIDv7), nicht am Pfad. Sie
wird vergeben, sobald ein Dokument der Bibliothek zum ersten Mal Begleitdaten
bekommt (Markierung, Lesestelle jenseits der ersten Seite, 6.2). Zu jeder Kennung merkt
sich die App:

| Feld | Zweck |
|---|---|
| Pfad relativ zur Bibliothek (`path`) | schneller Normalfall |
| PDF-Dokument-ID (`pdfid`, `/ID` im Trailer, erster Teil, als Hex-Ziffern klein) | bleibt bei Änderungen durch die meisten Programme gleich |
| SHA-256 der Datei (`sha256`) | erkennt die exakte Fassung, auch nach Umbenennen |
| Größe und Seitenzahl (`size`, `pages`) | Vorfilter |
| Text-Fingerabdruck (`fingerprint`) | SHA-256 über den Text der ersten drei Seiten: je Seite in Unicode-Normalform C die ersten 2.000 Zeichen ohne Leerraum, Steuerzeichen und U+FFFD, die Seiten mit U+001E getrennt; nur gültig, wenn mindestens 500 Zeichen Text gefunden wurden (sonst fehlt er, etwa bei Scans ohne Texterkennung). Ohne Leerraum bleibt er gleich, wenn eine andere Engine Zeilen oder Abstände anders liest |
| Eingebettete Kennung (`/AmiscaraDocID` im Info-Wörterbuch als `urn:uuid:<uuid>`, nur nach dem Einbetten; daneben die Marke des Updates, `/AmiscaraPrev` mit `<sha256>:<länge>` der Datei davor und `/AmiscaraBase` mit dem SHA-256 der Datei ohne die eigenen Updates, 5.4) | sicherste Zuordnung; die App übernimmt sie als Kennung, wenn sie die Datei zum ersten Mal erfasst und die Kennung in der Bibliothek noch frei ist |
| Bekannte Fassungen (`versions`) | SHA-256 der ersten Fassung, aller Fassungen, die die App selbst erzeugt hat (Einbetten, Formulare, Seiten), und aller Fassungen anderer Programme, in denen das Neu-Verankern eine Markierung wiedergefunden hat (#37); eine Menge wie die Tags einer Annotation (6.3) |

Diese Felder stehen als `put` vom Typ `document` im Log, Kennung der Zeile ist die
Dokument-Kennung (Schema `schema/v1/document.schema.json`, Beispiele in
`crates/annotate-model/tests/fixtures/valid/document.jsonl`). Pfade vergleicht die
App in Unicode-Normalform C, weil Dateisysteme und Sync-Dienste Namen mit Umlauten
in verschiedener Schreibweise liefern.

Beim Öffnen sucht die App in dieser Reihenfolge: eingebettete Kennung, Pfad mit
passendem Hash, Hash an anderem Ort (umbenannt), PDF-Dokument-ID,
Text-Fingerabdruck.

| Ergebnis | Bedeutung |
|---|---|
| **Bekannt** | Pfad oder Hash passt zu einer bekannten Fassung. Auch Fassungen, die die App selbst erzeugt hat, gelten als bekannt und lösen keine Neu-Verankerung aus. Dazu zählt eine eingebettete Fassung, deren Zeilen noch fehlen: Trifft die eingebettete Kennung, endet die Datei mit dem eigenen Update und ist `/AmiscaraBase` eine bekannte Fassung, gilt sie als bekannt (5.4, #48). |
| **Neue Fassung** | Treffer über Dokument-ID oder Fingerabdruck mit unbekanntem Hash. Die Annotationen werden neu verankert (Konzept 6.7, Abschnitt 5.2). Findet das mindestens eine Markierung an Text wieder, zeigt das Dokument danach auf die neue Fassung (`patch` mit Hash, Größe, Seitenzahl, Pfad, Dokument-ID und Fingerabdruck) und nimmt ihren Hash in die bekannten Fassungen auf; so überschreiben sich zwei Geräte mit verschiedenen Fassungen nicht gegenseitig. Ohne Treffer, auch bei einem Dokument ganz ohne Markierung an Text, schreibt es nichts davon, damit eine fremde Datei mit derselben Dokument-ID das Dokument nicht übernimmt; jedes Öffnen meldet die Datei dann wieder als neue Fassung. Teilen sich mehrere Dokumente der Bibliothek dieselbe Dokument-ID (häufig bei Vorlagen), zählt die Dokument-ID allein nicht: Passt der Fingerabdruck zu genau einem von ihnen, gilt dieses; sonst gilt das eine, das am Pfad der Datei liegt (#164), sonst ist die Datei **mehrdeutig**. Dasselbe gilt, wenn mehrere Dokumente denselben Fingerabdruck haben: Liegt genau eins am Pfad der Datei, gilt es. Passt zuletzt nur noch der Pfad eines Dokuments (ein anderes Programm hat die Datei ohne Text und mit neuer Dokument-ID neu geschrieben), gilt die Datei ebenfalls als neue Fassung, damit sie keine zweite Kennung am selben Pfad bekommt. |
| **Kopie** | Eine zweite Datei mit demselben Hash oder derselben eingebetteten Kennung, während das Original noch existiert; ebenso eine Datei, die nur über Dokument-ID oder Fingerabdruck passt, während das Original noch an seinem Pfad liegt. Sie bekommt zunächst keine Begleitdaten. Der Nutzer kann sie als eigenes Dokument übernehmen (neue Kennung, die Annotationen außerhalb des Papierkorbs werden mit neuer Kennung kopiert, ihre Anker nur in derselben Fassung) oder als Kopie ignorieren; das speichert nichts, die App fragt beim nächsten Öffnen wieder. Konfliktkopien von Sync-Diensten erscheinen hier. |
| **Mehrdeutig** | Die Datei passt über Dokument-ID oder Fingerabdruck zu mehreren Dokumenten, und keins liegt allein an ihrem Pfad. Sie bekommt zunächst keine Begleitdaten; die App zeigt die Kandidaten mit Pfad, Seitenzahl, Zahl der Annotationen und ob ihre Datei noch da ist, und der Nutzer wählt (#164). Ein Dokument, dessen Datei noch an seinem Pfad liegt, macht die Datei zur Kopie (siehe dort); das speichert nichts. Ein fehlendes Dokument bekommt die Datei als neue Fassung, sofort und ohne Treffer beim Neu-Verankern, weil der Nutzer es bestätigt hat: `patch` mit Hash, Größe, Seitenzahl, Pfad, Dokument-ID und Fingerabdruck an jeder Kennung der Gruppe und ihr Hash unter den bekannten Fassungen. So erkennt jedes Gerät die Datei danach als bekannt und fragt nicht mehr; das Neu-Verankern setzt die Markierungen dann in die Datei. „Neues Dokument“ meldet die Datei sofort als eigenes Dokument an. |
| **Fehlt** | Die Datei ist an keinem Ort mehr zu finden. Die Begleitdaten bleiben. Gesucht wird beim Neueinlesen der Bibliothek unter den PDFs gleicher Größe, die noch kein Dokument nennen; eine ausgelagerte Datei an ihrem Pfad gilt als vorhanden. |

Liegt das Dokument nicht mehr an seinem Pfad, aber über eingebettete Kennung oder
Hash gefunden, gilt es als umbenannt oder verschoben: Die App schreibt den neuen
Pfad (`patch` mit `path`); über die eingebettete Kennung mit unbekanntem Hash ist es
zugleich eine neue Fassung. Ein Treffer nur über Dokument-ID oder Fingerabdruck
schreibt erst mit dem Neu-Verankern etwas (#37), dann auch den neuen Pfad.

**Einzeldokumente** (#164): Ein PDF außerhalb jeder Bibliothek (aus Downloads, aus
Mail, von einem Stick) hat seine Begleitdaten in `single/` im Datenordner der App
(Abschnitt 10), nicht synchronisiert. `path` ist dort nur der Dateiname, denn es
gibt keine Bibliothek, zu der er relativ wäre, und kein Pfad des Geräts soll ins Log
(Grundsatz 4). Erkannt wird ein Einzeldokument wie oben, nur ohne Auflistung eines
Ordners: Eine zweite gleiche Datei ist nie eine Kopie, gleiche Einzeldateien teilen
ihre Begleitdaten, und eine umbenannte gilt als umbenannt (`patch` mit dem neuen
Namen). Der Name allein erkennt keine Datei und entscheidet auch nicht unter mehreren
Dokumenten, weil zwei verschiedene Dateien desselben Namens (`scan.pdf`,
`Übungsblatt.pdf` jede Woche) sonst die Markierungen der anderen bekämen. Aus demselben
Grund genügt die Dokument-ID allein nicht: Zwei Übungsblätter aus derselben Vorlage
haben oft dieselbe. Passen Dokument-ID und Fingerabdruck einer Einzeldatei zusammen auf
genau ein Dokument, ist sie dessen neue Fassung, auch wenn die Dokument-ID zu weiteren
Dokumenten passt. Sonst zählt nur noch der Fingerabdruck, wie ohne Dokument-ID: Passt
er zu einem Dokument, ist sie dessen neue Fassung, passt er zu mehreren, ist sie
mehrdeutig, und ohne Treffer ist sie unbekannt, auch wenn die Dokument-ID zu mehreren
Dokumenten passt. Das ändert nur das Erkennen, nicht das Datenformat. Eine Datei
in einer Bibliothek, die gerade nicht erreichbar ist, bekommt keine Begleitdaten,
bis die Bibliothek wieder da ist; sonst landeten sie in `single/` und fehlten später
in der Bibliothek. Kommt ein Einzeldokument später in eine Bibliothek, bleiben seine
Begleitdaten in `single/` (Umzug mit #231).

**Doppelte Kennungen:** Öffnen zwei Geräte dasselbe neue PDF offline und
annotieren es, entstehen zwei Kennungen für eine Datei. Beim Zusammenführen
erkennt die App das am gleichen Hash und am gleichen Pfad und schreibt eine
Änderung `document.alias` (`patch` mit `alias`): Die kleinere Kennung gilt, die
größere verweist auf sie. Der Pfad muss gleich sein, damit eine bewusst als
eigenes Dokument übernommene Kopie nicht wieder mit dem Original verschmilzt.
Annotationen bleiben an beiden Kennungen gültig; Abfragen eines Dokuments
umfassen alle Kennungen, die auf dieselbe verweisen. Die Regel ist
deterministisch, deshalb kommen alle Geräte zum selben Ergebnis, auch wenn
mehrere den Alias schreiben.

## 5. Annotationen

### 5.1 Format

Jede Annotation ist eine W3C Web Annotation (Web Annotation Data Model) mit
eigenen Feldern im Namensraum `aa:` für das, was der Standard nicht abdeckt. Das
Beispiel ist vollständig und liegt als Testbeispiel in
`crates/annotate-model/tests/fixtures/annotation-5-1.json`; das JSON-Schema steht
in `schema/v1/annotation.schema.json` (Abschnitt 16).

```json
{
  "@context": [
    "http://www.w3.org/ns/anno.jsonld",
    {
      "aa": "https://staude.net/ns/amiscara-annotate/v1#"
    }
  ],
  "id": "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f",
  "type": "Annotation",
  "motivation": "highlighting",
  "created": "2026-11-20T14:03:11Z",
  "modified": "2026-11-20T14:05:42Z",
  "creator": {
    "type": "Person",
    "name": "Frank",
    "aa:device": "urn:uuid:01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e"
  },
  "body": [
    {
      "type": "TextualBody",
      "format": "text/markdown",
      "purpose": "commenting",
      "value": "Gilt nur für **unabhängige** Stichproben."
    }
  ],
  "aa:tags": [
    "klausur"
  ],
  "target": {
    "source": "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b",
    "selector": [
      {
        "type": "FragmentSelector",
        "conformsTo": "http://tools.ietf.org/rfc/rfc3778",
        "value": "page=12"
      },
      {
        "type": "TextQuoteSelector",
        "exact": "Varianz der Differenz",
        "prefix": "berechnet man die ",
        "suffix": " zweier Mittelwerte"
      }
    ]
  },
  "aa:style": {
    "kind": "highlight",
    "color": "#FFD60A",
    "opacity": 0.4
  },
  "aa:pdf": {
    "nm": "aa-01937c1e7a2b7c3d9e8f0a1b2c3d4e5f",
    "origin": "app"
  }
}
```

| Feld | Pflicht | Inhalt |
|---|---|---|
| `@context` | ja | W3C-Kontext `http://www.w3.org/ns/anno.jsonld`, als Text oder in einer Liste, normalerweise mit dem Präfix `aa` |
| `id` | ja | Kennung der Annotation als `urn:uuid:`, gleich `id` der Logzeile |
| `type` | ja | immer `Annotation` |
| `motivation` | ja | `highlighting`, `commenting`, `bookmarking` oder `linking` (5.3) |
| `created`, `modified` | `created` ja | Zeit in UTC als `JJJJ-MM-TTTHH:MM:SSZ`, Sekundenbruchteile erlaubt |
| `creator` | ja | `aa:device` (Gerätekennung als `urn:uuid:`), dazu `type` und `name` |
| `body` | nein | Liste, Notiz als `TextualBody` in Markdown, höchstens 100.000 Zeichen je `value` |
| `aa:tags` | nein | Liste ohne leere Einträge und ohne Doppelte |
| `target` | ja | `source` (Dokument-Kennung, gleich `doc` der Logzeile) und `selector` als Liste: `FragmentSelector` mit `page=<n>` ab 1, `TextQuoteSelector` mit `exact` (nicht leer), `prefix`, `suffix` |
| `aa:style` | ja | `kind` (5.3), `color` als `#RRGGBB`, `opacity` von 0 bis 1, bei Formen `width` (Linienbreite in PDF-Punkten, über 0 bis 100), beim Textfeld `fontSize` (Schriftgröße in PDF-Punkten, über 0 bis 400), bei Freihand `tool` (`pen`, `marker`, `fountain` oder ein Wert einer neueren Version, ohne `tool` ein Stift). Ein Feld beim Zusammenführen (6.3) |
| `aa:geometry` | nein | Lage von Notiz, Textfeld und Form auf der Seite des `FragmentSelector`, in PDF-Punkten wie die Vierecke eines Ankers (5.2, Ursprung unten links, ohne Seitendrehung, auf 1/100 gerundet): `point` `[x, y]` (die Stelle einer Notiz, die Mitte ihres Symbols, damit sie nicht von der Seitendrehung abhängt), `rect` `[x1, y1, x2, y2]` mit `x1 ≤ x2` und `y1 ≤ y2` oder `line` `[x1, y1, x2, y2]` von Anfang zu Ende, höchstens eins davon. Ein eigenes Feld beim Zusammenführen (6.3) |
| `aa:ink` | nein | Striche der Freihand: `strokes`, 1 bis 1000 Striche, je Strich `points`, `width`, wo nötig `height` und `tilt` (5.3). Ein eigenes Feld beim Zusammenführen (6.3) |
| `aa:pdf` | nein | `nm` (Wert für `/NM`) und `origin` (`app` oder `pdf`) |
| `generator` | nein | Anbieter oder Agent und Modell eines angenommenen Vorschlags (W3C) |

Unbekannte Felder, Motivationen, Arten, Herkünfte und Selektoren einer neueren
Version nimmt die App an und schreibt sie unverändert weiter (Abschnitt 16).
Optionale Felder fehlen oder haben einen Wert; `null` steht nur in `patch`
(6.2) und in `generator`, das jeden Wert annimmt. Ganze Zahlen dürfen auch als Kommazahl geschrieben sein (`1.0`), wie
JSON Schema sie zählt; die App schreibt sie ohne.
Freihand steht im optionalen Feld `aa:ink` (#29), die Geometrie des Stempels kommt als
neues optionales Feld hinzu, beides ohne neue Formatversion.

- **Quellen-Kennung** ist die Dokument-Kennung aus Abschnitt 4.
- **Tags** stehen in `aa:tags` als Menge, nicht als einzelne Einträge im `body`. Im W3C-Export werden sie zu `TextualBody` mit `purpose: tagging`.
- **Notizen** sind Markdown. Beim Einbetten wird daraus Klartext (`/Contents`) und Rich Text (`/RC`). Der Text eines Textfelds steht im `body` als `text/plain`, weil er auf der Seite so aussehen soll wie später im PDF.
- **Lage und Aussehen getrennt:** Weil `aa:geometry` und `aa:ink` eigene Felder sind, bleiben beide Änderungen erhalten, wenn ein Gerät eine Form oder einen Strich verschiebt und ein anderes sie umfärbt. Notiz, Textfeld, Formen und Freihand haben kein Zitat: Ändert ein anderes Programm die Datei so, dass sich Seiten verschieben, bleiben sie an derselben Seitennummer und Stelle.
- **`aa:pdf.nm` der App:** Eine Annotation, die die App anlegt, bekommt `aa-` und die 32 Hex-Ziffern ihrer Kennung in Kleinbuchstaben ohne Bindestriche (`aa-01937c1e7a2b7c3d9e8f0a1b2c3d4e5f`). So ist der Wert so eindeutig wie die Kennung, und zwei Annotationen derselben Millisekunde ersetzen sich beim Einbetten (5.4) nicht gegenseitig. Bis #167 schrieb die App nur die ersten 12 Hex-Ziffern, also den Zeitstempel der UUIDv7 (`aa-01937c1e7a2b`). Solche Werte bleiben gültig: Die App liest sie, schreibt sie nicht um, und die Formatversion bleibt 1. Ein Leser nimmt jeden nicht leeren Wert an und leitet aus ihm nichts ab. Zwei ältere Annotationen können denselben kurzen Wert tragen. Deshalb schreibt das Einbetten (5.4) für jede Annotation der App `/NM` = `aa-` und die 32 Hex-Ziffern ihrer Kennung, auch wenn `aa:pdf.nm` die kurze Form trägt: So ist jeder Wert im PDF eindeutig und bleibt derselbe, auch wenn eine von zwei Annotationen mit gleichem kurzem Wert gelöscht wird. Nur die doppelten kurzen Werte zu verlängern, reicht nicht, weil sich der Wert der übrigen dann nach einem Löschen änderte und das erneute Einbetten ihr Original nicht fände. `aa:pdf.nm` selbst bleibt unverändert (`docs/einbetten.md`).

Beispiel einer Form (Rechteck, nur die Felder, die sich von 5.1 unterscheiden):

```json
{
  "motivation": "commenting",
  "target": {
    "source": "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b",
    "selector": [
      {
        "type": "FragmentSelector",
        "conformsTo": "http://tools.ietf.org/rfc/rfc3778",
        "value": "page=3"
      }
    ]
  },
  "aa:style": {
    "kind": "rect",
    "color": "#FF453A",
    "opacity": 1.0,
    "width": 2.0
  },
  "aa:geometry": {
    "rect": [100.0, 400.5, 172.0, 448.5]
  }
}
```

Beispiel eines Strichs mit dem Füller (nur die Felder, die sich von 5.1 unterscheiden; die
Punkte wie in 5.3 beschrieben):

```json
{
  "motivation": "commenting",
  "target": {
    "source": "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b",
    "selector": [
      {
        "type": "FragmentSelector",
        "conformsTo": "http://tools.ietf.org/rfc/rfc3778",
        "value": "page=3"
      }
    ]
  },
  "aa:style": {
    "kind": "ink",
    "color": "#0A84FF",
    "opacity": 1.0,
    "tool": "fountain"
  },
  "aa:ink": {
    "strokes": [
      {
        "points": [12000, 60000, 300, 0, 40, -40, 120, 8, 45, -38, 90, 8],
        "width": 3.0,
        "tilt": [785, 1100, 4, -12, 3, -9]
      }
    ]
  }
}
```

- **Herkunft:** Ist eine Annotation aus einem angenommenen Vorschlag entstanden, trägt sie `generator` (W3C) mit Anbieter oder Agent und Modell. Der Markdown-Export und das Einbetten kennzeichnen sie als KI-erzeugt.

### 5.2 Anker

Die genaue Lage einer Markierung hängt an der Fassung der Datei und an der
Textextraktion der Engine. Sie steht deshalb nicht in der Annotation, sondern in
eigenen Objekten vom Typ `anchor`, je Annotation und Fassung (Schema
`schema/v1/anchor.schema.json`):

| Feld | Inhalt |
|---|---|
| `annotation` | Kennung der Annotation, für die der Anker gilt |
| `sha256` | SHA-256 der Fassung, 64 Hex-Zeichen klein |
| `page` | Seitenindex in dieser Fassung, ab 0 |
| `quads` | Vierecke als PDF-QuadPoints `[x1, y1, x2, y2, x3, y3, x4, y4]`, mindestens eins, in PDF-Punkten im Koordinatensystem der Seite (Ursprung unten links, ohne Seitendrehung), wie im PDF selbst |
| `chars` | Anfang und Ende (ausschließlich) im Seitentext der Engine, Anfang nicht nach Ende |
| `engine` | mit welcher Engine-Version berechnet, etwa `chromium/8165` für PDFium |
| `source` | `created` (beim Markieren) oder `reanchored` (Neu-Verankerung) |

```json
{"annotation":"urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f",
 "sha256":"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
 "page":11,"quads":[[72.5,640.25,231.75,640.25,72.5,628.5,231.75,628.5]],
 "chars":[1834,1855],"engine":"chromium/8165","source":"created"}
```

Die Vierecke sind auf 1/100 Punkt gerundet, `chars` zählt die Zeichen im
Seitentext der Engine samt der Zeichen, die sie selbst einfügt (Leerzeichen und
Zeilenumbrüche zwischen Textstücken). Das Zitat in der Annotation
(`TextQuoteSelector`) entsteht aus demselben Seitentext mit vereinheitlichtem
Leerraum: Erzeugte Zeichen und Leerraum werden in jeder Folge ein Leerzeichen,
ein Trennstrich am Zeilenende (bei PDFium U+0002) wird `-`, andere Steuerzeichen
entfallen. `exact` ist der markierte Text, auf gezeichnete Zeichen gekürzt,
`prefix` und `suffix` sind die je 32 Zeichen davor und danach, am Seitenrand
weniger. Die Regeln und das Wiederfinden beschreibt `docs/anker.md`.

Die Kennung eines Ankers wird berechnet, nicht zufällig vergeben: UUIDv5 im
Namensraum `c6eeeb3a-6048-40b2-87ff-6b940575c3a0` aus
`<UUID der Annotation, klein>:<sha256>`, für das Beispiel
`urn:uuid:5e3cd6e6-95e0-56b0-bc29-a3dce8db68ad`. Zwei Geräte, die denselben Anker
berechnen, schreiben so dasselbe Objekt statt zwei.

Angezeigt wird der Anker, der zur lokal vorhandenen Fassung passt. Fehlt er,
berechnet das Gerät ihn aus Zitat und Kontext und schreibt ihn als neue
Änderung (`source: reanchored`, Regeln in `docs/anker.md`, Abschnitt „Neu
verankern“). Ein Gerät, das die neue Fassung noch nicht hat, zeigt weiter die alten
Vierecke auf der alten Datei. Das Zitat in der Annotation ist der stabile Anker
über alle Fassungen und Engine-Versionen.

Findet das Gerät das Zitat in seiner Fassung nicht, ist die Annotation dort
**verwaist** (Konzept 5 und 6.7). Das steht nicht in den Begleitdaten: Jedes Gerät
stellt es für seine Fassung selbst fest, weil dieselbe Annotation in einer Fassung
verwaist und in einer anderen verankert sein kann. Setzt der Nutzer eine verwaiste
Annotation von Hand oder über einen Vorschlag neu, werden `TextQuoteSelector` und
`FragmentSelector` die neue Textstelle, mit einem Anker dieser Fassung. Die Anker
älterer Fassungen bleiben; ein Anker, den dieselbe Engine-Version für diese Fassung
berechnet hat, gilt dort weiter, auch wenn das Zitat nun anders lautet.

Behält der Nutzer eine verwaiste Markierung an Text als freie Notiz (#221), wird sie
mit einem `patch` eine Notiz (Art `note`, Abschnitt 5.3): `motivation` wird
`commenting`; `aa:style` bekommt `kind: note` und die Deckkraft einer Notiz, ohne
`width`, `fontSize` und `tool`, Farbe und unbekannte Felder bleiben; `aa:geometry`
bekommt einen Punkt rechts neben dem Ende der alten Stelle (oben links, wenn die
Seite keinen Anker hat); `target` verliert den `TextQuoteSelector`, der
`FragmentSelector` nennt die Seite, auf der sie lag (fehlt sie, die letzte), andere
Selektoren bleiben; der erste Body mit Text wird das Zitat als Markdown-Zitatblock
(`> …`), eine Leerzeile und die bisherige Notiz, ohne Notiz ein neuer `TextualBody`
nur mit dem Zitat. Kennung, `aa:tags`, `creator`, `created`, `aa:pdf` und die Anker
bleiben, Links auf die Annotation führen weiter zu ihr. Die Umwandlung gilt wie das
Löschen in allen Fassungen: Ein Gerät mit der alten Fassung zeigt danach ebenfalls
die Notiz. Färbt ein Gerät, das die Umwandlung noch nicht kennt, die Markierung um,
setzt der Abgleich ihre Art zurück, weil Art und Farbe in `aa:style` ein Feld sind;
eine Annotation mit `motivation: commenting`, einem Punkt und einer Art an Text
zeigt die App deshalb weiter als Notiz, färbt sie als Notiz um (die Art wird
wieder `note`) und verschiebt sie wie eine Notiz.

### 5.3 Arten

| Art (`aa:style.kind`) | Motivation | Ziel | PDF-Gegenstück beim Einbetten |
|---|---|---|---|
| `highlight`, `underline`, `strikeout`, `squiggly` | highlighting | Text | `/Highlight`, `/Underline`, `/StrikeOut`, `/Squiggly` mit `/QuadPoints` |
| `note` | commenting | Punkt (`aa:geometry.point`, Mitte des Symbols), Notiz in Markdown | `/Text` |
| `textbox` | commenting | Rechteck (`aa:geometry.rect`), Text als `text/plain`, `fontSize` | `/FreeText` |
| `ink` | commenting | Striche (`aa:ink`: Punkte mit Lage, Druck und Zeit, Delta-kodiert, dazu eine Breite je Strich in PDF-Punkten, bei Marker und Füller die Neigung), Stiftart in `aa:style.tool` | `/Ink` mit `/InkList` und Erscheinungsbild |
| `line`, `arrow` | commenting | Strecke (`aa:geometry.line`), Pfeilspitze am Ende, `width` | `/Line` (Pfeil mit `/LE`) |
| `rect`, `ellipse` | commenting | Rechteck (`aa:geometry.rect`), `width` | `/Square`, `/Circle` |
| `polygon`, `cloud` | commenting | Geometrie (folgt) | `/Polygon` (Wolke über `/BE`) |
| `stamp`, `image` | commenting | Rechteck, Bild in `assets/` | `/Stamp` mit Erscheinungsbild |
| `bookmark` | bookmarking | Seite (nur der `FragmentSelector`), Name als `TextualBody` in `text/plain` mit `purpose: describing`, `aa:style` nur mit `kind` | Gliederungseintrag nur auf Wunsch |
| `link` | linking | Annotation zu Annotation (Rücklink) | keins, nur Begleitdaten |

Freihand wird auf dem iPad mit PencilKit gezeichnet, auf dem Mac mit Maus oder
Trackpad, und als Punktfolge gespeichert, nicht als `PKDrawing`. So bleibt sie auf allen
Plattformen les- und bearbeitbar. Jeder Strich ist eine eigene Annotation mit einem
Strich in `aa:ink.strokes`; ein Format mit mehreren Strichen je Annotation lesen alle
Geräte, andere Programme dürfen so schreiben. Es gibt nur Stiftarten, die sich auf allen
Plattformen und beim Einbetten gleich darstellen lassen: Stift (`pen`), Marker
(`marker`, Deckkraft 0,4) und Füller (`fountain`). Texturen wie Bleistift oder
Wasserfarbe gibt es nicht.

Ein Strich in `aa:ink.strokes`:

| Feld | Pflicht | Inhalt |
|---|---|---|
| `points` | ja | ganze Zahlen, vier je Punkt, 1 bis 10.000 Punkte: `x`, `y` in 1/100 PDF-Punkt im Koordinatensystem der Seite (Ursprung unten links, ohne Seitendrehung, wie `aa:geometry`), Druck von 0 bis 1000 und Zeit in Millisekunden seit Beginn des ersten Strichs der Annotation, im Strich nicht fallend, höchstens 4 · 10^12. Der erste Punkt steht als Wert da, jeder weitere als Differenz zum Punkt davor; jede Zahl liegt höchstens 2^53 - 1 von 0 entfernt. Nach dem Aufsummieren liegen die Koordinaten höchstens 10^8 von 0 entfernt |
| `width` | ja | größte sichtbare Linienbreite im Strich in PDF-Punkten, über 0 bis 100, bei senkrechtem Stift; bei Marker und Füller, deren Linie mit der Zugrichtung breiter und schmaler wird, in der Zugrichtung, in der sie am breitesten ist |
| `height` | nein | größte Höhe einer flachen Spitze, gemessen wie `width`, nur wo sie um mehr als 1/100 Punkt von `width` abweicht |
| `tilt` | nein | zwei ganze Zahlen je Punkt, gleich kodiert: Azimut von 0 bis 6283 (1/1000 rad, gegen den Uhrzeigersinn von der x-Achse der Seite) und Höhe von 0 (flach) bis 1571 (senkrecht). Ohne `tilt` gilt der Stift als senkrecht |

Die **Breite** ist die Breite der Linie, wie man sie sieht, nicht die Größe der Spitze eines
Zeichenwerkzeugs (#212): Ein Strich mit `width` 1 ist auf jeder Plattform eine Linie von
1 Punkt. Jede Plattform rechnet beim Zeichnen auf die Spitze ihres Werkzeugs um und beim
Aufnehmen zurück; die Apple-App malt mit PencilKit, dessen Stift eine Spitze der Größe s
genau 2s - 4 Punkte breit malt (`InkCodec.swift`). Der **Druck** ist der Anteil der Breite
des Strichs an diesem Punkt: Die Linie ist dort `width × Druck / 1000` breit, eine flache
Spitze `height × Druck / 1000` hoch. Maus und Trackpad haben keinen Druck und schreiben
1000. Das hat ein Bildvergleich in der Freihand (#29) ergeben (`InkCodecTests`, Nachtrag in
`docs/spikes/stift.md`): PencilKit malt einen gespeicherten Strich nur nach Lage und Größe der Spitze je Punkt, beim Marker und beim Füller auch nach
der Neigung; Kraft und Zeit ändern das Bild nicht. Mit einer gemittelten Breite je Strich
weicht das Bild ab, sobald die Größe der Spitze im Strich wechselt. Mit dem Druck als
Anteil der Breite, auf das Format gerundet, weichen bei jeder Stiftart höchstens 1 % der
Pixel mit Tinte ab; ohne Neigung bleibt nur der Stift darunter. Deshalb speichern Marker
und Füller `tilt`, der Stift nicht. Eine Breite oder Deckkraft je Punkt kommt nicht dazu.
Die Zeit bleibt für die Wiedergabe und andere Plattformen, die nach Geschwindigkeit
zeichnen.

### 5.4 Einbetten und Einlesen

- **Ein Einbett-Gerät je Bibliothek.** Nur ein Gerät bettet ein, festgelegt als Vorgabe der Bibliothek (Änderung `library.embed_device`). Standard ist das Gerät, das die Bibliothek angelegt hat (der `put` der Vorgaben, Abschnitt 3); „Dieses Gerät wird Einbett-Gerät“ im Dialog zum Einbetten macht ein anderes Gerät dazu, der spätere Wechsel gilt (#48). Andere Geräte bieten „Als Kopie exportieren“ an oder bitten das Einbett-Gerät per Änderung `embed.request`, es beim nächsten Mal zu tun (#304).
- **„Automatisch einbetten“** ist standardmäßig aus. Eingeschaltet (`auto_embed` der Vorgaben, Abschnitt 3, #49) bettet das Einbett-Gerät sofort ein, wenn ein Dokument geschlossen wird. Eine Wartezeit braucht es nicht: Nur dieses Gerät schreibt ins PDF, und was andere Geräte noch annotieren, kommt mit dem nächsten Schließen hinein. Schließen heißt: Tab, Fenster oder Hälfte schließen, eine andere Datei in derselben Hälfte öffnen und auf dem Mac die App beenden (sie wartet dann höchstens 20 Sekunden). Zeigt eine andere Hälfte dieselbe Datei noch, bettet erst das letzte Schließen ein. Kein Schließen sind der Wechsel in den Hintergrund, das Neuöffnen derselben Datei und „Tab in neuem Fenster“. Signierte und verschlüsselte PDFs und eine nur lesbare Bibliothek überspringt die App still; jeder andere Fehler steht als Hinweis im Fehlerprotokoll (Abschnitt 10, Art `embed`), nie als Meldung, denn die Annotationen sind in den Begleitdaten sicher.
- Beim Einbetten schreibt die App jede Annotation als PDF-Annotation mit eigenem Erscheinungsbild (`/AP`), `/NM` = `aa-` und ganze Kennung (5.1, bei neuen Annotationen gleich `aa:pdf.nm`), `/T` = Autor, `/M` = Änderungszeit, und hängt ein inkrementelles Update an. Bilder, Felder und Grenzen stehen in `docs/einbetten.md`. Das Info-Wörterbuch bekommt `/AmiscaraDocID` und die Marke des Updates (`/AmiscaraPrev`, `/AmiscaraBase`, Abschnitt 4): Daran erkennt ein Gerät, dass seit dem Einbetten niemand die Datei geändert hat, auch wenn die Datei vor den Begleitdaten ankommt: Ist `/AmiscaraBase` eine bekannte Fassung des Dokuments und endet die Datei mit dem eigenen Update, gilt sie als bekannt und wird nicht neu verankert; die Anker der Fassung `/AmiscaraBase` gelten weiter, weil das Einbetten den Text nicht ändert. Danach zeigt jedes Dokument der Gruppe auf die neue Fassung und kennt sie (`patch` mit SHA-256 und Größe, `add` des SHA-256 zu `versions`, wie bei einer Fassung, die das Neu-Verankern erkannt hat); eine eigene Art Änderung `document.version` braucht es nicht, weil alle Geräte diese Zeilen schon verstehen. Ein signiertes PDF schreibt die App nie ins Original und als Kopie nur nach ausdrücklicher Bestätigung.
- Erneutes Einbetten ersetzt Annotationen mit gleichem `/NM` im nächsten Update, eine unveränderte bleibt stehen (`/AmiscaraHash`). Gelöschte Annotationen werden aus `/Annots` entfernt.
- „Einbettung zurücknehmen“ schneidet das letzte eigene Update ab, solange danach niemand die Datei geändert hat und die Datei davor eine bekannte Fassung ist. Sonst entfernt es die eigenen Annotationen in einem weiteren Update; ersetzte oder entfernte Annotationen aus dem PDF kommen dann nicht zurück.
- Ist die Datei gerade auf einem anderen Gerät geöffnet, soll die App das am Austausch der Datei merken und sie neu laden, ohne die Ansicht zu verlieren (#305). Bis dahin zeigt das andere Gerät die alte Datei, bis es sie neu öffnet; auf dem Einbett-Gerät selbst öffnet jede Hälfte mit der Datei sie nach dem Schreiben neu (#48).
- **Einlesen.** Beim Öffnen eines PDFs mit Annotationen übernimmt die App sie in die Begleitdaten (`aa:pdf.origin = "pdf"`), aber nur in einer Bibliothek, die schon Begleitdaten hat: Das Öffnen allein legt keinen Begleitordner an. Die Datei bleibt dabei unverändert. Die Regeln:
  - **Was übernommen wird:** Hervorheben, Unterstreichen, Wellenlinie und Durchstreichen über Text, Notizen (`/Text`), Textfelder (`/FreeText`), Freihand, Linien, Rechtecke und Ellipsen, Vielecke und Linienzüge als Freihand. `/Contents` wird die Notiz (beim Textfeld sein Text), `/T` der Name des Autors, `/M` die Zeit des Anlegens (nach UTC, ohne `/M` die Zeit des Einlesens), `/C` die Farbe (ohne `/C` wie gezeichnet: Markierungen an Text und Notizen in der Standardfarbe, sonst Schwarz), `/CA` die Deckkraft. Schreiber ist das Gerät, das einliest (`creator.aa:device`), Autor bleibt der aus dem PDF: Eine übernommene zählt nie als eigene Annotation des Geräts, das sie eingelesen hat (#242). Stempel, Einfügezeichen, Dateianhänge, Links, Formularfelder, Pop-ups, Arten ohne Gegenstück, vom PDF versteckte Annotationen (`Hidden`, `NoView`), Markierungen ohne Text darunter (etwa auf einem Scan) und Notizen oder Textfelder ohne Text bleiben als Teil des PDFs sichtbar und werden nicht übernommen.
  - **Schlüssel (`aa:pdf.nm`):** `/NM`, wenn es nicht leer ist und keine andere Annotation der Datei es hat. Sonst `pdf-` und die ersten 16 Hex-Ziffern von SHA-256 über `<seite>|<art>|<lage>|<contents>`: Seite ab 0, Art wie in `/Subtype`, Lage als Rechteck um Vierecke, Striche, Linie oder Eckpunkte (sonst `/Rect`) in PDF-Punkten mit zwei Nachkommastellen; bei gleichem Wert in der Reihenfolge der Seiten ab dem zweiten `-2`, `-3` usw. Die Objektnummer taugt nicht: PDFium nennt sie nicht, und andere Programme ändern sie beim Speichern.
  - **Kennung:** UUIDv5 im eigenen Namensraum `PDF_IMPORT_NAMESPACE` über `<dokument-uuid>:<schlüssel>`, mit dem Dokument, das für die Gruppe gilt. So legen zwei Geräte dasselbe Objekt an, und eine endgültig gelöschte Annotation kommt nicht wieder. Die PDF-Kennung bleibt wörtlich, auch eine doppelte; nur die Werte, die die App selbst vergibt, sind eindeutig, und das erst seit #167 (5.1).
  - **Bekannt** ist eine Annotation, wenn es ihre Kennung schon gibt (auch im Papierkorb oder als Grabstein), eine Annotation der Gruppe ihren Schlüssel als `aa:pdf.nm` trägt oder ihr Schlüssel mit `aa-` beginnt und die Datei die eingebettete Kennung dieses Dokuments hat. Bekanntes wird nicht neu geschrieben.
  - Eine Datei, die noch kein Dokument ist, wird nur angemeldet, wenn etwas übernommen wird; eine nicht übernommene Kopie und eine mehrdeutige Datei lesen nichts.
  - **Anzeige:** Die App zeichnet übernommene Annotationen selbst. Die PDF-Engine blendet die Originale der übernommenen und bekannten nur im Speicher aus (`Hidden`), damit nichts doppelt erscheint; gelöschte bleiben so verschwunden.
- **Einbetten übernommener Annotationen** (#46, #47): Eine übernommene Annotation, die der Nutzer nicht geändert hat, bleibt im PDF stehen, wie sie ist. Das Original findet das Einbetten über `aa:pdf.nm`: über `/NM`, beim berechneten Schlüssel über dieselbe Rechnung wie beim Einlesen. Ändert der Nutzer sie, gilt beim Einbetten die Fassung der App mit dem Schlüssel als `/NM`; löscht er sie, wird das Original entfernt. Fehlt das Original in der Datei (etwa nach dem Wiederherstellen aus dem Papierkorb), schreibt das Einbetten die Fassung der App.

## 6. Änderungen und Sync

### 6.1 Gerätekennung

Jedes Gerät hat eine zufällige Kennung (UUIDv7) im Datenordner der App, in der
Datei `device.json` (`{"v":1,"id":"<uuid>"}`, nach einem Wechsel mit den früheren
Kennungen in `earlier`, Abschnitt 10), die von Sicherungen
ausgeschlossen ist (`isExcludedFromBackup` auf Apple-Geräten, gesetzt nach dem Öffnen
und nach jedem Wechsel der Kennung, weil eine neue Kennung die Datei ersetzt). Die Logs
im Bibliotheksordner bleiben in den Sicherungen: Sie sind die Daten des Nutzers, und
gelten nach dem Wiederherstellen als fremde Logs, in die das Gerät nie schreibt. Ein
wiederhergestelltes oder umgezogenes Gerät findet die Datei nicht und bekommt so
eine neue Kennung; es schreibt nie in das Log eines anderen.

Als zweite Sicherung trägt jede Logzeile eine fortlaufende Nummer je Gerät.
Findet ein Gerät in seinem eigenen Log Zeilen, die es nicht geschrieben hat
(Lücke, doppelte Nummer oder die Zeit eines anderen Geräts), legt es sofort
eine neue Kennung an und schreibt ab dann dort weiter. Dasselbe gilt, wenn die
eigene Datei vor dem Schreiben nicht mehr so endet, wie das Gerät sie verlassen
hat (fremde Bytes dahinter oder kürzer), oder wenn der lokale Stand schon eine
höhere eigene Nummer kennt als die letzte Zeile im eigenen Log (ein Sync-Dienst hat
eine ältere Fassung zurückgebracht). Der Geräteeintrag der neuen Kennung nennt die alte
in `replaces` (Abschnitt 3). Eine fehlende eigene Datei zählt dabei nur, wenn der
Begleitordner `Amiscara Annotate/` da ist: Fehlt er, ist die Bibliothek nicht erreichbar
(Laufwerk ausgehängt, Ordner weggezogen), und das Gerät schreibt nichts und behält seine
Kennung, bis der Ordner zurück ist. Umgesetzt ist das im Store
(`annotate-store`, `docs/store.md`). Der Befehl `amiscara-annotate` schreibt nie selbst, sondern
über die laufende App (Umsetzungsplan, V1.4).

### 6.2 Logzeile

Jede Zeile in `log/<geraet>/<jjjj-mm>.jsonl` ist eine Änderung. Das Beispiel
ändert Farbe und Zeit der Annotation aus 5.1 und liegt mit weiteren Beispielen in
`crates/annotate-model/tests/fixtures/valid/`:

```json
{"v":1,"seq":4713,"op":"patch","t":"annotation","id":"urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f","doc":"urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b","hlc":[1795183625000,0,"01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e"],"data":{"modified":"2026-11-20T14:07:05Z","aa:style":{"kind":"highlight","color":"#34C759","opacity":0.4}},"crc":"a6dc4862"}
```

| Feld | Bedeutung |
|---|---|
| `v` | Formatversion der Zeile, derzeit 1 (Abschnitt 16) |
| `seq` | fortlaufende Nummer je Gerät, ab 1, höchstens 2^53 - 1 |
| `op` | `put` (Objekt anlegen oder ganz setzen), `patch` (einzelne Felder), `del` (in den Papierkorb), `restore` (aus dem Papierkorb), `purge` (endgültig löschen), `add` und `remove` (Element einer Menge) |
| `t` | Typ: `library`, `device`, `document`, `annotation`, `anchor`, `readpos`, `excerpt`, `project`, `node`, `edge`, `card`, `review`, `suggestion`, `embed` |
| `id`, `doc` | Kennung des Objekts und, wenn vorhanden, des Dokuments, je als `urn:uuid:`; `doc` ist Pflicht bei `annotation` und `anchor` |
| `hlc` | Hybrid Logical Clock als Zahlen: Millisekunden (höchstens 2^53 - 1, damit jedes JSON-Werkzeug sie genau liest), Zähler, Gerätekennung ohne `urn:uuid:`. Ordnet Änderungen eindeutig, auch bei falsch gehender Uhr. Die HLC ist zugleich die Kennung der Zeile, etwa für `adds` und `base` |
| `base` | bei Zeilen, die den Notiztext (`body`) einer Annotation setzen: die HLC der Fassungen, die diese Änderung ersetzt (6.3). Andere Zeilen schreiben es nicht, und beim Zusammenführen zählt es dort nicht |
| `data` | Inhalt: bei `put` das ganze Objekt (bei `annotation` die Annotation aus 5.1 samt `@context`, bei `anchor` der Anker aus 5.2), bei `patch` die geänderten Felder (`null` entfernt ein optionales Feld, `@context`, `id` und `type` ändern sich nie), bei `add` und `remove` auf einer Annotation ein Tag als `{"value":"klausur"}`, auf einem Dokument eine bekannte Fassung als `{"value":"<sha256>"}`, bei `remove` zusätzlich `adds` mit den Kennungen der Hinzufügungen dieses Tags, die das Gerät gesehen hat (leer erlaubt, Kennung siehe 6.3); fehlt bei `del`, `restore` und `purge` |
| `crc` | Prüfsumme, immer das letzte Feld |

Die Felder stehen in dieser Reihenfolge, kompakt ohne Leerzeichen, danach
unbekannte Felder einer neueren Version und zuletzt `crc`. Die Prüfsumme ist
CRC-32 wie bei ZIP über den Text der Zeile genau so, wie er in der Datei steht,
nur ohne `,"crc":"…"`, geschrieben als acht Hex-Zeichen klein. Wer prüft, nimmt
den Text vor dem abschließenden `,"crc":"<8 Hex-Zeichen>"}` (die letzten 18 Zeichen
der Zeile), hängt `}` an und rechnet darüber. Geprüft wird also nie
eine neu erzeugte Zeile, sodass Zeilen neuerer Versionen mit unbekannten Feldern
gültig bleiben. Eine Zeile ist höchstens 1 MB (1.048.576 Byte) lang und hat kein
Zeilenende in sich.

Unbekannte Operationen und Typen einer neueren Version sind kein Fehler: Die App
liest die Zeile, wendet sie nicht an und lässt sie stehen.

**Lesestelle (`readpos`, #40):** Jedes Gerät hat je Dokument ein eigenes Objekt, das nur
es selbst schreibt, immer als `put`. Seine Kennung ist die UUIDv5 im Namensraum
`5d3c9a4e-2b71-4f08-9c6d-e1a2b3f40718` über `<Dokument-Kennung ohne urn:uuid:>/<Gerätekennung>`,
beide klein geschrieben; `doc` nennt das Dokument und ist Pflicht. `data` hat drei Felder
(Schema `schema/v1/readpos.schema.json`, Beispiele in
`crates/annotate-model/tests/fixtures/valid/put-readpos.jsonl`): `page`, die Seite an der
vorderen Kante der Ansicht, ab 1 gezählt wie im Seitenselektor; `offset`, die vordere
Kante in dieser Seite von 0 bis 1 entlang der Achse der Ansicht (senkrecht die Oberkante
in Höhen der Seite, fortlaufend horizontal die linke Kante in Breiten der Seite), auf
Hundertstel gerundet; `view`, die Ansicht (`continuous`, `continuous_horizontal`,
`single_page`, `two_pages`). Zoom und Deckblatt bleiben auf dem Gerät. `add` und
`remove` gibt es auf einer Lesestelle nicht, ein `patch` darf kein Feld entfernen.
Geschrieben wird erst, wenn die erste Seite verlassen ist, dann bei jedem Seitenwechsel
und beim Verlassen des Dokuments, wenn sich Stelle oder Ansicht geändert haben; so legt
das bloße Ansehen einer Datei weder Begleitordner noch Dokument-Kennung an. Eine Stelle,
die ein Gerät nur lokal kannte (`reading.json`, Abschnitt 10), schreibt es beim Verlassen
auch unbewegt, solange noch kein Gerät eine Lesestelle des Dokuments hat.

Zeilen mit einer Zeit mehr als 24 Stunden in der Zukunft (bezogen auf die Uhr
des lesenden Geräts) werden nicht angewendet, sondern in Quarantäne gelegt
(6.5). Eine falsch gestellte Uhr kann so keine Änderungen für immer gewinnen
lassen. Die Quarantäne ist hier ein Zurückstellen: Die App prüft solche Zeilen
bei jedem Einlesen neu und wendet sie an, sobald ihre Zeit nah genug ist, damit
alle Geräte am Ende denselben Stand haben. Findet ein Gerät beim Start seine
eigene letzte Zeile mehr als 24 Stunden vor der Uhr, nimmt es eine neue Kennung,
statt mit der vorgestellten Zeit weiterzuschreiben.

### 6.3 Zusammenführen

Der Stand eines Objekts ergibt sich aus allen Zeilen aller Geräte, sortiert nach
`hlc`. Jedes Feld führt seine eigene HLC. Umgesetzt ist das in
`annotate_model::merge` (`ObjectState`): Er hält je Objekt, was die Zeilen
hinterlassen, und kommt bei denselben Zeilen in jeder Reihenfolge zum selben
Stand.

| Fall | Regel |
|---|---|
| `put` | setzt alle Felder mit der HLC dieser Zeile. Felder mit früherer HLC, die er nicht nennt, gelten als entfernt. Felder mit späterer HLC bleiben |
| `patch` | setzt die genannten Felder, je Feld gewinnt die spätere HLC (Last Writer Wins pro Feld). `null` entfernt das Feld. Gleiche HLC mit anderem Wert (nur in einem fehlerhaften Log möglich): der größere kompakte JSON-Text gewinnt, ein entferntes Feld zählt dabei als kleiner als jeder Wert. Ebenso gewinnt bei gleicher HLC `del` gegen `restore`, und zwei Zeilen, die Tags mit gleicher HLC als Ganzes setzen, ergeben beide Tags zusammen |
| Mengen (`aa:tags`, die bekannten Fassungen `versions` eines Dokuments; die Dokumente eines Lernprojekts folgen mit dem Lernprojekt, #60) | `add` und `remove` je Element mit eigener Kennung (OR-Set). Kennung ist die HLC der Zeile, die das Element hinzugefügt hat: der `add`-Zeile oder des `put` bzw. `patch`, der die Tags als Ganzes gesetzt hat. `remove` entfernt nur die Hinzufügungen, die es in `adds` nennt. Gleichzeitiges Setzen verschiedener Tags auf zwei Geräten verliert keinen, und ein gleichzeitig auf einem anderen Gerät gesetzter gleicher Tag bleibt stehen. Ein `remove`, das vor seinem `add` eintrifft, wirkt trotzdem |
| Tags als Ganzes | `aa:tags` in einem `put` (auch fehlend) oder `patch` (auch `null`) ersetzt alle Tags mit früherer HLC, spätere `add` bleiben. Die App setzt Tags nach dem Anlegen deshalb einzeln mit `add` und `remove` |
| `del` gegen späteres `patch` | Das Objekt bleibt gelöscht, der `patch` ändert nur die Felder im Papierkorb |
| `restore` | stellt ein gelöschtes Objekt wieder her, wenn seine HLC später als die des `del` ist |
| `purge` | hinterlässt einen dauerhaften Grabstein (nur Kennung und HLC). Jede spätere oder frühere Zeile zu dieser Kennung wird ignoriert, auch von einem Gerät, das lange offline war. Nur ein früherer `purge` ändert noch die HLC des Grabsteins |
| Anker einer endgültig gelöschten Annotation | gelten ohne eigene Zeile als endgültig gelöscht, auch ein Anker, den ein anderes Gerät erst danach berechnet und schreibt; seine Zeilen werden ignoriert. Die Regel gilt im lokalen Stand (Abschnitt 7, `docs/store.md`), nicht in `ObjectState`, das jedes Objekt für sich zusammenführt |
| Notiztext auf zwei Geräten zwischen zwei Abgleichen geändert | Jede Zeile, die `body` setzt, ist eine Fassung. Wer den Notiztext ändert, nennt in `base` die gültige Fassung und alle Fassungen mit gleichem Text (`ObjectState::base`), sonst kämen diese nach der Änderung als andere Fassungen wieder. Ersetzt sind die in `base` genannten und frühere Fassungen desselben Geräts, nach einem `put` auch alle Fassungen davor. Die spätere Fassung gilt. Jede andere nicht ersetzte Fassung mit anderem Text bleibt im Log und wird an der Notiz als „Andere Fassung“ angeboten, bis der Nutzer sie verwirft: ein `patch` mit dem gültigen Text, der in `base` zusätzlich die verworfene Fassung nennt |
| Position und Größe auf der Leinwand | ein Feld, nicht getrennt nach x und y |
| Verbindung (`edge`), deren Element gelöscht ist | gilt als gelöscht, solange das Element gelöscht ist |
| `review` | Ereignisse, keine Felder. Alle werden behalten, der Lernstand wird aus der Folge nach HLC berechnet |
| `readpos` | gilt je Gerät, jedes Gerät hat ein eigenes Objekt; angeboten wird die jüngste über alle Geräte nach der HLC ihres Felds `page` (`annotate_model::readpos::latest`), auch wenn sie auf einer früheren Seite steht; eine im Papierkorb zählt nicht |
| `document.alias` | Die kleinste Dokument-Kennung, die eine Zeile je genannt hat, gewinnt, unabhängig von der HLC; ein späteres `put`, ein `patch` mit `null` und eine größere Kennung ändern sie nicht, eine Kennung, die nicht kleiner als die des Dokuments ist, verstößt gegen das Format (Abschnitt 4) |

Diese Regeln sind als Eigenschaftstests festgeschrieben
(`crates/annotate-model/tests/merge_properties.rs`): Zufällige Änderungsfolgen
von bis zu vier simulierten Geräten, in beliebiger Reihenfolge, doppelt und mit
Lücken angewendet, ergeben auf jedem Gerät denselben Stand, und zwei Stände
zusammenzuführen ist kommutativ, assoziativ und idempotent. Jeder Fall der
Tabelle hat einen Tabellentest in `crates/annotate-model/tests/merge.rs`. Die
Fälle Verbindung und `review` bekommen ihre Tabellentests mit ihren Typen in #62 und
#67, die Dokumente eines Lernprojekts als Menge in #60.
`document.alias` und `versions` haben zusätzlich Eigenschaftstests mit Folgen auf
einem Dokument.

### 6.4 Dateizugriff

Der Kern greift über ein Trait auf Dateien zu (anhängen, exklusiv anlegen,
ersetzen, löschen, lesen ab Position, auflisten, herunterladen anstoßen). Löschen
nimmt eine Datei samt Platzhalter einer ausgelagerten, lässt Ordner stehen und
kehrt erst zurück, wenn das Löschen auf der Platte steht; es gilt nur für eigene
Konfliktkopien und den verdichteten Stand einer früheren eigenen Kennung (6.5, 7.1). Ersetzen schreibt
eine Datei ganz über eine temporäre Datei im selben Ordner, die dann an ihren Platz
rückt, so dass kein Leser ein Stück sieht; das gilt nur für Dateien eines einzigen
Schreibers, den Geräteeintrag (Abschnitt 3), nie für ein Log. Exklusiv anlegen heißt:
nur, wenn unter dem Pfad nichts liegt, entschieden vom Dateisystem in einem
Schritt (`O_EXCL`), nie durch Prüfen vor dem Schreiben; so entsteht
`library.json` auf einem Gerät genau einmal (Abschnitt 3). Beobachten ist keine Methode des Traits:
Die Hülle meldet eine Änderung, indem sie den Kern neu einlesen lässt. So ruft
der Kern nie in einen laufenden Aufruf zurück, und jede Plattform beobachtet
auf ihre Weise (Spike-Bericht `docs/spikes/icloud.md`).

- **Apple-Geräte:** Die Swift-Hülle implementiert das Trait (UniFFI Foreign Trait). Sie hängt Zeilen mit `NSFileCoordinator` an, legt Dateien ebenso koordiniert exklusiv an (ein iCloud-Platzhalter zählt als vorhanden), löscht koordiniert mit `.forDeleting` (samt Platzhalter), liest sie koordiniert, ohne je auf eine ausgelagerte Datei zu warten, und liest den Ordner beim Wechsel in den Vordergrund neu ein. Für die Logs listet sie nur deren Ordner auf, nicht die ganze Bibliothek. Meldet der Beobachter eine Änderung nur im Begleitordner, liest die App nur die Logs neu; auf dem iPad zusätzlich alle 5 Sekunden im Vordergrund, falls das System eine Änderung aus iCloud nicht meldet. Beobachtet wird auf dem iPad mit `NSFilePresenter`, nur solange die App im Vordergrund ist; auf dem Mac mit FSEvents, weil Syncthing, das Terminal und andere Programme dort an der Dateikoordination vorbei schreiben und ein Presenter davon nichts erfährt. In iCloud Drive sind Dateien auf dem iPad oft ausgelagert. Welche Logdatei nachzuladen ist, entscheidet der Kern: Die Hülle meldet sie beim Auflisten als nicht geladen, der Kern verlangt das Laden genau einmal, und die Hülle führt es mit `startDownloadingUbiquitousItem` aus. Dass sie da ist, sieht der Kern beim nächsten Durchlauf an ihrem Zustand. `NSMetadataQuery` wird nicht verwendet, weil sie für vom Nutzer gewählte Ordner außerhalb des App-Containers nicht zuverlässig meldet.
- **Windows, Linux, Android:** Der Kern nutzt Dateibeobachter und direkten Zugriff, unter Android über das Storage Access Framework, das die Kotlin-Hülle bereitstellt.
- Jede Logzeile wird vor der Rückmeldung an die Oberfläche mit `fsync` auf die Platte gebracht.

### 6.5 Lesen fremder Logs

- Die App liest neue Zeilen ab der gemerkten Position. Die Position rückt bis vor eine Zeile, auf die sie warten muss (unten), und hinter jede Zeile in Quarantäne.
- Eine Zeile ohne Zeilenende oder die letzte Zeile mit falscher Prüfsumme einer Datei wird beim nächsten Durchlauf erneut gelesen (der Sync-Dienst hat die Datei vielleicht noch nicht fertig übertragen). Ist sie nach 24 Stunden noch ungültig, kommt sie in **Quarantäne**: Sie wird nicht angewendet, steht im Fehlerprotokoll (Abschnitt 10) und in der Ansicht „Sync“ der Bibliothek (6.6), und die Zeilen danach werden gelesen. Solange gewartet wird, löscht das Gerät nichts endgültig.
- Steht hinter einer Zeile mit falscher Prüfsumme schon eine weitere Zeile mit Zeilenende, kommt sie sofort in Quarantäne: Sync-Dienste lassen eine Datei nicht in der Mitte halb übertragen. Hat die nächste Zeile mit richtiger Prüfsumme die `seq` direkt nach der Zeile davor, ist sie der Rest eines abgebrochenen Schreibens und es fehlt nichts; sonst ist sie beschädigt. So hält ein Absturz beim Schreiben die späteren Zeilen eines Geräts nicht einen Tag lang zurück, und von mehreren beschädigten Zeilen am Ende wartet nur die letzte. Schreibt ein Gerät hinter einer Zeile, die schon als beschädigt in Quarantäne steht, mit der passenden `seq` weiter, gilt sie nachträglich als Rest.
- Zeilen mit richtiger Prüfsumme, die gegen das Format verstoßen, kommen sofort in Quarantäne; die App liest hinter ihnen weiter. Zeilen einer neueren Formatversion und Zeilen aus der Zukunft (6.2) werden zurückgestellt und bei jedem Einlesen neu geprüft.
- Wird eine Datei kürzer als die gemerkte Position (Sync-Dienst hat eine ältere Fassung geliefert), liest die App sie ganz neu. Bereits angewendete Zeilen ändern nichts, weil das Zusammenführen idempotent ist (6.3); Zeilen in Quarantäne erkennt sie wieder und wartet nicht erneut.
- Konfliktkopien von Logdateien (`… (Konflikt).jsonl`, `….sync-conflict-….jsonl`, jede andere Datei auf `.jsonl` in einem Geräteordner) werden gelesen, auch die des eigenen Logs.
- **Eigene Konfliktkopien** übernimmt das Gerät und löscht sie (#186). Eigen sind die Kopien im Ordner der Kennung, unter der es schreibt, und in den Ordnern der Kennungen, die es selbst vorher getragen hat (`earlier` in `device.json`, Abschnitt 10, zusammen höchstens 16; nicht `replaces` aus den Geräteeinträgen, die jedes Mitglied einer geteilten Bibliothek ändern kann, #254); nach einer zurückgebrachten Fassung des eigenen Logs hat es ja eine neue Kennung genommen (6.1). Das geschieht nur nach einem vollständigen Abgleich (wie das Schreiben des verdichteten Stands, 7.1) und nur, wenn jede Datei des Ordners auf dem Gerät liegt; sonst fordert es die fehlenden an und wartet. Fehlt im Ordner eine Zeile der Kopie mit richtiger Prüfsumme (gleiche Zeit nach 6.2, ohne lesbare Zeit gleiche Bytes; auch Zeilen einer neueren Version oder aus der Zukunft), schreibt das Gerät diese Zeilen unverändert, in der Reihenfolge der Kopie, exklusiv (6.4) in eine neue Datei `adopted-<pruefsumme>.jsonl` im selben Ordner (Abschnitt 3) und löscht die Kopie erst, wenn diese Datei genau diese Bytes hat. Bricht es dazwischen ab, holt der nächste Abgleich das Löschen nach; eine nur zum Teil geschriebene Datei zählt mit ihren ganzen Zeilen, der Rest bekommt einen eigenen Namen (fehlt ihr schon die erste ganze Zeile, wird sie ergänzt). Zeilen mit falscher Prüfsumme gehen mit der Kopie, angewendet würden sie nie. Die übernommenen Zeilen behalten Nummer und Zeit: Mit neuer Nummer und Zeit im eigenen Log könnten sie neuere Änderungen anderer Geräte überschreiben, und mit alter Zeit im eigenen Log hielte das Gerät sein Log für fremd und nähme erneut eine neue Kennung. Einträge der Quarantäne zu gelöschten Kopien bleiben stehen. Konfliktkopien fremder Logs bleiben liegen und werden nur gelesen.

### 6.6 Sync-Prüfung

Jedes Gerät schreibt beim Öffnen einer Bibliothek und einmal am Tag
`devices/<geraet>.json` neu (nur das Datum, nicht die Uhrzeit; Abschnitt 3). Ein
Wolken-Knopf in der Kopfzeile der Bibliothek zeigt den Zustand des Abgleichs und
öffnet die Ansicht „Sync“ (`docs/app.md`, Abschnitt „Sync“, Regeln in
`docs/store.md`, Abschnitt „Sync-Prüfung“):

- **Geräte:** jedes Gerät mit Eintrag in `devices/` oder Logs, nach seinem System
  benannt („Mac“, „iPad“), mit „zuletzt aktiv“, der Größe seiner Änderungsdateien und
  der Zeit der jüngsten gelesenen Änderung. Eine Kennung, die ein anderer Eintrag in
  `replaces` nennt, fehlt, außer sie war in den letzten sieben Tagen aktiv.
- **Hinweis auf ein stilles Gerät:** Steht im Eintrag eines anderen Geräts ein Tag,
  der 7 bis 179 Tage zurückliegt, und kam von ihm in diesen sieben Tagen auch keine
  Logzeile an, zeigt die App: „Vom iPad kam seit 9 Tagen nichts an.
  Prüfen Sie, ob der Ordner ‚Amiscara Annotate‘ dort synchronisiert wird.“ Ältere
  Geräte gelten wie beim Löschen alter Logs (7) als ausgemustert und warnen nicht mehr.
- **Fehlende Änderungen:** Beginnt eine Monatsdatei eines Geräts mit einer höheren
  Nummer als der nach der letzten Zeile seiner Monatsdatei davor, und hält keine
  Konfliktkopie die fehlenden, zeigt die App „Vom iPad fehlen Änderungen zwischen
  2026-09 und 2026-11.“ Geprüft wird nur, wenn die frühere Datei geladen, bis zu ihrem
  Ende gelesen ist und auf keine Zeile in Übertragung wartet.
- **Übertragung und Quarantäne:** wie viele Logs noch geladen werden oder auf eine
  Zeile in Übertragung warten, und die Zeilen in Quarantäne mit ihrem Grund (6.5).
- **Gerät entfernen:** blendet ein Gerät nur auf diesem Gerät aus, bis sein Eintrag
  einen späteren Tag nennt, es also wieder etwas liefert
  (`removed-devices.json`, Abschnitt 10). Ein Entfernen für alle Geräte bräuchte eine
  neue Art Logzeile.

Neue Zeilen in Quarantäne, Logs, die sich nicht lesen lassen, ein Geräteeintrag, der
sich nicht schreiben lässt, und fehlende Änderungen stehen im Fehlerprotokoll
(Abschnitt 10), ein andauernder Fehler einmal je Start der App, bis er verschwunden ist.

### 6.7 Lebenszyklus auf iPad und iPhone

- Jede Änderung ist vor der Rückmeldung im Log (6.4). Beim Wechsel in den Hintergrund ist deshalb nur zu Ende zu schreiben, was noch auf dem Weg ins Log ist (getippter Text, wartende Striche und Löschungen, `docs/app.md`, Abschnitt „Freihand“); er gilt nicht als Schließen eines Dokuments: Das automatische Einbetten (5.4) beginnt dabei nicht.
- Beim Wechsel in den Hintergrund schließt die App laufende Schreibvorgänge (Log, Einbetten, Live-Export) mit `beginBackgroundTask` ab. Was nicht fertig wird, bricht sauber ab und läuft beim nächsten Start erneut; ein abgebrochenes Einbetten beim Schließen (5.4) holt erst das nächste Schließen des Dokuments nach, das Original bleibt bis dahin unverändert.
- Zusammenführen, Volltextindex, Embeddings und Verdichten laufen im Vordergrund und, wenn das System es erlaubt, als `BGProcessingTask`. Beim Start holt die App nach, was fehlt.

## 7. Verdichten und lokaler Stand

- **Lokaler Stand:** Jedes Gerät hält den zusammengeführten Stand als Cache (SQLite, fest in die App eingebaut, im Cache-Ordner der Bibliothek) mit der gelesenen Position je Log. Beim Start und bei jedem Neueinlesen liest es nur neue Zeilen, aus den Logs aller Geräte, je Log bis vor die erste ungültige Zeile (in den eigenen Logs übergeht es den abgeschlossenen Rest einer abgebrochenen Zeile). Fehlt der Cache, ist er kaputt oder gehört er zu einer anderen Version oder Bibliothek, baut es ihn aus den Logs neu. Jede Änderung steht zuerst im Log und dann im Cache; scheitert nur der Cache, gilt sie trotzdem (`docs/store.md`, Abschnitt „Lokaler Stand“).
- **Verdichteter Stand:** Jedes Gerät schreibt höchstens einmal am Tag `state/<geraet>.jsonl.zst`: alle Objekte, wie dieses Gerät sie sieht, mit der gelesenen Position in jedem Log. Ein Gerät mit leerem lokalem Stand (neues Gerät, gelöschter Cache, neue Version der Tabellen) startet vom jüngsten passenden Stand und liest nur die Zeilen danach. Das ergibt genau denselben Stand wie alle Logs; die Logs bleiben die Quelle, und ein unbrauchbarer Stand kostet nur Zeit. Aufbau und Regeln unten (7.1).
- **Alte Logs löschen** (#239): Ein Gerät löscht nur Monatsdateien aus seinem eigenen Ordner und nur, wenn jedes Gerät, das in den letzten 180 Tagen aktiv war, in seinem verdichteten Stand bestätigt, dass es sie gelesen hat. Geräte, die länger nicht aktiv waren, starten beim nächsten Mal vom verdichteten Stand.
- **Endgültig gelöscht heißt:** Beim Verdichten entfernt jedes Gerät die Inhalte endgültig gelöschter Objekte aus seinen eigenen Logs (die betroffenen Monatsdateien werden ohne diese Inhalte neu geschrieben, nur der Grabstein bleibt), aus seinem verdichteten Stand und aus seinen Sicherungen (Abschnitt 10; bis dahin bleibt endgültig gelöschter Text in den Sicherungen davor, bis die letzte davon fällt, #94). Ältere Versionen, die ein Sync-Dienst aufbewahrt (zum Beispiel der Versionsverlauf in Nextcloud), löscht die App nicht. So steht es auch in der Oberfläche.

### 7.1 Format des verdichteten Stands

Die Datei ist JSON Lines, komprimiert mit zstd (ein Frame), lesbar mit `zstd -dc state/<geraet>.jsonl.zst | jq .`. Jede Zeile ist kompaktes JSON ohne Leerzeichen mit den Feldern in der genannten Reihenfolge; ein Leser erkennt die Art einer Zeile an ihrem Anfang. Im Kopf, in den Positionen und bei `parent` fehlen Felder ohne Wert; im Stand eines Objekts stehen leere Felder als `null` (wie `alias` oder `purged` im Beispiel), und `"state":null` hat die feste Bedeutung unten.

| Zeile | Inhalt |
|---|---|
| Kopf, die erste | `{"v":1,"library":"<uuid>","device":"<uuid>","schema":4,"written":<ms>,"logs":[{"path","offset","seq","seq_end","first_seq","latest"}]}`: Formatversion der Datei (1), Kennung der Bibliothek aus `library.json`, das schreibende Gerät (wie im Dateinamen), Version der Zusammenführung (`schema`, die Version des lokalen Stands), Wanduhr beim Schreiben und je Log die gelesene Position (immer direkt hinter einem Zeilenende) mit der Nummer der letzten gelesenen Zeile, wo sie endet, der Nummer der ersten Zeile und der spätesten Zeit |
| Objekt, nach Typ und Kennung | `{"t":"annotation","id":"urn:uuid:…","parent":"urn:uuid:…","state":{…}}`: der zusammengeführte Stand nach 6.3 mit der Zeit jedes Felds, den Tags als Menge, Papierkorb, Notizfassungen und Grabstein (`ObjectState` in `annotate-model`); `parent` nur bei einem Anker (seine Annotation), `state` ist `null` nur bei einem Anker, der mit seiner Annotation endgültig gelöscht ist |
| zurückgestellt | `{"deferred":"future","path","offset","since","line"}`: eine Zeile in Quarantäne, die auf ihre Zeit (`future`) oder eine neuere App (`newer`) wartet, mit ihrem Text, damit das neue Gerät sie zu ihrer Zeit anwendet |
| Schluss, die letzte | `{"end":<Zeilen zwischen Kopf und Schluss>,"sha256":"<hex>"}`: SHA-256 über alle Bytes davor |

```
{"v":1,"library":"01937b00-0000-7000-8000-00000000000a","device":"01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e","schema":4,"written":1795183625000,"logs":[{"path":"Amiscara Annotate/log/01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e/2026-11.jsonl","offset":4210,"seq":12,"seq_end":4210,"first_seq":1,"latest":1795183620000}]}
{"t":"annotation","id":"urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f","state":{"t":"annotation","id":"urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f","doc":"urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b","alias":null,"put":[1795183600000,0,"01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e"],"fields":{"aa:style":{"hlc":[1795183600000,0,"01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e"],"value":{"kind":"highlight","color":"#FFD60A"}},…},"tags":{"elements":[],"removed":[],"whole":null},"trash":null,"versions":[],"replaced":[],"latest":[],"purged":null}}
{"end":1,"sha256":"…"}
```

- **Schreiben:** nach einem vollständigen Abgleich (kein Log ausgelagert, unlesbar oder wartend, `library.json` lesbar, Bibliothek nicht nur zum Lesen offen, Abschnitt 16), höchstens einmal am Tag in UTC und nur, wenn das Gerät seit dem letzten Stand etwas gelesen hat. Die Datei wird ganz ersetzt (6.4), nur das Gerät selbst schreibt sie. Nach dem Wechsel der Gerätekennung (6.1) löscht das Gerät die Datei der alten Kennung (und jeder früheren, 6.5), auch ausgelagert, sobald seine eigene auf dem Gerät liegt: Ein neues Gerät probierte sonst einen veralteten Stand (#186).
- **Übernehmen:** nur in einen leeren lokalen Stand, vor allem anderen Lesen. Die Dateien im Ordner `state/` mit genau dem Namen `<uuid>.jsonl.zst` zählen, die zuletzt geänderte zuerst; die erste brauchbare wird übernommen. Brauchbar ist sie nur mit `v` 1, derselben Bibliothek, demselben Gerät wie im Namen, demselben `schema` wie dieses Gerät, mindestens einer Position, Schluss mit stimmender Anzahl und Prüfsumme, nichts danach, keiner Zeile über 16 MiB, höchstens 64 MiB plus dem 200-Fachen ihrer Größe entpackt und nur mit Inhalt, den auch Logzeilen bringen könnten: Objekte, deren Stand zu Typ und Kennung der Zeile passt und nach den Regeln des Schemas gültig ist (Annotation und Dokument mit `put` als Ganzes samt Kennung und Dokument des `put`, ohne `put` als `patch`, jede Notizfassung als `body`, ein Anker mit der Ankerkennung aus Annotation und Fassung und dieser Annotation als `parent`, Fassungen eines Dokuments als SHA-256, Vorgaben der Bibliothek), keine Zeit mehr als 24 Stunden nach der Uhr dieses Geräts (6.2, auch nicht als späteste Zeit einer Position) und zurückgestellte Zeilen, die in einem Log stehen, höchstens 1 MB lang sind und sich lesen lassen wie beim Einlesen (`newer` aus einer neueren oder dieser Formatversion, `future` als Zeile; die Regeln des Formats prüft das Gerät, wenn sie fällig ist); sonst nimmt das Gerät die nächste oder liest alle Logs. Ein anderes `schema` heißt, dass die andere App nach anderen Regeln zusammengeführt hat oder Typen anders kennt: Ihr Stand könnte Änderungen fehlen lassen. Danach liest das Gerät die Logs ab den übernommenen Positionen (eine Datei, die hier kürzer ist oder noch fehlt, liest es von vorn) und lässt seine Uhr nach den spätesten Zeiten im Stand laufen, damit seine nächste Änderung sie überholt.
- **Ausgelagert:** Liegt kein Stand auf dem Gerät, aber einer ausgelagert (auf dem iPad mit iCloud der Normalfall), fordert das Gerät ihn einmal an. Solange auch Logs ausgelagert sind, wartet es bis zu 60 Sekunden ab der ersten Anforderung auf ihn, ohne die Logs zu lesen; danach liest es alle Logs. Liegen alle Logs auf dem Gerät, liest es sie gleich: Sie geben sofort den ganzen Stand, und in der Wartezeit entstünden sonst Änderungen gegen einen leeren Stand.
- **Bestätigung:** Die Positionen im Kopf sagen, was das Gerät gelesen hat. Darauf stützt sich das Löschen alter Logs (unten, #239, #94); es muss einen Stand im aktuellen `schema` voraussetzen, weil ein Gerät einer anderen Version sonst weder Stand noch Logs nutzen kann.

## 8. Lerndaten

| Typ | Inhalt |
|---|---|
| `project` | Name, zugeordnete Dokumente (Menge), Einstellungen der Wiederholung (Tageslimit, Ziel-Behaltensquote) |
| `excerpt` | Verweis auf eine Markierung oder einen Bildausschnitt (Seite, Rechteck, Datei in `assets/`), Text, Projekt |
| `node` | Element auf der Leinwand: Auszug oder eigene Notiz, Position und Größe (ein Feld), Farbe, Gruppe |
| `edge` | Verbindung zwischen zwei Elementen, optional mit Beschriftung |
| `card` | Art (`qa`, `cloze`, `occlusion`), Vorderseite, Rückseite oder Lücken (Zeichenbereiche) oder verdeckte Rechtecke, Verweis auf Auszug, ausgesetzt ja oder nein |
| `review` | Karteikarte, Zeitpunkt, Zeitzone des Geräts, Bewertung (1 bis 4), Dauer |

- Lernprojekte sind Objekte in den Logs der Bibliothek, in der ihre Dokumente liegen. Dokumente aus mehreren Bibliotheken in einem Projekt sind nicht möglich.
- Die Mindmap ist eine Leinwand mit Baum-Layout. Gespeichert werden nur Elemente, die der Nutzer selbst verschoben hat, die übrigen ordnet das Layout.
- Planung der Wiederholung mit FSRS: Fälligkeit, Stabilität und Schwierigkeit berechnet die App aus den Bewertungen. Ein Lerntag beginnt um 4 Uhr in der Zeitzone, die mit der Bewertung gespeichert ist. Das Tageslimit gilt je Gerät; über mehrere Geräte offline kann es überschritten werden, das zeigt die Statistik an.

## 9. Vorschläge von KI und Agenten

Vorschläge sind eigene Objekte (`suggestion`) mit dem vorgeschlagenen Objekt,
Quelle (Anbieter oder Agent, Modell), Zeitpunkt und Status (offen, angenommen,
abgelehnt). Annehmen schreibt das eigentliche Objekt als neue Änderung mit
`generator` (5.1), der Vorschlag bleibt als angenommen stehen.

- Vorschläge liegen in der Bibliothek, damit man auf dem iPad annehmen kann, was ein Agent am Mac vorgeschlagen hat.
- Ein Agent darf höchstens 200 offene Vorschläge je Bibliothek haben und höchstens 500 je Stunde anlegen. Ein Vorschlag ist höchstens 20.000 Zeichen groß.
- Abgelehnte Vorschläge werden nach 30 Tagen endgültig gelöscht.

## 10. Datenordner der App

| Datei | Inhalt |
|---|---|
| `device.json` | Gerätekennung `{"v":1,"id":"<uuid>"}`, von Sicherungen ausgeschlossen (6.1); nach einem Wechsel nennt das optionale Feld `earlier` die Kennungen davor, neueste zuerst, höchstens 15 (6.5, eigene Konfliktkopien); nicht lesbar wird sie zu `device.json.broken-<ms>` und durch eine neue Kennung ersetzt, mit höherem `v` bleibt sie unangetastet |
| `settings.toml` | Einstellungen, Autorname, Werkzeuge, KI-Anbieter (ohne Schlüssel), Zustimmungen je KI-Anbieter, Regeln und Agentenrechte je Bibliothek (nach Bibliothek-Kennung und Pfad). `author` steht ganz oben, der Abschnitt `[app]` mit eigener `version` (1) enthält `page_theme`, das globale Erscheinungsbild (`docs/store.md`, Abschnitt „Einstellungen“). Die Werkzeuge stehen im Abschnitt `[tools]` mit eigener `version` (1): Breite je Werkzeug und bis zu zwölf Favoriten aus Werkzeug, Farbe und Breite, nur für dieses Gerät (`docs/store.md`, Abschnitt „Werkzeuge“); nicht lesbar wird die Datei zu `settings.toml.broken-<ms>`, mit höherer `version` bleibt sie unangetastet |
| `libraries.json` | bekannte Bibliotheken: `{"v":1,"libraries":[{"id","name","path","bookmark"}]}`, Kennung (UUID), Anzeigename, Pfad beim letzten Auflösen und Bookmark als Hex (Mac: Security-Scoped) |
| `shelf.json` | Favoriten und „Zuletzt“ dieses Geräts: `{"v":1,"favorites":[{"library","path"}],"recent":[{"target","size","modified_ms","opened_ms"}]}`; `target` ist `{"kind":"library","library","path"}` oder für eine einzeln geöffnete Datei `{"kind":"single","name","bookmark"}`, höchstens 30, neueste zuerst |
| `single/` | Begleitdaten von Einzeldokumenten (Abschnitt 4) in `single/Amiscara Annotate/`, aufgebaut wie der Begleitordner einer Bibliothek (Abschnitt 3): `single/` ist wie der Ordner einer Bibliothek ohne PDFs, mit eigener `library.json` und eigenen Farbbedeutungen, die für alle Einzeldateien dieses Geräts gelten; nicht synchronisiert, der lokale Stand liegt im Cache unter `state/single/` |
| `exports.json` | Live-Exporte dieses Geräts (#43): `{"v":1,"exports":[{"library","bookmark","path","template","enabled","documents":{"<dokument>":{"file","fingerprint","front_matter"}}}]}`, je Bibliothek Zielordner (Bookmark als Hex, Pfad), Vorlage, ein oder aus und je Dokument Dateiname, Fingerabdruck des letzten Stands und Prüfsumme des zuletzt geschriebenen Front Matter; atomar geschrieben, nicht lesbar wird sie zu `exports.json.broken-<ms>`, mit höherem `v` bleibt sie unangetastet (`docs/export.md`, Abschnitt „Live-Export“) |
| `templates/` | eigene Vorlagen des Markdown-Exports, je Vorlage eine Datei `<Name>.md`, nur auf diesem Gerät; die Standardvorlage ist eingebaut (Abschnitt 12, `docs/export.md`) |
| `reading.json` | Lesestelle je Dokument: Seite, Stelle in der Seite, Ansicht, Deckblatt und Zoom, mit Zeitpunkt; höchstens 2000 Dokumente, das am längsten nicht gelesene fällt weg. Schlüssel ist der Pfad der Datei, nur auf diesem Gerät: der schnelle Ort beim Öffnen, bevor die Datei erkannt ist. Was die anderen Geräte sehen, steht als `readpos` im Log der Bibliothek (6.2); nach Umbenennen oder Verschieben bietet die App die Stelle von dort an |
| `mcp-clients.json`, `mcp-log/` | MCP-Clients mit Hash ihres Tokens, Agenten-Protokoll (90 Tage) |
| `errors.jsonl` | Fehlerprotokoll der Sync-Prüfung (6.5, 6.6), je Ereignis eine Zeile `{"v":1,"time","library","level","kind","path","detail"}`: Zeit in UTC, Kennung der Bibliothek, `error` oder `hint` (Rest eines abgebrochenen Schreibens, übernommene eigene Konfliktkopie, zurückgeholte eigene Logzeilen), Art (`quarantine`, `unreadable`, `device-entry`, `gap`, `adopted`, `adopt`, `backup` für eine gescheiterte tägliche Sicherung, #255, `restored` für eigene Logzeilen, die aus der Sicherung zurückkamen, #58, `embed` für ein gescheitertes Einbetten beim Schließen, #49, und für einen Fehler nach dem Ersetzen des PDFs beim Einbetten oder Zurücknehmen, #329, immer ein `hint`), Pfad der Datei in der Bibliothek und kurzer Grund, nie der Inhalt einer Zeile; 90 Tage, auf dem Mac aus der Ansicht „Sync“ im Finder erreichbar |
| `removed-devices.json` | in der Ansicht „Sync“ entfernte Geräte dieses Geräts (6.6): `{"v":1,"removed":[{"library","device","active"}]}`, das Gerät bleibt ausgeblendet, bis sein Eintrag einen späteren Tag als `active` nennt. Eigene Datei statt `settings.toml`, weil es kein Wert ist, den jemand einstellt |
| `backup/<jjjj-mm-tt>/<bibliothek>.jsonl.zst` | tägliche Sicherung des zusammengeführten Stands aller Geräte je Bibliothek (auch `single/`), in der Form des verdichteten Stands (7.1), geschrieben nach einem vollständigen Abgleich höchstens einmal am Tag in UTC; die App behält je Bibliothek die 14 jüngsten (#39, `docs/store.md`, Abschnitt „Sicherung“). Zurückgespielt wird in der Ansicht „Sync“, dort nur die Sicherungen dieser Bibliothek, auch die ihrer Kennung vor einem verlorenen Begleitordner; diese Kennung merkt sich nur der lokale Stand im Cache (`previous_library`, #255) |
| `backup/<jjjj-mm-tt>/<bibliothek>.logs.jsonl.zst` | tägliche Sicherung der eigenen Logzeilen je Bibliothek (#58): die Zeilen der Monatsdateien und der Dateien `adopted-…` in den Ordnern aller eigenen Kennungen (6.5), Byte für Byte, ohne Konfliktkopien; geschrieben im selben Durchlauf wie die Sicherung des Stands, die App behält davon ebenfalls die 14 jüngsten (`docs/store.md`, Abschnitt „Sicherung der eigenen Logzeilen“) |

`libraries.json`, `shelf.json`, `exports.json` und `removed-devices.json` schreibt die App atomar
(temporäre Datei, umbenennen). Favoriten und „Zuletzt“ hängen am Pfad des Dokuments in seiner
Bibliothek und gelten nur für dieses Gerät, bis M4 sie abgleicht; nach
Umbenennen oder Verschieben sind sie weg. Eine nicht lesbare Datei wird zu
`<name>.broken-<ms>`, eine Datei mit höherem `v` lässt die App unangetastet und
meldet, dass sie von einer neueren Version stammt.

Agentenrechte und KI-Regeln liegen hier und nicht in der Bibliothek. Eine
fremde Bibliothek bringt so keine Rechte mit. Die KI-Obergrenze, die eine
Bibliothek als Vorgabe trägt, kann die Regeln eines Geräts nur einschränken,
nie erweitern.

Die tägliche Sicherung schützt vor dem häufigsten echten Schaden: Ein Gerät
löscht den Ordner `Amiscara Annotate/`, und der Sync-Dienst verteilt das
Löschen auf alle anderen. Aus der Sicherung lässt sich die Bibliothek
wiederherstellen: Das Gerät schreibt jedes Dokument, jede Annotation und jeden Anker
der Sicherung, die die Bibliothek gar nicht mehr kennt, als neue Änderung in sein
eigenes Log (`put` mit den Feldern, ein Objekt aus dem Papierkorb danach mit `del`),
nie die Datei selbst in die Bibliothek: Nur die Logs sind die Quelle, und ein Stand,
der nur in verdichteten Ständen stünde, wäre beim nächsten Neuaufbau aus den Logs weg.
Was die Bibliothek noch kennt, auch im Papierkorb oder als Grabstein, bleibt, wie es
ist; eine neuere Änderung, die dieses Gerät schon gelesen hat, geht so nicht verloren.
Kennt sie ein Objekt nur noch aus Änderungen nach dem Verlust (ohne `put`), kommt das
`put` der Sicherung mit diesen Änderungen obenauf zurück (zusammengeführt wie in 6.3).
Zurück kommen die Felder mit der Zeit des Zurückspielens, nicht ihr Verlauf und keine
anderen Fassungen einer Notiz. Zurückspielen soll deshalb nur ein Gerät: Die
zurückgespielten Felder gewinnen gegen alles, was das Gerät noch nicht gelesen hat,
auch gegen den neueren Stand aus der Sicherung eines anderen Geräts. Tragen zwei
Bibliotheken dieselbe Kennung (eine kopierte Bibliothek, #93), teilen sie sich die
Sicherung des Tages.
Endgültig Gelöschtes, Lesestellen und Gerätenamen (jedes Gerät schreibt nur seine
eigenen) kommen nicht zurück, die Farbbedeutungen nur, solange die Bibliothek die
Standardfarben hat. Eine Sicherung mit anderer Version des lokalen Stands (`schema`)
lässt sich nicht zurückspielen; nach einem Update schreibt die App am selben Tag eine
neue.

Die Sicherung des Stands hilft nicht, wenn nur ein Log dieses Geräts verloren geht (eine
Monatsdatei oder der ganze Geräteordner unter `log/`): Jedes Gerät zeigt die Änderungen
dann weiter aus seinem lokalen Stand an, aber keine Datei der Bibliothek enthält sie mehr,
und mit dem nächsten Neuaufbau der lokalen Stände sind sie überall weg. Deshalb sichert
jedes Gerät zusätzlich die Zeilen seiner eigenen Logs (`<bibliothek>.logs.jsonl.zst`,
#58). Die Datei bleibt draußen: Beim ersten vollständigen Abgleich des Tages vergleicht
das Gerät die jüngste brauchbare Sicherung seiner Logs mit den Dateien seiner Geräteordner
(nur der Kennungen aus seiner `device.json`) und schreibt jede Zeile, die dort fehlt,
unverändert, mit ihrer alten Nummer und Zeit, in eine neue Datei
`adopted-<prüfsumme>.jsonl` im selben Ordner, wie bei einer übernommenen Konfliktkopie
(6.5). So überschreibt nichts eine neuere Änderung, die Fassungen einer Notiz kommen mit
ihrer Zeit zurück, und jedes Gerät liest die Zeilen wie jedes Log. Liegt eine
zurückgeholte Nummer über der letzten Zeile der aktuellen Kennung, nimmt das Gerät sofort
eine neue Kennung, damit es keine Nummer doppelt vergibt. Das Fehlerprotokoll vermerkt das
als Hinweis `restored`. Von selbst geschieht das nur aus einer Sicherung, die neben dem
lokalen Stand dieser Bibliothek entstand (Feld `cache` im Kopf), und nie in einen Ordner,
der eine andere Zeile mit derselben Nummer hält: So bekommt eine kopierte Bibliothek mit
derselben Kennung keine Zeilen der anderen. Danach schreibt es die Sicherung des Tages,
die die zurückgeholten Zeilen enthält. Zurückgeholt wird nur bis zur letzten Sicherung:
Änderungen danach fehlen. Beim Zurückspielen in der Ansicht „Sync“ kommen die Zeilen aus
der Sicherung der Logs desselben Tags zuerst zurück, danach nur noch, was sie nicht
bringen, aus der Sicherung des Stands. Nach einem verlorenen Begleitordner bringt das
meist nichts: Die neu angelegte Bibliothek hat unter derselben Kennung schon neue Zeilen
mit denselben Nummern.

## 11. Cache

| Inhalt | Aufbau | Grenze |
|---|---|---|
| Lokaler Stand | aus den Logs (7), je Bibliothek ein Ordner `state/<Bibliothek>/`, von Sicherungen ausgeschlossen | |
| Seitenkacheln | beim Rendern | Standard 1 GB, älteste zuerst weg |
| Miniaturen | beim ersten Anzeigen | ohne Grenze, klein |
| Volltextindex | beim Hinzufügen und bei Änderungen, im Hintergrund, nur für Dateien, die auf dem Gerät vorhanden sind | |
| Semantischer Index (Embeddings) | nur wenn KI eingerichtet, lokal berechnet | |
| Extrahierter Seitentext | für Suche und Neu-Verankerung | |

Auf iPad und iPhone lädt die App für den Index keine ausgelagerten PDFs aus
iCloud herunter. Suchergebnisse zeigen an, wie viele Dokumente nicht durchsucht
wurden, und bieten an, sie zu laden.

## 12. Export

- **Markdown:** Vorlage mit Platzhaltern (`{{title}}`, `{{authors}}`, `{{file}}`, `{{date}}`, `{{#annotations}}…{{/annotations}}`, `{{quote}}`, `{{note}}`, `{{page}}`, `{{color}}`, `{{color_meaning}}`, `{{tags}}`, `{{hashtags}}`, `{{tag}}`, `{{author}}`, `{{link}}`, `{{generator}}`, `{{orphaned}}`), Abschnitten und umgekehrten Abschnitten; ein unbekannter Platzhalter ist ein Fehler mit Zeilennummer. Standardvorlage mit Front Matter für Obsidian und mit Quellenangabe des Dokuments, eigene Vorlagen nur auf dem Gerät (Abschnitt 10). Sprache und Regeln in `docs/export.md`.
- **Live-Export:** Die App schreibt nur den Bereich zwischen `<!-- amiscara-annotate:begin -->` und `<!-- amiscara-annotate:end -->` neu. Text außerhalb bleibt erhalten. Die erste Zeile im Bereich ist die Kennung `<!-- amiscara-annotate:device=<gerät> doc=<dokument> -->`. Ein Exportziel gehört genau einem Gerät. Bedient ein zweites Gerät dasselbe Ziel (erkennbar an der Kennung im verwalteten Bereich), warnt die App und schreibt nicht. Das Front Matter der Vorlage steht vor dem Bereich und wird nur ersetzt, solange es so ist, wie die App es geschrieben hat (`docs/export.md`, Abschnitt „Live-Export“).
- **Rücksprung-Link:** `amiscara-annotate://open?lib=<bibliothek>&doc=<dokument>&page=<n>&annot=<annotation>`. Kennungen als UUID in Kleinbuchstaben mit Bindestrichen ohne `urn:uuid:`, `lib` aus `library.json`, `page` ab 1; der Link auf ein Dokument hat nur `lib` und `doc`. Kennt das Gerät die Bibliothek nicht, öffnet die App eine Erklärung statt eines Fehlers.
- **XFDF, JSON:** XFDF für den Austausch mit anderen PDF-Programmen, JSON als W3C-Annotation-Collection.
- **Rechte im PDF:** Verbietet ein PDF das Kopieren von Inhalt (Rechte-Flags, abgefragt mit `FPDF_GetDocPermissions`), exportiert die App Zitate daraus nicht, legt mit „Kopieren“ und ⌘C keinen Text aus dem PDF (Auswahl, Zitat einer Markierung) in die Zwischenablage, sendet keinen Text an KI-Anbieter und gibt über MCP keinen Text heraus. Lesen und Annotieren bleiben möglich, Notizen werden weiter exportiert, eigener Text in Notizen und Textfeldern bleibt kopierbar. Lässt sich das Recht nicht lesen, gilt Kopieren als verboten.

## 13. Datenflüsse nach außen

| Fluss | Wann | Was |
|---|---|---|
| Sync | immer | nur über den vom Nutzer gewählten Ordner. Die App spricht selbst mit keinem Dienst, Ausnahme ist der direkte WebDAV-Zugang ab V1 mit den Zugangsdaten des Nutzers |
| KI | nur wenn eingerichtet, erlaubt und je Anbieter zugestimmt | Frage und benötigter Text an den gewählten Anbieter, Anzeige vorher |
| Metadaten | nur auf Klick | DOI an Crossref |
| Updates | Mac außerhalb des Stores | Update-Prüfung über Sparkle einmal am Tag und Download bei GitHub (Releases von `toolwerk/amiscara-annotate`), dabei fällt dort die IP-Adresse an, die Anfrage nennt Name und Version der App und von Sparkle und, wie jede Anfrage über macOS, die bevorzugten Sprachen, kein Systemprofil; abschaltbar unter „Allgemein“ |
| Fehlerberichte | noch nicht vorhanden; dann nur auf ausdrücklichen Wunsch | als vorausgefüllte E-Mail mit Vorschau, kein eigener Dienst |

Keine Telemetrie. Was beim Download, bei der Update-Prüfung und auf den Webseiten
(GitHub), bei TestFlight (Apple) und bei E-Mails an den Support anfällt, beschreibt die
Datenschutzerklärung in `site/datenschutz.html` (Entwurf bis zur Freigabe,
`docs/release.md`, Abschnitt „Webseiten“). Sie nennt nur, was es schon gibt: KI, WebDAV,
Metadaten und Fehlerberichte kommen mit der jeweiligen Funktion dazu. Wer hier einen
Datenfluss ändert, ändert sie mit.

## 14. Sicherheit

- **PDFs sind nicht vertrauenswürdig.** Gerendert wird mit der Engine im Kern, JavaScript in PDFs wird nie ausgeführt, Formularberechnungen nur in einer eingeschränkten Teilmenge ab V1. Auf dem Mac läuft das Rendern ab V1.5 in einem eigenen XPC-Dienst ohne Netz- und Dateizugriff. Das Trait der Engine ist von Anfang an so geschnitten, dass es über eine Prozessgrenze passt (keine Zeiger, Kacheln als Bytes).
- **Bibliotheksordner sind nicht vertrauenswürdig** (geteilte Ordner). Logzeilen prüft der Leser der App nach den Regeln des Schemas (Abschnitt 16), Größen begrenzt (Zeile 1 MB, Notiz 100.000 Zeichen), Pfade in `assets/` nur als Hash-Name, nie mit `/` oder `..`. Einen verdichteten Stand prüft er ebenso (7.1): nur Inhalt, den auch Logzeilen bringen könnten, mit begrenzter Größe. Wer schreiben darf, ist dabei nicht prüfbar: Ein Mitglied einer geteilten Bibliothek kann einen Stand unter beliebiger Gerätekennung ablegen, dessen Positionen hinter Zeilen anderer Geräte stehen, ohne deren Objekte; ein neues Gerät, das ihn übernimmt, liest diese Zeilen dann nicht. Mit Logs allein kann ein Mitglied Zeilen hinzufügen, aber keine fremden verbergen. Bis das Erkennen geteilter Bibliotheken kommt (#93), ist das eine bekannte Grenze. Ein gelöschter Cache hilft dagegen nicht, weil der leere Stand wieder den jüngsten Stand übernimmt, und ein Gerät, das einen solchen Stand übernommen hat, schreibt die Lücke in seinen eigenen weiter; erst eine neue Version der Zusammenführung (`schema`) baut den Stand auf jedem Gerät aus allen Logs.
- **Text aus PDFs und Notizen kann Anweisungen an Agenten enthalten.** Agenten bekommen ihn als Daten gekennzeichnet, und alles, was ein Agent anlegt, ist ein Vorschlag.
- **Geheimnisse** nur im Schlüsselbund bzw. Secret Store, nie in Bibliothek, Logs oder `settings.toml`.

## 15. Aufbewahrung und Löschen

| Daten | Frist |
|---|---|
| Gelöschte Annotationen, Auszüge, Karteikarten | 30 Tage im Papierkorb, dann `purge`, geschrieben von dem Gerät, das die Frist zuerst beim Start oder Neueinlesen sieht (jedes Gerät prüft sie, damit sie nicht an einem ausgemusterten Gerät hängt); die Anker einer Annotation gehen mit (6.3). Inhalte verschwinden beim nächsten Verdichten aus den Dateien der App (7) |
| Abgelehnte Vorschläge | 30 Tage |
| Logs | bis zum Verdichten (7) |
| Agenten-Protokoll | 90 Tage |
| Fehlerprotokoll `errors.jsonl` | 90 Tage, gekürzt beim Start der App |
| Sicherungen im Datenordner | die 14 jüngsten je Bibliothek (10) |
| Begleitdaten eines Dokuments, dessen Datei fehlt | bleiben, bis der Nutzer sie im Bereich „Fehlende Dokumente“ löscht |
| Bibliothek entfernen | löscht nur den Eintrag in der App; „Begleitdaten löschen“ entfernt zusätzlich den Ordner `Amiscara Annotate/` nach Rückfrage |

## 16. Formatversion

`library.json` trägt die Formatversion der Bibliothek, jede Logzeile ihre
eigene. Neue Felder sind immer optional, ältere Apps ignorieren unbekannte
Felder, Typen, Operationen und Arten und lassen sie beim Weiterschreiben
unberührt. Solange nur Felder hinzukommen, bleibt die Formatversion 1.

Das Format beschreibt ein JSON-Schema (Draft 2020-12) in `schema/v1/`:
`logline.schema.json` für die Zeile, `annotation.schema.json`,
`anchor.schema.json`, `document.schema.json` und `library.schema.json` für den Inhalt
von `put` (und `patch`, soweit das Schema es beschreibt), `device.schema.json` für den
Geräteeintrag `devices/<geraet>.json`, `collection.schema.json` für den Export als JSON
(Abschnitt 12, `docs/export.md`). Die Kennungen (`$id`) beginnen mit
`https://staude.net/ns/amiscara-annotate/v1/`. Die App prüft Zeilen mit ihrem
eigenen Leser (`annotate-model`), ohne Schema-Prüfer; Tests zeigen, dass Leser und
Schema dieselben Zeilen annehmen und ablehnen. Nur der Leser kennt Länge,
Prüfsumme, die Gleichheit von `id` und `doc` mit `data`, die Kennung des Ankers
und dass dessen `chars` nicht mit dem Anfang nach dem Ende stehen, dazu, dass
keine Farbe der Vorgaben einer Bibliothek in anderer Schreibung doppelt steht. Eine neue
Hauptversion des Formats gibt es nur mit Migration, und eine ältere App, die
eine neuere Hauptversion findet, öffnet die Bibliothek nur zum Lesen: Sie zeigt
die Annotationen, schreibt aber nichts in den Begleitordner, weder Zeilen noch
ihren Geräteeintrag, bis sie aktualisiert ist. Maßgeblich ist
`v` in `library.json` als ganze Zahl; fehlt sie oder ist die Datei kaputt, gilt die
Bibliothek nicht als neuer. Der verdichtete Stand trägt eine eigene Formatversion `v` und die Version
der Zusammenführung `schema` (7.1); ein Gerät übernimmt ihn nur, wenn beide zu ihm passen.

## 17. Offene Punkte

- Startzeit bei großen Bibliotheken messen (M4): reicht der lokale Stand, oder braucht es zusätzlich ein Verzeichnis der Dokumente?
- Größe der Logs bei viel Freihand: ob die Delta-Kodierung reicht.
