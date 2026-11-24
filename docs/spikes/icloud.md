# Spike: iCloud-Bibliothek über ein UniFFI Foreign Trait

Stand: 21.11.2026, Issue #8 (M1-08). Gebaut und geprüft auf einem Mac mit Apple Silicon, macOS 27.2.1, Xcode 27.2 (27B52), Swift 6.4.2, uniffi 0.32.2. Die Versuchs-App und der Ablauf der Versuche stehen in [`spikes/icloud/README.md`](../../spikes/icloud/README.md).

> Die Messwerte auf echten Geräten fehlen noch: Sie brauchen ein iPad, auf dem die App mit dem Entwickler-Team signiert installiert wird, und einen Mac mit derselben Apple-ID. Jede offene Stelle ist unten als **offen** markiert. Alles andere steht fest.

## Ziel

Bevor M4 den Abgleich über iCloud baut, muss feststehen, ob der Rust-Kern eine Bibliothek in einem vom Nutzer gewählten iCloud-Ordner auf dem iPad zuverlässig sieht: ausgelagerte Dateien erkennen und nachladen, fremde Änderungen ohne Neustart mitbekommen, eigene Zeilen dauerhaft anhängen. Der Dateizugriff liegt dabei in der Swift-Hülle (`NSFileCoordinator`, `NSFilePresenter`), aufgerufen vom Kern über ein UniFFI Foreign Trait ([Datenkonzept, Abschnitt 6.4](../datenkonzept.md)).

## Aufbau

Drei Teile, zwei davon dauerhaft:

- **Kern** (`crates/annotate-core/src/library.rs`, bleibt): `LibraryFiles` ist das Trait mit `list`, `read_from(path, offset)`, `append(path, data)` und `start_download(path)`, alles mit relativen Pfaden und `FileError { NotFound, NotDownloaded, Io }`. `Library` hält die Leseposition je Logdatei, liest ab dort nur die neuen Bytes, schneidet hinter dem letzten Zeilenumbruch ab, hält je Logdatei die letzten 20 Zeilen und fordert eine ausgelagerte Logdatei genau einmal an, solange sie in der Auflistung bleibt. `append_line` nimmt nur Pfade unter `Amiscara Annotate/log/` (dem Begleitordner nach [Abschnitt 3](../datenkonzept.md); der Kern gibt den Ordner als `LOG_FOLDER` heraus, die Hülle holt ihn über `libraryLogFolder()` statt ihn abzuschreiben) und lehnt eine Zeile mit Zeilenumbruch ab; eine leere Zeile bleibt eine Zeile und fällt nicht aus dem Abbild. Scheitert das Neueinlesen nach dem Schreiben, ist das kein Schreibfehler: Die Zeile steht, und der Aufrufer bekommt den Grund getrennt (`AppendResult`), damit er sie nicht ein zweites Mal schreibt. Geprüft mit einer Bibliothek im Speicher (21 Tests).
- **Hülle** (`crates/annotate-ffi/src/lib.rs`, bleibt): `#[uniffi::export(foreign)] trait LibraryFiles` erzeugt in Swift das Protokoll `LibraryFiles`, das die App erfüllt; `AnnotateLibrary` ist der Griff auf `Library`. `FileAccessError` ist **nicht** `flat_error`, weil Swift ihn wirft und jeder Fall als er selbst ankommen muss.
- **Versuchs-App** (`spikes/icloud/`, Wegwerf): eigenes xcodegen-Projekt für Mac und iPad. `ICloudFiles` erfüllt das Protokoll, `FolderPresenter` beobachtet den Ordner und löst nach 200 ms Ruhe einen Durchlauf aus, `SpikeModel` hält den Kern auf einer seriellen Hintergrund-Queue, `ContentView` zeigt Dateien, Logzeilen und die Verzögerung je Zeile. Der Beobachter wird dem `NSFileCoordinator` von `ICloudFiles` übergeben: Sonst meldete er auch die eigenen Schreibvorgänge als Änderung, und Versuch 1 könnte nicht mehr zwischen „iCloud hat gemeldet“ und „ich habe selbst geschrieben“ unterscheiden.

Die Bibliothek ist ein vom Nutzer gewählter Ordner, kein eigener iCloud-Speicher der App: Die App hat **keine** iCloud-Berechtigung und kommt über die Dateiauswahl des Systems (`.fileImporter` mit `.folder`) an den Ordner.

