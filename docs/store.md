# Store: Kennungen und eigene Logs

Der Store schreibt die Änderungen dieses Geräts in die Bibliothek. Jedes Gerät hat eine eigene zufällige Kennung und hängt nur an seine eigenen Monatsdateien `Amiscara Annotate/log/<geraet>/<jjjj-mm>.jsonl` an. Eine Zeile gilt erst als geschrieben, wenn sie auf der Platte steht. So geht keine bestätigte Änderung verloren, und zwei Geräte schreiben nie in dieselbe Datei (`docs/datenkonzept.md`, Abschnitte 3, 6.1, 6.2 und 6.4). Beim ersten Öffnen einer Bibliothek legt der Store ihre Kennung `library.json` und die Erklärdatei `LIESMICH.txt` an.

Die App bindet den Store mit den Markierungen an (#27). Bis dahin nutzen ihn nur die Tests.

## Aufbau

Crate `annotate-store`:

- **`files`:** `LibraryFiles`, das Trait für den Dateizugriff einer Bibliothek (auflisten, ab Position lesen, anhängen, Laden anstoßen), mit `FileEntry`, `FileState`, `FileError` und den Ordnern `DATA_FOLDER`, `LOG_FOLDER` und `DEVICES_FOLDER`. Das Trait lag bisher in `annotate-core`; der Kern führt es unter demselben Namen weiter (`annotate_core::library`), `annotate-ffi` bleibt unverändert.
- **`fs`:** `FsFiles`, das Trait direkt auf dem Dateisystem, für Windows, Linux und die Tests. `append` schreibt und ruft `sync_all` (auf Apple `F_FULLFSYNC`), bei einer neuen Datei unter Unix zusätzlich für ihren Ordner und für den Ordner über jedem dafür neu angelegten Ordner. Pfade außerhalb der Bibliothek (`..`, absolut) weist es ab.
- **`clock`:** `WallClock` mit `SystemClock`, dazu `month_of` (`jjjj-mm`) und `date_of` (`jjjj-mm-tt`) in UTC, ohne weitere Abhängigkeit.
- **`device`:** `DeviceIdentity`, die Kennung des Geräts.
- **`library`:** `create_library_files`, Kennung und Erklärdatei der Bibliothek, mit `LIBRARY_FILE`, `README_FILE` und `LIBRARY_FORMAT`.
- **`log`:** `LogStore`, die eigenen Logs in einer Bibliothek.

## Gerätekennung

`DeviceIdentity::open(datenordner)` liest `device.json` im Datenordner der App: `{"v":1,"id":"<uuid>"}`, die Kennung als UUID ohne `urn:uuid:`.

| Fall | Verhalten |
|---|---|
| Datei fehlt | neue Kennung (UUIDv7), atomar geschrieben: temporäre Datei, `sync_all`, umbenennen, unter Unix danach den Ordner synchronisieren (ein Fehler dabei zählt nicht) |
| kein JSON, `v` fehlt oder ist keine Zahl ab 1, Kennung fehlt oder ungültig | Datei wird `device.json.broken-<ms>`, neue Kennung |
| `v` größer 1 | Fehler `NewerFormat`, die Datei bleibt unverändert |

Eine Sicherung enthält `device.json` nicht. Nach dem Wiederherstellen fehlt die Datei, und das Gerät bekommt eine neue Kennung. Den Ausschluss setzt die Hülle mit `DeviceIdentity::path()`: auf Mac und iPad `isExcludedFromBackup`, sobald die App den Store anbindet (#27).

`renew(alte)` schreibt eine neue Kennung, wenn die aktuelle noch `alte` ist; sonst gibt es die aktuelle zurück, weil ein anderer Store sie schon erneuert hat. Scheitert das Schreiben, bleibt die alte. Eine Kennung gilt für alle Bibliotheken der App; die Stores aller Bibliotheken teilen sich eine `DeviceIdentity` (als `Arc`).

Kommt ein Gerät samt `device.json` zurück (unter Windows und Linux möglich, wenn eine Sicherung den Datenordner enthält), fällt das erst auf, wenn das alte Gerät weiterschreibt: Dann findet einer der beiden fremde Zeilen in seinem Log und wechselt sofort die Kennung.

## Kennung der Bibliothek

`create_library_files(files)` legt im Ordner `Amiscara Annotate/` zwei Dateien an, solange dort keine `library.json` liegt (Datenkonzept, Abschnitte 3 und 16):

```json
{"v":1,"id":"01937b00-0000-7000-8000-00000000000a"}
```

`library.json` ist eine Zeile mit Zeilenende: `v` ist die Formatversion der Bibliothek, `id` ihre Kennung (UUIDv7 ohne `urn:uuid:`). `LIESMICH.txt` erklärt in ein paar Sätzen, was der Ordner ist und dass er nicht gelöscht werden sollte.

| Fall | Verhalten |
|---|---|
| `library.json` fehlt | zuerst `LIESMICH.txt`, wenn sie fehlt, dann `library.json` mit neuer Kennung |
| `library.json` liegt da, auch ausgelagert, kaputt oder aus einer neueren Version | nichts, auch keine `LIESMICH.txt` |
| `library.json` lässt sich nicht lesen (anderer Fehler als „fehlt“ oder „nicht geladen“) | Fehler, nichts geschrieben |

Die Formatversion wertet dieser Schritt nicht aus: Dass eine ältere App eine Bibliothek mit neuerer Hauptversion nur zum Lesen öffnet (Datenkonzept, Abschnitt 16), prüft der Store noch nicht.

`LIESMICH.txt` kommt zuerst, damit `library.json` nur eine vollständig angelegte Bibliothek kennzeichnet: Bricht das Anlegen dazwischen ab, ergänzt das nächste Öffnen nur `library.json`. Danach schreibt der Store beide Dateien nie mehr. `LogStore::open` ruft die Funktion auf; die Bibliothek entsteht damit, sobald das erste Gerät in ihr schreibt, nicht schon beim Hinzufügen des Ordners in der App.

## Geräteeintrag

`LogStore::open` legt `devices/<geraet>.json` in der Bibliothek an, wenn die Datei fehlt:

```json
{"v":1,"platform":"macos","format":1,"active":"2026-11-23"}
```

`platform` ist das Betriebssystem (`macos`, `ios`, `windows`, `linux`, `android`), `format` die Formatversion der Logzeilen, `active` der Tag in UTC. Liegt die Datei da (auch ausgelagert), schreibt der Store nichts. Das Trait kann nur anhängen; „Zuletzt aktiv“ täglich neu zu schreiben folgt mit der Sync-Prüfung (#36).

## Öffnen

`LogStore::open(files, identity, clock)`, ein Store je Bibliothek und Prozess:

1. Kennung und Erklärdatei der Bibliothek anlegen, wenn `library.json` fehlt, und den Geräteeintrag, wenn er fehlt.
2. Einmal auflisten. Eigene Logdateien sind `log/<geraet>/<jjjj-mm>.jsonl` genau in der Schreibweise, die der Store selbst schreibt (Jahr mindestens vierstellig ohne weitere führende Null, Monat 01 bis 12); andere Namen (auch Konfliktkopien) übergeht der Store, sie liest #33.
3. Die neueste Datei ist nicht geladen: Laden anstoßen, Fehler `NotDownloaded(pfad)`. Die Hülle öffnet erneut, sobald die Datei da ist. Auf dem iPad kann iCloud auch die eigenen Logs auslagern.
4. Die neueste Datei ganz lesen. Endet sie nicht auf einem Zeilenende (ein Schreiben brach ab), hängt der Store `\n` an, sobald feststeht, dass die Logs dem Gerät gehören (Schritt 5); in ein fremdes Log schreibt er nicht. Die halbe Zeile bleibt als ungültige Zeile stehen.
5. Gültig sind Zeilen, die `LogLine::decode` annimmt; ungültige übergeht der Store. Die gültigen müssen mit `seq` lückenlos um 1 steigen und die Kennung dieses Geräts in `hlc` tragen. Sonst schreibt ein anderes Gerät unter dieser Kennung: Der Store erneuert die Kennung, legt deren Geräteeintrag an und beginnt bei `seq` 1 mit einer Uhr nach der spätesten Zeit der Datei; Zeiten mehr als 24 Stunden nach der Wanduhr übernimmt sie nicht (Datenkonzept 6.2), sonst trüge eine vorgestellte Uhr des anderen Geräts alle weiteren Zeilen in die Zukunft.
6. Hat die neueste Datei keine gültige Zeile, gilt die Datei davor für `seq` und Uhr, und so weiter. Ohne gültige Zeile beginnt `seq` bei 1.
7. Die Uhr läuft mit `HlcClock::resume` ab der spätesten eigenen Zeit weiter, auch wenn die Wanduhr zurückgestellt wurde.

## Anhängen

`LogStore::append(Change { op, t, id, doc, base, data })` gibt `Appended { line, path, end }` zurück, sobald die Zeile auf der Platte steht. Der Store hält dabei seine Sperre.

1. Hat die gemeinsame `DeviceIdentity` inzwischen eine andere Kennung (ein Store einer anderen Bibliothek hat sie erneuert), schreibt der Store ab jetzt unter ihr: Geräteeintrag, `seq` ab 1, Uhr nach der bisherigen.
2. Ist ein früheres Anhängen gescheitert, klärt der Store zuerst, was davon in der Datei steht (unten).
3. `hlc = tick(jetzt)`, `seq` = letzte + 1. Die Zeile muss `LogLine::validate` bestehen und höchstens `MAX_LINE_BYTES` lang sein, sonst Fehler, ohne zu schreiben.
4. Die Datei ist der Monat von `hlc.millis`, nie ein älterer Monat als die neueste eigene Datei.
5. Vor dem Schreiben prüft der Store, dass die Datei so endet, wie er sie verlassen hat: Er liest ab dem Byte vor der gemerkten Länge und erwartet genau das eigene letzte Zeilenende (bei Länge 0: keine Datei oder eine leere). Mehr Bytes heißen, dass ein anderer schreibt; weniger, dass ein Sync-Dienst eine ältere Fassung zurückgebracht hat. Beginnt ein neuer Monat, prüft der Store das zusätzlich für die bisherige Datei, sonst bliebe eine Kopie des Geräts unbemerkt, die dort mit denselben Nummern weiterschreibt; ist die bisherige Datei ausgelagert, entfällt diese Prüfung, statt das Schreiben aufzuhalten. In beiden Fällen erneuert der Store die Kennung, legt den Geräteeintrag an und schreibt die Zeile unter der neuen Kennung mit `seq` 1 und einer Zeit nach der letzten eigenen. Eine ausgelagerte Datei ergibt `NotDownloaded`.
6. Anhängen mit Zeilenende über `LibraryFiles::append`. Erst danach steigen `seq` und die gemerkte Länge.

### Nach einem gescheiterten Anhängen

Der Store merkt sich die versuchten Bytes und liest vor dem nächsten Anhängen ab der alten Länge:

| In der Datei | Folge |
|---|---|
| nichts | vergessen, `seq` bleibt |
| genau die Zeile | gilt als geschrieben, `seq` steigt |
| ein Anfang der Zeile | `\n` anhängen; `seq` steigt nur, wenn das Stück die ganze Zeile ohne Zeilenende ist |
| ein Anfang der Zeile mit Zeilenende (ein früherer Versuch hat ihn schon abgeschlossen) | übernehmen, `seq` bleibt |
| anderes, oder die Datei ist kürzer | fremd: neue Kennung wie oben |

Scheitert das Lesen oder das Zeilenende, bleibt der Versuch gemerkt, und das nächste Anhängen klärt erneut.

## Pflichten der Hülle

- `LibraryFiles::append` kehrt erst zurück, wenn die Bytes auf der Platte stehen (`fsync`, auf Apple `F_FULLFSYNC`). Auf Apple-Geräten implementiert die Swift-Hülle das Trait mit `NSFileCoordinator`.
- Ein Store je Bibliothek und Prozess, alle mit derselben `DeviceIdentity`. Der Befehl `amiscara-annotate` schreibt nie selbst, sondern über die laufende App.
- `device.json` von Sicherungen ausschließen (`DeviceIdentity::path()`).
- Nach `NotDownloaded` den Store erneut öffnen bzw. das Anhängen wiederholen, sobald die Datei geladen ist.

## Tests

- `src/log/tests.rs` mit einer Bibliothek im Speicher, die Schreiben abschneiden und Lesen scheitern lassen kann: Geräteeintrag einmal, erste Zeile, Weiterzählen nach dem Öffnen (auch mit zurückgestellter Uhr), Monatswechsel, halbe Zeile beim Öffnen und nach einem Fehler, Lücke, doppelte Nummer und fremde Zeit beim Öffnen (ein fremdes Log bleibt dabei unberührt), fremde und fehlende Bytes vor dem Schreiben, auch in der Datei des Vormonats, ausgelagerte eigene Datei, wiederhergestellte Sicherung.
- `src/library.rs`: neue Bibliothek, vorhandene (auch kaputte, neuere und ausgelagerte) `library.json` bleibt unberührt, zwei Geräte legen gleichzeitig an, Datei kommt zwischen Prüfen und Schreiben an, abgebrochenes Anlegen, Lesefehler; dazu in `src/log/tests.rs`, dass `LogStore::open` beide Dateien einmal anlegt.
- `src/device.rs`: neue, stabile, kaputte und neuere Datei, Datenordner ohne `device.json`, gescheitertes Erneuern.
- `tests/crash.rs`: Ein Kindprozess schreibt über `FsFiles` und meldet jede bestätigte Zeile; nach mindestens 200 wird er hart beendet, dreimal hintereinander. Jede gemeldete Zeile muss gültig im Log stehen, `seq` lückenlos, und der nächste Store schreibt unter derselben Kennung mit der folgenden Nummer.

## Grenzen

- Schreibt eine Kopie des Geräts mit derselben Kennung in einem Monat, in dem das Gerät selbst nichts geschrieben hat, sieht das Gerät beim nächsten Monatswechsel nur seine letzte und die neue Datei und vergibt dieselben Nummern ein zweites Mal. Die Kopie erkennt das, sobald sie weiterschreibt (fremde Bytes in ihrer neuen Monatsdatei), und wechselt die Kennung, wie im Abschnitt „Gerätekennung“ für ein zurückgekehrtes Gerät beschrieben.
- Legen zwei Geräte dieselbe Bibliothek an, bevor der Sync-Dienst die Dateien des anderen gebracht hat, schreibt jedes seine eigene `library.json`. Der Dienst behält eine und legt die andere als Konfliktkopie ab oder ersetzt sie; der Store schreibt keine vorhandene `library.json` neu. Kommt die Datei des anderen Geräts genau zwischen Prüfen und Schreiben an, hängt das Gerät seine Zeile an; maßgeblich ist immer die erste Zeile. Für `LIESMICH.txt` gilt dasselbe Zeitfenster: Der Text kann dann doppelt dastehen, oder der Sync-Dienst legt eine Konfliktkopie an. Wer die Kennung liest, folgt mit #24 und #25.
- Bricht das Schreiben von `library.json` mitten in der Zeile ab, bleibt sie halb stehen, weil der Store sie nie neu schreibt. Eine halbe `LIESMICH.txt` bleibt ebenso stehen; das nächste Öffnen ergänzt nur `library.json`.
- Bricht schon das Anlegen des Geräteeintrags ab, bleibt er halb stehen, weil der Store ihn nur anlegt, wenn er fehlt. Das Neuschreiben mit der Sync-Prüfung (#36) behebt das.
- Eine halbe Zeile bleibt im Log stehen, weil Logs nur wachsen. Wie andere Geräte damit umgehen, regelt das Lesen fremder Logs (#33).
- Einzeldokumente (`single/` im Datenordner) und das Übernehmen eigener Konfliktkopien gehören nicht zu diesem Schritt.
- `sync_all` ist auf Apple-Geräten langsam; ob eine Markierung in 50 ms auf der Platte steht, misst #27.