## Ergebnis je Frage

### Trägt die Form des Traits?

Ja. `#[uniffi::export(foreign)]` auf ein Trait mit `Send + Sync` erzeugt in Swift `public protocol LibraryFiles: AnyObject, Sendable` mit `list() throws -> [FileEntry]`, `readFrom(path:offset:) throws -> Data`, `append(path:data:) throws` und `startDownload(path:) throws`. Der Konstruktor `AnnotateLibrary(files:)` nimmt die Swift-Instanz, der Kern ruft sie danach aus dem Thread auf, der `refresh` oder `append_line` aufgerufen hat. Ein Durchlauf ist ganz unter dem Lock des Kerns, Auflisten eingeschlossen: Zwei gleichzeitige Durchläufe können sich nicht verschränken und eine alte Auflistung auf eine neuere Leseposition anwenden. Der Swift-Probelauf (`scripts/ffi-smoke.sh`) erfüllt das Protokoll im Speicher und prüft Anhängen, genau eine Anforderung je ausgelagerter Datei und einen in Swift geworfenen `NotFound`, der den Durchlauf nicht abbricht.

Zwei Dinge sind dabei wichtig:

- **Kein Rückruf.** Der Kern ruft die Methoden unter seinem eigenen `Mutex` auf. Eine Umsetzung in Swift darf deshalb nie in `AnnotateLibrary` zurückrufen, sonst steht alles. Das steht als Regel am Trait auf beiden Seiten.
- **Fehler ohne `flat_error`.** Nur so kommt ein in Swift geworfenes `FileAccessError.NotFound` als `FileError::NotFound` im Kern an. Jeder andere in Swift geworfene Fehler landet über `From<UnexpectedUniFFICallbackError>` als `Io` mit Text, statt den Prozess abzubrechen.

### Taucht eine ausgelagerte Datei als `.icloud`-Platzhalter oder mit echtem Namen auf?

**Offen.** Auf dem Mac ist der Platzhalter `.<name>.icloud` eine versteckte Datei, auf dem iPad meldet das System eine ausgelagerte Datei nach Dokumentation mit echtem Namen und `ubiquitousItemDownloadingStatus == .notDownloaded`. `ICloudFiles.list` kommt mit beidem zurecht: Es läuft den Ordner ohne `.skipsHiddenFiles` ab, überspringt versteckte Namen bis auf die `.icloud`-Platzhalter, bildet einen Platzhalter auf den echten Pfad ab und lässt bei doppeltem Treffer den lokalen Eintrag gewinnen. Welcher Weg auf dem iPad tatsächlich greift, muss der Versuch zeigen; am Trait ändert sich dadurch nichts.

Drei Zustände kennt `ubiquitousItemDownloadingStatus`: `.notDownloaded` ist ausgelagert, `.current` ist da und aktuell, `.downloaded` ist da, aber in der Cloud liegt eine neuere Fassung. Der Spike behandelt die letzten beiden gleich als lokal, weil beide lesbar sind. Für M4 ist `.downloaded` interessant: Es ist genau die Lage, in der eine Zeile schon geschrieben, aber noch nicht hier ist, und ein Hinweis in der Oberfläche („Stand wird noch geladen“) wäre damit möglich.

### Meldet `NSFilePresenter` fremde Änderungen?

**Offen** für iCloud auf dem Gerät. Gebaut ist: `FolderPresenter` meldet sich mit `NSFileCoordinator.addFilePresenter` auf den Ordner an und reagiert auf `presentedItemDidChange`, `presentedSubitemDidChange(at:)`, `presentedSubitemDidAppear(at:)`, `presentedSubitem(at:didMoveTo:)` und `accommodatePresentedSubitemDeletion`. Jede Meldung startet einen Timer von 200 ms neu; erst danach läuft ein Durchlauf des Kerns. Eine Übertragung mit vielen Einzelmeldungen löst so einen Durchlauf aus, nicht hundert. Ob die Meldungen bei einer Änderung, die iCloud von einem anderen Gerät bringt, zuverlässig und ohne `NSMetadataQuery` kommen, ist genau die Frage von Versuch 1.

### Verzögerung Mac -> iPad: Median und Maximum

**Offen.** Die App misst sie selbst: Jede Zeile trägt die Schreibzeit als ISO 8601 mit Millisekunden, und die Anzeige nennt zu jeder Zeile „Verzögerung N ms“, die erste Anzeige auf diesem Gerät minus dieser Zeit. Zeilen, die beim Wählen des Ordners schon dort lagen, stehen als „beim Start vorhanden, nicht gemessen“ da: Ihre Zeit liegt beliebig weit zurück und verdürbe Median und Maximum. Versuch 1 liefert mindestens zehn echte Werte.

Der Wert ist „Uhr hier minus Uhr im Schreibgerät“, der Gangunterschied beider Geräteuhren geht also voll ein. Bei einigen Sekunden Verzögerung fällt das nicht auf, bei einigen hundert Millisekunden entscheidet es mit. Wer den Wert genauer braucht, prüft vorher, ob beide Geräte dieselbe Netzwerkzeit nehmen, und notiert im Bericht, dass die Zahl Übertragung plus Uhrengang ist.

### Kommen Änderungen nach dem Hintergrund nach?

**Offen** auf dem Gerät. Gebaut ist der Weg: `ContentView` liest beim Wechsel auf `.active` neu ein, unabhängig davon, ob der Presenter im Hintergrund etwas gemeldet hat (das Neueinlesen im Vordergrund steht in [Abschnitt 6.4](../datenkonzept.md), der Lebenszyklus in 6.7). Weil der Kern die Leseposition je Logdatei hält und nur die neuen Bytes liest, kostet dieses Neueinlesen nichts, wenn nichts passiert ist.

### Wie lange dauert das Nachladen einer ausgelagerten Datei?

**Offen.** `startDownloadingUbiquitousItem` kehrt sofort zurück, die Datei ist erst später da. Der Kern zeigt sie in der Zwischenzeit als `Downloading` und fordert sie nicht noch einmal an, bis sie wieder `Local` ist. Versuch 2 liefert die Dauer für ein PDF mittlerer Größe.

### Welche Berechtigungen braucht die App?

Fest. Auf dem Mac genügen die Sandbox (`com.apple.security.app-sandbox`) und `com.apple.security.files.user-selected.read-write`; eine iCloud-Berechtigung (`com.apple.developer.icloud-container-identifiers`) ist nicht nötig, weil die App keinen eigenen iCloud-Speicher anlegt, sondern den Ordner nimmt, den der Nutzer wählt. Auf dem iPad reicht die Dateiauswahl ohne zusätzliche Berechtigung. Zwei Punkte sind dabei zu beachten:

- Der gewählte Ordner braucht `startAccessingSecurityScopedResource()`; ohne das schlägt jeder Zugriff fehl. Der Spike hält den Zugriff nur für die Laufzeit offen.
- Über einen Neustart hinaus trägt das nicht: Dafür braucht es ein Security-Scoped Bookmark. Der Spike verzichtet bewusst darauf, M4 braucht es.

### Fallen mit Swift 6

Drei, alle gelöst, alle auch für M4 gültig:

- Das erzeugte Protokoll ist `Sendable`. Die Umsetzung ist deshalb eine `final class … @unchecked Sendable`; veränderlicher Zustand liegt hinter einem eigenen Lock (`NSLock` im Probelauf). `ICloudFiles` hält keinen veränderlichen Zustand, aber einen über die Laufzeit geteilten `NSFileCoordinator`; dass das ohne Lock trägt, liegt daran, dass alle Aufrufe über die eine serielle Queue des Modells laufen, nicht am fehlenden Zustand. Für M4 ist das die Bedingung, nicht die Ausnahme: Wer das Trait aus mehreren Queues bedient, braucht einen Lock.
- Der Kern darf nicht auf dem Hauptthread laufen: `refresh` und `append_line` lesen und schreiben Dateien. Im Spike ist das Modell `@MainActor @Observable` und schickt jeden Aufruf auf eine serielle `DispatchQueue`, das Ergebnis geht über `Task { @MainActor … }` zurück.
- Der Rückruf des Presenters ist eine `@Sendable`-Closure aus einer fremden Queue. Sie hüpft über `Task { @MainActor … }` auf das Modell, statt dort direkt zu arbeiten.

### Wo die Lese-Logik an ihre Grenze kommt

Drei Stellen, die der Spike bewusst offen lässt und die M4 kennen muss:

- **Gleich lang, anderer Inhalt.** Der Kern erkennt eine kürzer gewordene Datei (Größe unter der Leseposition) und liest sie dann ganz neu. Wird eine Datei auf genau die Leseposition gekürzt oder gleich lang mit anderem Inhalt geliefert, bleibt die Position stehen. Beim reinen Anhängen kommt das nicht vor; in M4 fängt es die Prüfsumme je Zeile und die fortlaufende Nummer je Gerät ([Datenkonzept, Abschnitt 6.5](../datenkonzept.md)).
- **Auflisten sperrt die Wurzel.** `list` läuft heute in *einem* koordinierten Lesezugriff auf den Wurzelordner. Bei einigen hundert Dateien hält das die Koordination über den ganzen Lauf, auch gegen die iCloud-Maschinerie. Mit Punkt 3 der Empfehlung fällt das weg, weil dann nur noch die Unterordner der Logs abgelaufen werden.
- **Datei und Ordner anlegen.** Das Anlegen läuft im Spike innerhalb der Koordination des Schreibzugriffs, das Anlegen der Zwischenordner (`createDirectory`) ist davon nicht erfasst. Weil jedes Gerät nur in seinen eigenen Ordner `Amiscara Annotate/log/<gerätekennung>/` schreibt, treffen sich zwei Geräte dort nicht. M4 darf sich darauf nicht verlassen, sobald eine Datei von mehreren Geräten angelegt werden kann.

### Hält `append` seine Zusage?

Ja, mit Vorbehalt. `ICloudFiles.append` legt Ordner und Datei an, schreibt unter `NSFileCoordinator` mit `.forMerging` am Ende der Datei und ruft `FileHandle.synchronize()`, bevor es zurückkehrt. Damit ist die Zeile auf der Platte, bevor der Kern sie bestätigt ([Datenkonzept, Abschnitt 6.4](../datenkonzept.md)). Dass die Zeile danach auch beim anderen Gerät ankommt, hängt an iCloud und ist Versuch 1.

## Empfehlung für M2-08 und M4-03

Zwei Arbeitspakete setzen auf diesen Spike auf: M2-08 (#17, Dateibeobachter und ausgelagerte Dateien) und M4-03 (#35, Dateizugriff über die Swift-Hülle mit Live-Aktualisierung). M2-08 kommt zuerst und baut die Swift-Seite des Traits; die Punkte 1 bis 6 gelten dort genauso, der Abgleich der Logs selbst erst in M4-03.


1. **Trait wie hier übernehmen.** `list`, `read_from(path, offset)`, `append(path, data)` und `start_download(path)` mit relativen Pfaden und den drei Fehlerfällen genügen für den Abgleich. Die Wurzel ist die Bibliothek selbst, nicht ihr Begleitordner: Nur so sieht `list` auch die PDFs. Wo die Begleitdaten liegen, sagt der Kern (`DATA_FOLDER`, `LOG_FOLDER`, über die Hülle als `libraryDataFolder()` und `libraryLogFolder()`); die Hülle schreibt den Pfad nie selbst hin. `annotate-core::library` und die Hülle in `annotate-ffi` entstehen in diesem Spike schon im echten Kern und bleiben; M4-03 baut die Swift-Seite daneben neu (nicht aus `spikes/icloud/` kopiert, aber mit denselben Bausteinen).
2. **Beobachten bleibt Sache der Hülle, nicht eine Methode des Traits.** Der Kern hat keine Methode „beobachte“: Die Hülle meldet eine Änderung, indem sie `refresh` aufruft. Das hält den Kern frei von Rückrufen in laufende Aufrufe und passt zu den Plattformen, die ganz anders beobachten (Dateibeobachter, Storage Access Framework).
3. **Gezielt einlesen statt die ganze Bibliothek auflisten.** `list` läuft heute bei jedem Durchlauf den ganzen Ordner ab. Für eine Bibliothek mit einigen hundert PDFs ist das pro Änderung zu viel. M2-08 braucht deshalb zwei Wege: die Dateien unter `Amiscara Annotate/` (`log/`, `devices/`, `state/`) gezielt lesen, mit einem Durchlauf nur über diese Unterordner, und die Liste der Dokumente seltener und angestoßen durch den Presenter mit dem geänderten Pfad. Das Trait trägt das ohne Änderung, wenn `list` einen Unterordner als Wurzel nehmen kann; diese Erweiterung (`list_folder(path)`) ist der eine Punkt, der in M2-08 dazukommt.
4. **Rückfallebene.** Wenn der Presenter in Versuch 1 Änderungen nicht oder zu spät meldet, bleibt der Weg, in der App einen Takt mitlaufen zu lassen (alle 5 bis 10 Sekunden `refresh`, solange sie im Vordergrund ist) und zusätzlich beim Wechsel in den Vordergrund neu einzulesen. Weil der Kern die Leseposition hält, kostet ein Durchlauf ohne Änderung nur das Auflisten, mit Punkt 3 also wenig. `NSMetadataQuery` bleibt außen vor: Für vom Nutzer gewählte Ordner außerhalb des App-Containers meldet sie nicht zuverlässig (Datenkonzept, Abschnitt 6.4).
5. **Die Hülle darf nichts raten.** Ob eine Logdatei etwas Neues hat, entscheidet der Kern an der Größe, die die Hülle meldet. Eine Hülle, die die Größe nicht feststellen kann und deshalb `0` meldet, macht ihre Logdatei für immer unsichtbar: Der Kern hält sie für zu Ende gelesen. `ICloudFiles` wirft deshalb `Io`, wenn weder `fileSizeKey` noch die Dateiattribute eine Größe liefern, und auch dann, wenn ein Unterordner sich nicht auflisten lässt. Lieber eine Fehlermeldung in der Oberfläche als eine lautlos halbe Bibliothek.
6. **Ausgelagerte Datei vor dem Lesen abfangen.** Ein koordinierter Lesezugriff auf eine ausgelagerte Datei wartet, bis iCloud sie geliefert hat, ohne Zeitgrenze, und der Kern hält dabei sein Lock. `ICloudFiles.readFrom` prüft deshalb vorher den Downloadstatus (und auf dem Mac den `.icloud`-Nachbarn) und meldet `NotDownloaded`; der Kern stößt dann das Laden an und fragt beim nächsten Durchlauf wieder. M2-08 muss das genauso halten, sonst friert die App für die Dauer eines Downloads ein.
7. **Security-Scoped Bookmark von Anfang an.** Ohne Bookmark ist die Bibliothek nach jedem Start neu zu wählen; der Spike verzichtet darauf und ist deshalb bei jedem Start neu zu richten. Das Bookmark gehört zu M2-07 (#16, Ordner wählen), wo auch das Erledigt-Kriterium „Zugriff auf den Ordner bleibt nach Neustart erhalten“ steht. M2-08 und M4-03 bauen darauf.

Stand nach M2-08: #17 hat nur Beobachten und das Laden ausgelagerter PDFs gebaut. Die Swift-Seite des Traits (Punkte 1, 3, 5 und 6) kommt mit der Suche (#127) bzw. dem Abgleich (#35).

Stand nach M4-03: Punkte 3, 5 und 6 sind erledigt. `list_folder` steht im Trait aller Plattformen, der Store listet damit nur noch die Logs auf; die Swift-Hülle liest über `LibraryFileReader` koordiniert und meldet eine ausgelagerte Datei als nicht geladen, statt auf sie zu warten; Größen kommen aus `FolderScanner`, das ohne Größe einen Fehler meldet. Punkt 4 ist als Takt alle 5 Sekunden auf dem iPad eingebaut, ob er nötig ist, zeigt das Log „Abgleich … nach Takt“ auf dem Gerät (`docs/app.md`, „Abgleich“).

## Was offen bleibt

| Punkt | Woher die Antwort kommt |
|---|---|
| Platzhalter oder echter Name auf dem iPad | Versuch 2 |
| Meldet der Presenter Änderungen aus iCloud | Versuch 1 |
| Median und Maximum der Verzögerung Mac -> iPad | Versuch 1, mindestens 10 Zeilen |
| Kommen zwei Zeilen nach dem Hintergrund nach | Versuch 3 |
| Dauer des Nachladens einer ausgelagerten Datei | Versuch 2 |

Die Versuche stehen in [`spikes/icloud/README.md`](../../spikes/icloud/README.md), Abschnitt „Ablauf der Versuche“. Sobald sie gelaufen sind, gehören ihre Werte hier in die Abschnitte oben und diese Tabelle fällt weg.
