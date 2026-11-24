# Store: Kennungen, eigene Logs und lokaler Stand

Der Store schreibt die Änderungen dieses Geräts in die Bibliothek. Jedes Gerät hat eine eigene zufällige Kennung und hängt nur an seine eigenen Monatsdateien `Amiscara Annotate/log/<geraet>/<jjjj-mm>.jsonl` an. Eine Zeile gilt erst als geschrieben, wenn sie auf der Platte steht. So geht keine bestätigte Änderung verloren, und zwei Geräte schreiben nie in dieselbe Datei (`docs/datenkonzept.md`, Abschnitte 3, 6.1, 6.2 und 6.4). Beim ersten Öffnen einer Bibliothek legt der Store ihre Kennung `library.json` und die Erklärdatei `LIESMICH.txt` an. Den zusammengeführten Stand aller Geräte hält er als Cache in SQLite, der sich jederzeit aus den Logs neu aufbauen lässt, mit einem Papierkorb von 30 Tagen (Abschnitte 7 und 15).

Die App nutzt den Store für die Markierungen (`annotate_core::markups`, Abschnitt „Markierungen“ unten, `docs/app.md`).

## Aufbau

Crate `annotate-store`:

- **`files`:** `LibraryFiles`, das Trait für den Dateizugriff einer Bibliothek (auflisten, einen Ordner auflisten, ab Position lesen, anhängen, exklusiv anlegen, Laden anstoßen), mit `FileEntry`, `FileState`, `FileError` und den Ordnern `DATA_FOLDER`, `LOG_FOLDER` und `DEVICES_FOLDER`. Das Trait lag bisher in `annotate-core`; der Kern führt es unter demselben Namen weiter (`annotate_core::library`), `annotate-ffi` bleibt unverändert.
- **`fs`:** `FsFiles`, das Trait direkt auf dem Dateisystem, für Windows, Linux und die Tests. `append` schreibt und ruft `sync_all` (auf Apple `F_FULLFSYNC`), bei einer neuen Datei unter Unix zusätzlich für ihren Ordner und für den Ordner über jedem dafür neu angelegten Ordner. `create_new` öffnet mit `create_new` (`O_CREAT | O_EXCL`), meldet eine vorhandene Datei als `false` und bringt eine neue wie `append` auf die Platte. `list_folder` läuft nur den Ordner ab, ein fehlender ist leer. Pfade außerhalb der Bibliothek (`..`, absolut) weist es ab.
- **`clock`:** `WallClock` mit `SystemClock`, dazu `month_of` (`jjjj-mm`) und `date_of` (`jjjj-mm-tt`) in UTC, ohne weitere Abhängigkeit.
- **`device`:** `DeviceIdentity`, die Kennung des Geräts.
- **`documents`:** `DocumentFacts`, `Recognition` und `MissingDocument` für das Erkennen von Dokumenten, dazu `sha256_hex`, `text_fingerprint` und `normalize_path` (`sha2` und `unicode-normalization`, beide MIT/Apache-2.0).
- **`library`:** `create_library_files` und `read_library_id`, Kennung und Erklärdatei der Bibliothek, mit `LIBRARY_FILE`, `README_FILE` und `LIBRARY_FORMAT`.
- **`log`:** `LogStore`, die eigenen Logs in einer Bibliothek.
- **`state`:** `LocalState`, der lokale Stand in SQLite (`rusqlite` mit fest eingebauter SQLite, Feature `bundled`, weil iPad und Android dem Kern keine verlässliche SQLite des Systems bieten; die App wird dadurch etwa 1,5 MB größer).
- **`store`:** `LibraryStore`, die Stelle, über die die App schreibt und abfragt: eigene Logs und lokaler Stand hinter einer Sperre; in `store/recognize.rs` das Erkennen von Dokumenten (Abschnitt „Dokumente“).

## Gerätekennung

`DeviceIdentity::open(datenordner)` liest `device.json` im Datenordner der App: `{"v":1,"id":"<uuid>"}`, die Kennung als UUID ohne `urn:uuid:`.

| Fall | Verhalten |
|---|---|
| Datei fehlt | neue Kennung (UUIDv7), atomar geschrieben: temporäre Datei, `sync_all`, umbenennen, unter Unix danach den Ordner synchronisieren (ein Fehler dabei zählt nicht) |
| kein JSON, `v` fehlt oder ist keine Zahl ab 1, Kennung fehlt oder ungültig | Datei wird `device.json.broken-<ms>`, neue Kennung |
| `v` größer 1 | Fehler `NewerFormat`, die Datei bleibt unverändert |

Eine Sicherung enthält `device.json` nicht. Nach dem Wiederherstellen fehlt die Datei, und das Gerät bekommt eine neue Kennung. Den Ausschluss setzt die Hülle mit `DeviceIdentity::path()` (über `Annotator::device_file`): auf Mac und iPad `isExcludedFromBackup` beim Start und nach jedem Aufruf, nach dem `Annotator::device` eine andere Kennung nennt, weil die neue Kennung die Datei ersetzt und der Ausschluss mit der alten Datei geht. Gewechselt wird sie beim Schreiben (`Written::device_changed`), aber auch schon beim Öffnen eines Stores (`LogStore::open`), beim Einlesen, wenn das eigene Log hinter dem lokalen Stand liegt (unten), und beim endgültigen Löschen im Einlesen. Die Logs im Bibliotheksordner bleiben in den Sicherungen: Nach dem Wiederherstellen sind sie für das Gerät fremde Logs, in die es nie schreibt.

`renew(alte)` schreibt eine neue Kennung, wenn die aktuelle noch `alte` ist; sonst gibt es die aktuelle zurück, weil ein anderer Store sie schon erneuert hat. Scheitert das Schreiben, bleibt die alte. Eine Kennung gilt für alle Bibliotheken der App; die Stores aller Bibliotheken teilen sich eine `DeviceIdentity` (als `Arc`).

Kommt ein Gerät samt `device.json` zurück (unter Windows und Linux möglich, wenn eine Sicherung den Datenordner enthält), fällt das erst auf, wenn das alte Gerät weiterschreibt: Dann findet einer der beiden fremde Zeilen in seinem Log und wechselt sofort die Kennung.

Bringt ein Sync-Dienst das eigene Log auf eine ältere Fassung zurück, liegt es hinter dem, was das Gerät schon geschrieben hat (#188). Die neueren Zeilen stehen dann nur noch in einer Konfliktkopie oder nirgends, und ein Weiterzählen unter derselben Kennung vergäbe Nummern und oft auch Zeiten ein zweites Mal; bei gleicher Zeit entschiede die Zusammenführung nach Text, ein Notiztext könnte ganz verschwinden. Deshalb vergleicht `LogStore::verify` bei jedem Einlesen, vor und nach dem Lesen, die höchste Nummer, die der lokale Stand in den Logs der eigenen Kennung kennt (Monatsdateien und Konfliktkopien, `LocalState::own_seq`), mit der letzten eigenen Zeile. Liegt sie höher, oder endet die eigene Datei nicht mehr dort, wo der Store sie verlassen hat (Schritt 5 unter „Anhängen“), nimmt das Gerät sofort eine neue Kennung wie nach einer wiederhergestellten Sicherung, ohne erst auf das nächste Schreiben zu warten: Ein Neustart zwischen Einlesen und Schreiben ließe den lokalen Stand die höhere Nummer sonst vergessen. Ein gescheitertes Anhängen klärt der Store dabei zuerst wie vor dem nächsten Anhängen („Nach einem gescheiterten Anhängen“), sonst vergäße ein Neustart den Versuch und mit ihm eine gekürzte Datei dahinter; seine Zeile zählt als geschrieben, wenn sie in der Datei steht, sonst wechselte das Gerät ohne Grund. Ist die Datei dabei ausgelagert oder nicht lesbar, bleibt der Versuch gemerkt, und die Prüfung der Datei wartet. Keine Zeile geht verloren: Das zurückgebrachte Log und die Kopie bleiben stehen und werden als Logs der alten Kennung weiter gelesen; die Uhr läuft nach der Prüfung hinter dem Lesen auch über deren Zeiten weiter.

## Kennung der Bibliothek

`read_library_id(files)` liest die Kennung aus der ersten Zeile von `library.json`: `None`, wenn die Datei fehlt oder die erste Zeile keine Kennung als Text trägt (halb, kaputt, leer), Fehler `NotDownloaded`, wenn sie ausgelagert ist. Weitere Zeilen zählen nicht.

`create_library_files(files)` legt im Ordner `Amiscara Annotate/` zwei Dateien an, solange dort keine `library.json` liegt (Datenkonzept, Abschnitte 3 und 16), und meldet, ob dieser Aufruf `library.json` angelegt hat:

```json
{"v":1,"id":"01937b00-0000-7000-8000-00000000000a"}
```

`library.json` ist eine Zeile mit Zeilenende: `v` ist die Formatversion der Bibliothek, `id` ihre Kennung (UUIDv7 ohne `urn:uuid:`). `LIESMICH.txt` erklärt in ein paar Sätzen, was der Ordner ist und dass er nicht gelöscht werden sollte.

| Fall | Verhalten |
|---|---|
| `library.json` fehlt | zuerst `LIESMICH.txt`, wenn sie fehlt, dann `library.json` mit neuer Kennung, beide mit `LibraryFiles::create_new`; Rückgabe `true` |
| `library.json` entsteht zwischen Prüfen und Anlegen (zweiter Anleger auf dem Gerät, Datei eines anderen Geräts kommt an) | `create_new` schreibt nichts, die vorhandene Kennung gilt; Rückgabe `false` |
| `library.json` liegt da, auch ausgelagert, kaputt oder aus einer neueren Version | nichts, auch keine `LIESMICH.txt`; Rückgabe `false` |
| `library.json` lässt sich nicht lesen (anderer Fehler als „fehlt“ oder „nicht geladen“) | Fehler, nichts geschrieben |

Die Formatversion wertet dieser Schritt nicht aus: Dass eine ältere App eine Bibliothek mit neuerer Hauptversion nur zum Lesen öffnet (Datenkonzept, Abschnitt 16), prüft der Store noch nicht.

`LIESMICH.txt` kommt zuerst, damit `library.json` nur eine vollständig angelegte Bibliothek kennzeichnet: Bricht das Anlegen dazwischen ab, ergänzt das nächste Öffnen nur `library.json`. Das gilt für einen Anleger; legen zwei zugleich an, kann der, der `LIESMICH.txt` verliert, `library.json` schon anlegen, während der andere `LIESMICH.txt` noch schreibt (unten, „Grenzen“). Danach schreibt der Store beide Dateien nie mehr. `LogStore::open` ruft die Funktion auf; die Bibliothek entsteht damit, sobald das erste Gerät in ihr schreibt, nicht schon beim Hinzufügen des Ordners in der App.

Beide Dateien entstehen exklusiv (#157): `create_new` legt eine Datei nur an, wenn unter dem Pfad nichts liegt, auch kein Platzhalter einer ausgelagerten Datei, und von zwei gleichzeitigen Aufrufen auf einem Gerät bekommt genau einer `true`. So hat `library.json` auf einem Gerät nie eine zweite Zeile und die Bibliothek nie eine zweite Kennung; der Anleger, der verliert, übernimmt die vorhandene. Eine `LIESMICH.txt`, die ein anderer Anleger schon geschrieben hat, ist kein Fehler. `LogStore::created_library` (und `LibraryStore::created_library`) sagt, ob das Öffnen `library.json` angelegt hat; nur dann schreiben die Markierungen die Standardfarben. Über Geräte hinweg kann kein Sync-Dienst exklusiv anlegen, dafür gilt die Regel unter „Grenzen“.

## Geräteeintrag

`LogStore::open` legt `devices/<geraet>.json` in der Bibliothek an, wenn die Datei fehlt:

```json
{"v":1,"platform":"macos","format":1,"active":"2026-11-23"}
```

`platform` ist das Betriebssystem (`macos`, `ios`, `windows`, `linux`, `android`), `format` die Formatversion der Logzeilen, `active` der Tag in UTC. Liegt die Datei da (auch ausgelagert), schreibt der Store nichts. Das Trait kann nur anhängen; „Zuletzt aktiv“ täglich neu zu schreiben folgt mit der Sync-Prüfung (#36).

## Öffnen

`LogStore::open(files, identity, clock)`, ein Store je Bibliothek und Prozess:

1. Kennung und Erklärdatei der Bibliothek exklusiv anlegen, wenn `library.json` fehlt („Kennung der Bibliothek“), und den Geräteeintrag, wenn er fehlt.
2. Einmal auflisten. Eigene Logdateien sind `log/<geraet>/<jjjj-mm>.jsonl` genau in der Schreibweise, die der Store selbst schreibt (Jahr mindestens vierstellig ohne weitere führende Null, Monat 01 bis 12); andere Namen (auch Konfliktkopien) übergeht der Schreiber, sie liest nur der lokale Stand („Einlesen“).
3. Die neueste Datei ist nicht geladen: Laden anstoßen, Fehler `NotDownloaded(pfad)`. Die Hülle öffnet erneut, sobald die Datei da ist. Auf dem iPad kann iCloud auch die eigenen Logs auslagern.
4. Die neueste Datei ganz lesen. Endet sie nicht auf einem Zeilenende (ein Schreiben brach ab), hängt der Store `\n` an, sobald feststeht, dass die Logs dem Gerät gehören (Schritt 5); in ein fremdes Log schreibt er nicht. Die halbe Zeile bleibt als ungültige Zeile stehen.
5. Gültig sind Zeilen, die `LogLine::decode` annimmt; ungültige übergeht der Store. Die gültigen müssen mit `seq` lückenlos um 1 steigen und die Kennung dieses Geräts in `hlc` tragen. Sonst schreibt ein anderes Gerät unter dieser Kennung: Der Store erneuert die Kennung, legt deren Geräteeintrag an und beginnt bei `seq` 1 mit einer Uhr nach der spätesten Zeit der Datei; Zeiten mehr als 24 Stunden nach der Wanduhr übernimmt sie nicht (Datenkonzept 6.2), sonst trüge eine vorgestellte Uhr des anderen Geräts alle weiteren Zeilen in die Zukunft.
6. Hat die neueste Datei keine gültige Zeile, gilt die Datei davor für `seq` und Uhr, und so weiter. Ohne gültige Zeile beginnt `seq` bei 1.
7. Die Uhr läuft mit `HlcClock::resume` ab der spätesten eigenen Zeit weiter, auch wenn die Wanduhr zurückgestellt wurde. Liegt diese Zeit mehr als 24 Stunden nach der Wanduhr (die Uhr ging beim Schreiben vor), erneuert der Store stattdessen die Kennung und beginnt bei `seq` 1 mit der Wanduhr: Sonst trügen alle weiteren Zeilen die vorgestellte Zeit, und die anderen Geräte stellten sie zurück (Datenkonzept 6.2).

## Anhängen

`LogStore::append(Change { op, t, id, doc, base, data })` gibt `Appended { line, path, end }` zurück, sobald die Zeile auf der Platte steht. Der Store hält dabei seine Sperre.

1. Hat die gemeinsame `DeviceIdentity` inzwischen eine andere Kennung (ein Store einer anderen Bibliothek hat sie erneuert), schreibt der Store ab jetzt unter ihr: Geräteeintrag, `seq` ab 1, Uhr nach der bisherigen.
2. Ist ein früheres Anhängen gescheitert, klärt der Store zuerst, was davon in der Datei steht (unten).
3. `hlc = tick(jetzt)`, `seq` = letzte + 1. Die Zeile muss `LogLine::validate` bestehen und höchstens `MAX_LINE_BYTES` lang sein, sonst Fehler, ohne zu schreiben.
4. Die Datei ist der Monat von `hlc.millis`, nie ein älterer Monat als die neueste eigene Datei.
5. Vor dem Schreiben prüft der Store, dass die Datei so endet, wie er sie verlassen hat: Er liest ab dem Byte vor der gemerkten Länge und erwartet genau das eigene letzte Zeilenende (bei Länge 0: keine Datei oder eine leere). Mehr Bytes heißen, dass ein anderer schreibt; weniger, dass ein Sync-Dienst eine ältere Fassung zurückgebracht hat. Beginnt ein neuer Monat, prüft der Store das zusätzlich für die bisherige Datei, sonst bliebe eine Kopie des Geräts unbemerkt, die dort mit denselben Nummern weiterschreibt; ist die bisherige Datei ausgelagert, entfällt diese Prüfung, statt das Schreiben aufzuhalten. In beiden Fällen erneuert der Store die Kennung, legt den Geräteeintrag an und schreibt die Zeile unter der neuen Kennung mit `seq` 1 und einer Zeit nach der letzten eigenen. Eine ausgelagerte Datei ergibt `NotDownloaded`.
6. Anhängen mit Zeilenende über `LibraryFiles::append`. Erst danach steigen `seq` und die gemerkte Länge.

### Nach einem gescheiterten Anhängen

Der Store merkt sich die versuchten Bytes und liest vor dem nächsten Anhängen ab der alten Länge, ebenso bei jedem Einlesen vor der Prüfung des eigenen Logs („Gerätekennung“):

| In der Datei | Folge |
|---|---|
| nichts | vergessen, `seq` bleibt |
| genau die Zeile | gilt als geschrieben, `seq` steigt |
| ein Anfang der Zeile | `\n` anhängen; `seq` steigt nur, wenn das Stück die ganze Zeile ohne Zeilenende ist |
| ein Anfang der Zeile mit Zeilenende (ein früherer Versuch hat ihn schon abgeschlossen) | übernehmen, `seq` bleibt |
| anderes, oder die Datei ist kürzer | fremd: neue Kennung wie oben |

Scheitert das Lesen oder das Zeilenende, bleibt der Versuch gemerkt, und das nächste Anhängen oder Einlesen klärt erneut. Solange die Datei dabei ausgelagert ist, fordert jedes davon sie erneut an.

## Lokaler Stand

`LocalState::open(ordner, bibliothek)` öffnet `state.sqlite` im Cache-Ordner dieser Bibliothek (die Hülle gibt je Bibliothek einen eigenen Ordner) im WAL-Modus mit `synchronous=NORMAL`: Ein Absturz kann die letzten Einträge des Caches kosten, nie eine Zeile im Log.

| Tabelle | Inhalt |
|---|---|
| `meta` | `library`: Kennung der Bibliothek aus `library.json`, leer, wenn sie fehlt |
| `logs` | `path`, `offset`: gelesene Position je Logdatei, immer direkt hinter einem Zeilenende; `seq`: Nummer der letzten gültigen Zeile davor (leer, wenn unbekannt), `seq_end`: wo diese Zeile endet; `waiting_since`: seit wann das Lesen an `offset` auf eine Zeile in Übertragung wartet (ms) |
| `quarantine` | je Zeile in Quarantäne (`key`: SHA-256 ihrer Bytes ohne Zeilenende): `path`, `offset` (Beginn der Zeile), `reason` (`rest`, `damaged`, `format`, `newer`, `future`), `since` (ms) und bei `newer` und `future` der Text `line` zum erneuten Prüfen |
| `objects` | je Objekt (`t`, `id`): `doc`, `status` (`live`, `incomplete`, `deleted`, `purged`), `deleted_ms` (Zeit des maßgeblichen `del`), `parent` (Annotation eines Ankers aus `data.annotation` seines `put`), `pdf_nm` (`aa:pdf.nm` einer Annotation) und `state`, das JSON von `ObjectState` |
| `documents` | je lebendem Dokument (`id`): `path` wie geschrieben, `path_nfc` in Unicode-Normalform C, `sha256`, `size`, `pdfid`, `fingerprint` und `alias` (Abschnitt „Dokumente“) |
| `doc_versions` | bekannte Fassungen je Dokument (`doc`, `sha256`) |

`documents` und `doc_versions` pflegt der Store mit jeder angewendeten Zeile vom Typ `document`: Ein lebendes Dokument steht darin, eines im Papierkorb, ein unvollständiges und ein endgültig gelöschtes nicht.

`PRAGMA user_version` trägt `STATE_SCHEMA` (3, seit #33). Das JSON von `ObjectState` ist ein Format des Caches: Jede Änderung daran und jede neue Spalte erhöht `STATE_SCHEMA`, und jedes Gerät baut den Cache beim nächsten Start neu.

### Öffnen und Neuaufbau

Der Store baut den Cache neu auf (Datei samt `-wal` und `-shm` löschen, leer anlegen, beim nächsten Einlesen aus den Logs füllen), wenn

- die Datei fehlt,
- `user_version` nicht `STATE_SCHEMA` ist oder eine Tabelle oder Spalte fehlt,
- die gemerkte Bibliothek nicht passt, auch fehlende gegen vorhandene Kennung,
- SQLite meldet, dass die Datei keine Datenbank oder kaputt ist.

Das geschieht einmal je Aufruf. Passt auch der neue Cache nicht oder lässt sich der Ordner nicht schreiben, kommt der Fehler `StoreError::Cache`.

### Einlesen

`LocalState::refresh(files, eigenes_geraet, jetzt)` liest die Logs aller Geräte (Datenkonzept 6.5); `jetzt` ist die Wanduhr, der Horizont liegt 24 Stunden danach:

1. Auflisten. Logdateien sind die Monatsdateien `log/<geraet>/<jjjj-mm>.jsonl` in genau der Schreibweise des Stores und als Konfliktkopien jede andere Datei auf `.jsonl` direkt in einem Geräteordner, deren Name nicht mit `.` beginnt (`2026-11 (Konflikt).jsonl`, `2026-11.sync-conflict-….jsonl`). Eigen ist nur eine Monatsdatei dieses Geräts; eine Kopie des eigenen Logs liest der Store wie ein fremdes Log und schreibt oder löscht sie nicht.
2. Eine ausgelagerte Datei wird einmal angefordert (auch über ein erneutes Öffnen des Stores hinweg) und übersprungen; beim nächsten Einlesen, wenn sie da ist, liest der Store sie. Ist sie einmal da gewesen und wieder ausgelagert, fordert der Store sie erneut an. Scheitert die Anforderung, versucht der nächste Durchlauf es erneut; das Lesen der anderen Dateien läuft weiter.
3. Zuerst prüft der Store die zurückgestellten Zeilen (`newer`, `future`) in der Quarantäne: Liest `LogLine::decode` sie jetzt und liegt ihre Zeit höchstens am Horizont, wendet er sie an und nimmt sie aus der Quarantäne; sie zählen wie gelesene Zeilen.
4. Lesen ab der gemerkten Position. Steht direkt vor ihr kein Zeilenende mehr (die Datei ist kürzer geworden oder wurde ersetzt), liest der Store die Datei ab dem Anfang und vergisst die gemerkte Nummer und das Warten; schon angewendete Zeilen ändern nichts, weil das Zusammenführen idempotent ist.
5. Je Zeile mit Zeilenende gilt die erste passende Regel:
   1. gültig und höchstens am Horizont: anwenden, ihre Nummer merken;
   2. gültig, aber später als der Horizont: in Quarantäne (`future`, mit Text), übergehen, nicht für die Uhr (auch in den eigenen Logs);
   3. ungültig und schon in Quarantäne (gleicher Schlüssel): übergehen, so wartet eine kürzer gewordene Datei nicht erneut. Ausgenommen ist die Zeile, auf die das Lesen an dieser Stelle gewartet hat: Sie wird nach den folgenden Regeln neu beurteilt, damit ein nach 24 Stunden in Quarantäne genommenes Stück, das sein Gerät später abschließt und hinter dem es weiterschreibt, als `rest` dasteht;
   4. ungültig in einem eigenen Log: übergehen ohne Eintrag. Dort ist eine ungültige Zeile immer der Rest einer abgebrochenen Zeile, den der Store abgeschlossen hat (oben, „Nach einem gescheiterten Anhängen“), nie eine Zeile in Übertragung. Sonst fehlten nach einem Neuaufbau alle eigenen Änderungen hinter dem Abbruch, die `record` schon angewendet hat;
   5. neuere Formatversion: in Quarantäne (`newer`, mit Text), übergehen;
   6. richtige Prüfsumme, aber kein JSON-Objekt, gegen die Regeln von `decode` oder zu lang: in Quarantäne (`format`), übergehen; die gemerkte Nummer ist danach unbekannt;
   7. kein UTF-8, keine oder falsche Prüfsumme: Steht dahinter noch eine Zeile mit Zeilenende, kommt die Zeile sofort in Quarantäne, als `rest`, wenn die nächste Zeile mit richtiger Prüfsumme gültig ist und ihre Nummer genau eins über der gemerkten liegt, sonst als `damaged`, und wird übergangen. Ist sie die letzte Zeile mit Zeilenende, wartet das Lesen der Datei hier: Beim ersten Mal merkt der Store `waiting_since`, die Datei steht in `Refreshed::waiting`, die Position bleibt davor. 24 Stunden nach dem ersten Warten kommt die Zeile als `damaged` in Quarantäne und wird übergangen. Ein Stück ohne Zeilenende dahinter kann eine gesunde Zeile in Übertragung sein und wartet danach seinen eigenen Tag; ein Log wartet so höchstens zwei Tage am Stück.
6. Eine Zeile ohne Zeilenende am Ende eines fremden Logs wartet ebenso, mit der Position davor. Nach 24 Stunden kommt sie als `damaged` in Quarantäne, die Datei steht nicht mehr in `waiting`, die Position bleibt. Wächst sie weiter, bleibt nur der Eintrag des neuesten Stands; wird sie vollständig und angewendet, verschwindet der Eintrag; kommt sie erneut in Quarantäne, behält sie ihn mit dem neuen Grund (`rest`, Regel 5.3, oder `future` für eine ganze Zeile weit in der Zukunft, die damit zu ihrer Zeit angewendet wird). In den eigenen Logs endet das Lesen dort ohne Warten.
7. Wird an einer Position mit `waiting_since` eine Zeile angewendet oder übergangen, ist das Warten vorbei: `waiting_since` wird leer, und `damaged`-Einträge an dieser Stelle verschwinden (vor einem neuen Eintrag; der Eintrag derselben Zeile bleibt mit seinem Zeitpunkt und zählt nicht als neu). Folgt auf übergangene ungültige Zeilen eine gültige, deren Nummer genau eins über `seq` liegt, werden die `damaged`-Einträge zwischen `seq_end` und ihr zu `rest`: So steht ein Absturzrest, der als letzte Zeile 24 Stunden gewartet hat, als Rest da, sobald sein Gerät weiterschreibt, auch in einem späteren Durchlauf. Endet die Datei genau an der wartenden Position (der Sync-Dienst hat eine ältere Fassung gebracht), ist das Warten ebenso vorbei; eine später dort ankommende Zeile wartet ihren eigenen Tag.
8. Jede angewendete Zeile: Zustand laden oder neu anlegen, `ObjectState::apply`. Verstößt sie gegen `LogLine::validate`, ändert sie nichts und kommt in einem fremden Log als `format` in Quarantäne (eine zurückgestellte Zeile ebenso, sobald sie fällig ist); lehnt das Zusammenführen sie ab, ändert sie nichts. Die Position rückt in beiden Fällen vor.
9. Höchstens 500 Zeilen je Transaktion, die Positionen samt Nummer und Warten in derselben Transaktion. Bricht das Einlesen ab, bleibt alles Angewendete samt Position.
10. Eine verschwundene Datei verliert ihre Position, ihre Objekte und ihre Einträge in der Quarantäne bleiben.
11. Lässt sich eine Datei nicht lesen (anderer Fehler als „fehlt“ oder „nicht geladen“), übergeht der Store sie in diesem Durchlauf, liest die übrigen und nennt sie in `Refreshed::unreadable`.

Das Ergebnis `Refreshed` nennt die gelesenen und die ändernden Zeilen, die ausgelagerten, die nicht lesbaren und die wartenden Dateien, die Zahl der neuen Einträge in der Quarantäne und die späteste Zeit je Gerät, nur aus Zeilen, die dem Format folgen, die das Zusammenführen annimmt und die höchstens am Horizont liegen, damit eine einzelne Zeile weit in der Zukunft die übrigen Zeiten ihres Geräts nicht verdeckt.

`quarantine()` gibt die Zeilen in Quarantäne als `QuarantineEntry` (Pfad, Position, Grund `QuarantineReason`, seit wann), die zuletzt dazugekommenen zuerst. Die Anzeige in den Einstellungen unter „Sync“ und der Eintrag im Fehlerprotokoll folgen mit #36.

### Anker endgültig gelöschter Annotationen

Eine endgültig gelöschte Annotation nimmt ihre Anker per fester Regel mit, ohne eigene Löschzeile je Anker (Datenkonzept 6.3): Wird eine Annotation `purged`, setzt der Store alle Anker mit ihr als `parent` auf `purged` und leert ihren Stand. Trifft ein Anker ein, dessen Annotation schon `purged` ist, auch einer, den ein anderes Gerät erst danach berechnet hat, steht er sofort als `purged` da; alle weiteren Zeilen des Ankers werden ignoriert. Die Annotation eines Ankers merkt sich der Store aus jedem `put`, auch wenn der Anker durch ein eigenes `purge` schon ein Grabstein ist; so trifft die Regel auch ihn. Das ergibt in jeder Reihenfolge der Zeilen denselben Stand.

### Eigene Änderungen

`LocalState::record(appended)` wendet eine gerade geschriebene eigene Zeile an. Die Position des eigenen Logs rückt nur dann auf das Ende der Zeile (samt ihrer Nummer), wenn sie genau vor ihr stand; sonst liest das nächste Einlesen die Zeilen dazwischen (und die Zeile selbst noch einmal, ohne Wirkung).

### Abfragen

| Abfrage | Ergebnis |
|---|---|
| `object(t, id)` | Stand eines Objekts, auch im Papierkorb und als Grabstein; `None` für einen Anker, der mit seiner Annotation endgültig gelöscht ist |
| `annotations(doc)` | Annotationen des Dokuments, die nicht im Papierkorb liegen, nach Kennung |
| `anchors(doc)` | Anker des Dokuments, deren Annotation nicht im Papierkorb liegt |
| `trash(doc)` | Annotationen, Auszüge und Karteikarten im Papierkorb, eines Dokuments oder aller, zuletzt gelöschte zuerst (`TrashEntry` mit Typ, Kennung, Dokument und Zeit des `del`) |
| `find_by_pdf_nm(doc, nm)` | Annotationen des Dokuments mit diesem `aa:pdf.nm`, auch im Papierkorb, für das Einlesen von PDF-Annotationen (#32) |
| `root(doc)` | die Wurzel der Gruppe: `alias` folgen, solange `documents` eine nennt, auch zu einem Dokument, das nicht mehr lebt |
| `canonical(doc)` | die Kennung, die zählt: die Wurzel, wenn sie lebt, sonst das kleinste lebende Dokument der Gruppe |
| `group(root)` | die Kennungen der Gruppe: `root` und jedes lebende Dokument, das (auch über andere) auf sie verweist |
| `document(doc)`, `documents()` | lebende Dokumente als `DocumentRow` samt bekannten Fassungen |

`annotations`, `anchors`, `trash(Some(doc))` und `find_by_pdf_nm` fragen die ganze Gruppe des Dokuments ab (`root`, dann `group`): Nach dem Zusammenlegen zweier Kennungen sieht jede alle Annotationen.

## Bibliothek öffnen und schreiben

`LibraryStore::open(files, identity, clock, cache_ordner)`, ein Store je Bibliothek und Prozess:

1. `LogStore::open` (oben).
2. `read_library_id`; ist `library.json` ausgelagert, fordert der Store sie an und meldet `NotDownloaded` wie bei einer ausgelagerten eigenen Logdatei.
3. `LocalState::open` mit dieser Kennung, dann `refresh` (unten).

`write(change)` schreibt unter der Sperre des lokalen Stands:

1. Notiztext (unten).
2. `LogStore::append`. Scheitert das, kommt der Fehler, und nichts ist geschrieben.
3. `LocalState::record`. Scheitert das, ist die Änderung trotzdem gemacht: `Written` trägt den Fehler in `cache_error` und den Stand, den der Store aus dem vor dem Schreiben gelesenen Stand und der Zeile im Speicher berechnet (ohne die Regel für Anker; `None`, wenn schon das Lesen scheiterte), und das nächste Einlesen holt die Zeile aus dem Log.

`delete`, `restore` und `purge` sind Kurzformen ohne Inhalt.

`refresh()` prüft zuerst das eigene Log gegen den lokalen Stand („Gerätekennung“, `LogStore::verify`), liest dann blockweise mit diesem Gerät als eigenem und der Wanduhr des Stores (die Sperre ist zwischen zwei Blöcken frei, damit Änderungen dazwischen geschrieben werden können), prüft das eigene Log noch einmal (eine Konfliktkopie kann neuere eigene Zeilen gezeigt haben), übergibt dann die späteste Zeit jedes anderen Geräts an die Uhr (`LogStore::observe`, nur Zeiten bis 24 Stunden nach der Wanduhr), legt doppelte Kennungen zusammen (Abschnitt „Dokumente“) und leert zuletzt den Papierkorb; beides nur, wenn kein Log ausgelagert, unlesbar oder wartend war. `quarantine()` reicht die Liste des lokalen Stands weiter.

### Notizfassungen

Ein `patch` einer Annotation, der `body` setzt, nennt in `base` die Fassungen, die der Aufrufer übergibt, und die aus `ObjectState::base` im lokalen Stand, absteigend nach Zeit, jede einmal. `base` ist dann immer gesetzt, bei einer unbekannten Annotation als leere Liste. So bringt eine Änderung nie eine Fassung mit gleichem Text als „Andere Fassung“ zurück (Datenkonzept 6.3). Um eine andere Fassung zu verwerfen, nennt der Aufrufer sie zusätzlich. `base` an einer anderen Zeile, auch an einem `patch` ohne `body`, lehnt der Store mit `StoreError::Line` ab, ohne zu schreiben. Lässt sich der Stand für `base` nicht lesen, schreibt der Store nichts, statt eine unvollständige `base` zu schreiben.

## Dokumente

Begleitdaten hängen an der Dokument-Kennung (Datenkonzept, Abschnitt 4). Ein Dokument steht als `put` vom Typ `document` im Log: `path`, `sha256`, `size`, `pages`, optional `pdfid` (erster Teil von `/ID` als Hex-Ziffern klein) und `fingerprint`, `versions` (bekannte Fassungen, eine Menge wie die Tags einer Annotation, mit `add` und `remove` geändert) und optional `alias`. `annotate_model::Document` liest und prüft den Inhalt, das Schema steht in `schema/v1/document.schema.json`.

Was eine Datei über sich sagt, liest der Kern (`annotate_core::document_facts`, über den Render-Worker des Index mit niedrigstem Vorrang) als `DocumentFacts`: Pfad, SHA-256 (`sha256_hex`), Größe, Seitenzahl, `/ID`, Text-Fingerabdruck (`text_fingerprint`: je Seite der ersten drei in Unicode-Normalform C die ersten 2000 Zeichen ohne Leerraum, Steuerzeichen und U+FFFD, mit U+001E getrennt, SHA-256; unter 500 Zeichen keiner) und die eingebettete Kennung aus `/AmiscaraDocID` (nur als `urn:uuid:`). Pfade vergleicht der Store immer in Normalform C (`normalize_path`), damit kein Gerät einen Pfad nur wegen anderer Umlaut-Schreibweise neu schreibt.

`recognize(facts, listing)` sucht in der Reihenfolge des Datenkonzepts; `listing` ist die aktuelle Auflistung der Bibliothek und sagt, ob ein Dokument noch an seinem Pfad liegt. Jeder Treffer nennt die Kennung, die zählt (`canonical`).

| Suche | Ergebnis |
|---|---|
| eingebettete Kennung oder Hash (auch eine bekannte Fassung) mit einem Dokument an diesem Pfad | `Known` (über die eingebettete Kennung mit unbekanntem Hash `NewVersion`) |
| derselbe Treffer, das Dokument liegt an keinem seiner Pfade mehr | `Moved { doc, from, new_version }`: der Store schreibt `patch` mit `path` (bei einer bekannten Fassung, die nicht die aktuelle ist, auch `sha256` und `size`) an jedes lebende Dokument der Gruppe, damit kein alter Pfad der Gruppe stehen bleibt |
| derselbe Treffer, das Dokument liegt noch an einem anderen Pfad | `Copy { original }`, nichts wird geschrieben |
| PDF-Dokument-ID mit genau einem Dokument, sonst der Fingerabdruck unter diesen | `NewVersion { doc }` am Pfad des Dokuments oder ohne das Dokument an seinem Pfad, sonst `Copy`; nichts wird geschrieben, das Neu-Verankern folgt mit #37 |
| PDF-Dokument-ID oder Fingerabdruck bei mehreren Dokumenten, ohne dass der Fingerabdruck entscheidet | `Ambiguous { candidates }`, die App fragt |
| nur der Pfad eines Dokuments (ein anderes Programm hat die Datei ohne Text und mit neuer `/ID` neu geschrieben) | `NewVersion { doc }`, nichts wird geschrieben; so bekommt die Datei keine zweite Kennung am selben Pfad |
| nichts | `Unknown` |

Liegen mehrere Treffer über Hash vor (etwa ein Original und eine übernommene Kopie), gilt der als verschoben, dessen Pfade alle fehlen; sonst ist die Datei eine Kopie. Trägt eine Datei die eingebettete Kennung eines anderen Dokuments, entscheidet zuerst ein Dokument eigener Kennung an diesem Pfad (eine übernommene Kopie, eine zweite Erfassung): Die Datei ist dieses, auch geändert (`Known` oder `NewVersion`), auch wenn das eingebettete Dokument nicht mehr da ist, außer nur das eingebettete Dokument kennt den Hash (dann hat seine Datei die andere ersetzt); sonst nähme die Kopie dessen Pfad an und verschmölze beim nächsten Einlesen mit ihm. Fehlt das eingebettete Dokument an all seinen Pfaden, ist es hierher verschoben. Liegt es noch woanders und fehlt ein Dokument eigener Kennung mit diesem Hash an all seinen Pfaden, ist dieses hierher verschoben (`Moved`); sonst ist die Datei eine Kopie des eingebetteten Dokuments.

`register(facts)` legt eine Datei als Dokument an, sobald sie die ersten Begleitdaten bekommt: Kennung ist die eingebettete, wenn kein Objekt der Bibliothek sie hat, sonst eine neue UUIDv7; `versions` beginnt mit dem Hash. `adopt_copy(original, facts)` übernimmt eine Kopie als eigenes Dokument: neue Kennung, jede Annotation der Gruppe des Originals außerhalb des Papierkorbs mit neuer Kennung und `target.source` auf die Kopie, ihre Anker nur in derselben Fassung (`Anchor::id_for` mit der neuen Annotation). „Als Kopie ignorieren“ speichert nichts.

`missing(listing)` nennt je Gruppe, deren Pfade alle in der Auflistung fehlen, die Kennung, den letzten Pfad und die Kandidaten: PDFs außerhalb des Begleitordners, die auf dem Gerät liegen, dieselbe Größe haben und noch keinem Dokument gehören. Eine ausgelagerte Datei an ihrem Pfad gilt als vorhanden. `annotate_core::reconcile(store, session, files)` liest die Fakten der Kandidaten, lässt `recognize` den Umzug schreiben und meldet danach jedes Dokument als `Present` oder `Missing`; die Begleitdaten eines fehlenden bleiben.

**Doppelte Kennungen:** Nach dem Einlesen sucht `refresh()` lebende Dokumente mit gleichem `sha256` und gleichem `path_nfc` in verschiedenen Gruppen und schreibt an die größere Wurzel (lebt sie nicht, an ihr Mitglied mit diesem Pfad) `patch` mit `alias` auf die kleinste Wurzel, bis keine solchen Paare mehr bleiben. Im Zusammenführen gewinnt bei `alias` immer die kleinste je genannte Kennung, unabhängig von der Zeit (`ObjectState::alias`), deshalb kommen alle Geräte zum selben Ergebnis, auch wenn mehrere dieselbe Änderung schreiben. Nur gleicher Hash und gleicher Pfad legen zusammen, damit eine übernommene Kopie nicht mit dem Original verschmilzt. `Refreshed::joined` zählt die Änderungen, `Refreshed::join_error` trägt den Fehler, an dem das Zusammenlegen aufhörte; der Rest folgt beim nächsten Durchlauf. Wie das endgültige Löschen wartet es, solange in diesem Durchlauf ein Log ausgelagert oder nicht lesbar ist: Darin könnte ein neuer Pfad stehen, und ein `alias` lässt sich nicht zurücknehmen. Liegt die Wurzel einer Gruppe im Papierkorb, zählt ihr kleinstes lebendes Dokument (`canonical`).

## Papierkorb

`del` legt ein Objekt in den Papierkorb, `restore` holt es zurück (Datenkonzept 6.3). Bei jedem Öffnen und jedem `refresh()` löscht jedes Gerät endgültig (`purge`, in sein eigenes Log), was als Annotation, Auszug oder Karteikarte seit 30 Tagen (`TRASH_DAYS`) im Papierkorb liegt: Zeit des maßgeblichen `del` höchstens jetzt minus 30 Tage. Vor jedem `purge` prüft der Store unter der Sperre, ob das Objekt noch so im Papierkorb liegt. Jedes Gerät tut das, damit die Frist nicht an dem Gerät hängt, das gelöscht hat; schreiben zwei Geräte dasselbe `purge`, gilt das frühere. Beim ersten Fehler hört der Store auf und meldet ihn in `Refreshed::purge_error`; der Rest folgt beim nächsten Durchlauf. War in diesem Durchlauf ein Log ausgelagert oder nicht lesbar, löscht der Store nichts endgültig: Darin könnte ein `restore` eines anderen Geräts stehen, und ein `purge` lässt sich nicht zurücknehmen.

## Markierungen

`annotate_core::markups` ist die Stelle, über die die App Markierungen an Text schreibt und liest (`docs/app.md`, Abschnitt „Markierungen“):

- `Annotator::open(datenordner)` hält die `DeviceIdentity` der App, eine für alle Bibliotheken, mit `device_file()` für den Ausschluss von Sicherungen.
- `open_library(files, cache_ordner, create, farben)` öffnet den `LibraryStore` einer Bibliothek. Fehlt `library.json` (`read_from` meldet `NotFound`), gibt es ohne `create` `None`, und nichts wird geschrieben; mit `create` legt der Store den Begleitordner an, und hat sein Öffnen `library.json` angelegt (`created_library`), schreibt dieses Gerät danach einmal `put` vom Typ `library` mit `farben` (Datenkonzept, Abschnitt 3). Ein Gerät, das `library.json` schon vorfindet oder beim Anlegen einem anderen Anleger unterliegt, schreibt keine Farben (#157).
- `LibraryMarkups::identify(sitzung, pfad)` liest die Fakten der Datei (`Session::document_facts`) und erkennt sie (`recognize`): ein Dokument (bekannt, verschoben, neue Fassung), unbekannt (es wird eins mit der ersten Markierung, `register`), eine Kopie oder mehrdeutig. Das Ergebnis ist ein `DocumentHandle` mit Fakten und Zustand.
- `markups(handle, dokument)` gibt die Markierungen auf Text zurück (Motivation `highlighting` mit Zitat): der Anker der lokalen Fassung, wo er das Zitat noch trifft, sonst das Zitat auf der Seite des Ankers oder der Annotation (`resolve`), die Vierecke in Punkten der angezeigten Seite. Was nicht mehr auf seiner Seite steht, fehlt. Es schreibt nie, auch bei einer neuen Fassung nicht (Neu-Verankern mit #37).
- `create(handle, dokument, auswahl, art, farbe)` berechnet Anker und Zitat (`mark`), meldet bei Bedarf das Dokument an und schreibt `put` der Annotation (Motivation `highlighting`, `aa:style` mit Deckkraft 0,4 beim Hervorheben sonst 1, `aa:pdf.nm` `aa-<12 Hex>`, `creator` ohne Namen) und danach `put` des Ankers. Eine Kopie und eine mehrdeutige Datei lehnt es mit `NotMarkable` ab; eine Auswahl ohne gezeichnetes Zeichen mit `EmptySelection`, bevor etwas geschrieben ist.
- `set_style` schreibt `patch` mit `aa:style` als Ganzem (unbekannte Felder darin bleiben) und `modified`, `set_note` `patch` mit `body`: die Notiz ist der erste Body mit Text, nur sein `value` ändert sich (leer entfernt ihn, ohne Bodies bleibt `null`), andere Bodies bleiben; dazu die verworfenen Fassungen, zu denen der Store `ObjectState::base` ergänzt. `delete` schreibt `del` in den Papierkorb. `colors` liest `colors` der Vorgaben (ohne die übergebenen Farben), `set_colors` schreibt `patch` (ohne Objekt `put`); beide nehmen die Kennung, die gerade in `library.json` steht, und nur wenn sie sich nicht lesen lässt die vom Öffnen (#157); Felder einer neueren Version an einer Farbe bleiben an ihr, auch wenn der Aufrufer sie nicht kennt. `adopt_copy` übernimmt eine Kopie (`LibraryStore::adopt_copy`), danach ist der Handle das neue Dokument. `refresh` liest neue Zeilen aller Geräte.

## Notizen, Textfelder und Formen

Dieselben `LibraryMarkups` schreiben Pop-up-Notizen, Textfelder und Formen (`markups/shapes.rs`, `docs/app.md`, Abschnitt „Notizen, Textfelder und Formen“):

- `create_shape(handle, dokument, seite, art, geometrie, farbe, text, breite)` schreibt ein `put` ohne Anker: Motivation `commenting`, nur der Seiten-Selektor, `aa:style` mit Deckkraft 1, `width` bei Formen (die übergebene Breite über 0 und höchstens 1000, sonst `Invalid`; ohne 2; Notiz und Textfeld haben keine) und `fontSize` 12 beim Textfeld, `aa:geometry` in PDF-Punkten der ungedrehten Seite (auf die Seite geklemmt, auf 1/100 gerundet, ein Rechteck geordnet), `aa:pdf` wie bei `create`. Eine Notiz und ein Textfeld brauchen einen Text (sonst `Invalid`, bevor etwas geschrieben ist), die Notiz als `text/markdown`, das Textfeld als `text/plain`; eine Form kann eine Notiz tragen. Eine Lage, die nicht zur Art passt, und eine andere Art lehnt es mit `Invalid` ab.
- `set_geometry(id, dokument, geometrie)` schreibt `patch` nur mit `aa:geometry` (und `modified`), `set_text(id, dokument, text, geometrie)` beim Textfeld `patch` mit `body` und, wenn angegeben, `aa:geometry`; leerer Text ist `Invalid`, die Hülle löscht ein geleertes Textfeld. `set_style` wechselt die Art nur innerhalb ihrer Klasse (Markierungen an Text untereinander, Rechteck und Ellipse, Linie und Pfeil) und behält `width` und `fontSize`. `set_width(id, breite)` schreibt bei Rechteck, Ellipse, Linie und Pfeil `patch` mit `aa:style` als Ganzes und der neuen `width`; alles andere ist `Invalid`.
- `markups` gibt Notizen, Textfelder und Formen mit ihrer Lage in Punkten der angezeigten Seite zurück (`Markup::geometry`, `line_width`, `font_size`; `quads` leer, `chars` `[0, 0]`, `quote` leer), nach Seite und oberer Kante geordnet. Stempel und Arten einer neueren Version zeigt es noch nicht. Weil `aa:geometry` ein eigenes Feld ist, bleiben Verschieben auf einem Gerät und Umfärben auf einem anderen beide erhalten (Datenkonzept 6.3).
- `adopt_copy` kopiert `aa:geometry` mit; Index, Regal und Lesestelle berührt das nicht.

Jedes Schreiben meldet in `Written::device_changed`, ob die Gerätekennung dabei gewechselt hat. `annotate-ffi` reicht das als `AnnotateAnnotator`, `AnnotateLibraryMarkups` und `AnnotateDocumentHandle` durch; die Version einer anderen Fassung einer Notiz geht als Text `<millis>-<counter>-<gerät>` hin und zurück (`OtherNote::key`, `parse_version`).

## Freihand

Dieselben `LibraryMarkups` schreiben Striche der Freihand (`markups/ink.rs`, `docs/app.md`, Abschnitt „Freihand“):

- `create_ink(handle, dokument, seite, stiftart, farbe, striche)` schreibt ein `put` ohne Anker: Motivation `commenting`, nur der Seiten-Selektor, `aa:style` mit `kind` `ink`, `tool` (`pen`, `marker`, `fountain`) und Deckkraft 0,4 beim Marker, sonst 1, `aa:ink` mit den Strichen in 1/100 PDF-Punkt der ungedrehten Seite (auf die Seite geklemmt), `aa:pdf` wie bei `create`. Die App gibt je Punkt Lage, Druck (Anteil der Breite des Strichs, 0 bis 1), Zeit, Azimut und Höhe in Punkten der angezeigten Seite (`InkPoint`) und je Strich Breite und Höhe der Spitze (`InkStroke`); der Kern rechnet den Azimut mit dem linearen Teil der Abbildung der Seite in PDF-Richtung um und speichert die Neigung nur bei Marker und Füller (`stores_tilt`). Ohne Strich, mit mehr als 1000 Strichen, einem leeren Strich, einem mit mehr als 10.000 Punkten oder auf einer Seite, die die Datei nicht hat, ist es `Invalid`, bevor etwas geschrieben ist.
- `move_ink(id, dokument, dx, dy)` schreibt `patch` nur mit `aa:ink` (und `modified`): nur der erste Punkt jedes Strichs steht als Wert da, er wandert um den Weg in 1/100 PDF-Punkt, so gekürzt, dass alle Punkte auf der Seite bleiben; Druck, Zeit, Neigung und Felder einer neueren Version bleiben. `set_ink_tool(id, stiftart)` schreibt `patch` mit `aa:style` samt Deckkraft der Stiftart, `set_style` behält `tool` und die Deckkraft der Stiftart. `set_geometry` und `create_shape` lehnen Freihand ab, `move_ink` und `set_ink_tool` alles andere.
- `markups` gibt Freihand mit ihren Strichen in Punkten der angezeigten Seite zurück (`Markup::ink`, `tool`, ohne Stiftart im Format ein Stift; ohne gespeicherte Neigung Azimut 0 und Höhe π/2), geordnet nach dem obersten Punkt. Weil `aa:ink` ein eigenes Feld ist, bleiben Verschieben auf einem Gerät und Umfärben auf einem anderen beide erhalten.

## Annotationen aus dem PDF

`import_pdf(handle, dokument)` (`markups/import.rs`) übernimmt die Annotationen, die schon im PDF stehen, nach Datenkonzept 5.4: Es liest die Annotationen aller Seiten (`Document::pdf_annotations`, die Engine je Seite gesperrt), rechnet Schlüssel und Kennung (`ObjectId::of_pdf_annotation`, `fallback_key`), überspringt Bekanntes (`object` in jedem Zustand, `find_by_pdf_nm`, eigene mit `aa-` in einer Datei mit der eingebetteten Kennung der Gruppe) und schreibt jede neue als `put` mit `aa:pdf` `{nm: schlüssel, origin: pdf}`:

- Markierungen an Text bekommen die Zeichen, deren Box mit der Mitte in einem Viereck liegt (vom ersten bis zum letzten), und einen Anker wie bei `create`; ohne Zeichen keine Markierung.
- Notizen liegen in der Mitte von `/Rect`, Textfelder in `/Rect` (Schrift aus `/DA`, sonst 12 pt, Farbe die Textfarbe aus `/DA`, sonst `/C`), Rechtecke und Ellipsen um die halbe Linienbreite nach innen, damit die Linie in `/Rect` bleibt, Linien auf `/L`; Breite ohne Angabe 1 pt (`PDF_LINE_WIDTH`). Alles bleibt auf der Seite und ist auf 1/100 Punkt gerundet wie beim Anlegen.
- Freihand, Vielecke (geschlossen) und Linienzüge werden Striche eines Stifts mit Druck 1000 und Zeit 0.
- Deckkraft aus `/CA`, sonst wie beim Anlegen; Farbe aus der Engine, ohne Farbe so, wie PDFium sie zeichnet: Markierungen an Text und Notizen in der Standardfarbe, Linien, Formen, Freihand und Text eines Textfelds schwarz (`PDF_LINE_COLOR`).

Danach blendet es die Originale der neuen und bekannten in der offenen Datei aus (`Document::hide_annotations`). `PdfImport` zählt `added`, `known`, `skipped` und `hidden`. Eine Kopie und eine mehrdeutige Datei lesen nichts; eine unbekannte Datei wird erst angemeldet (`document_for_writing`), wenn etwas übernommen wird. Vor dem Anmelden sieht `document_for_writing` unter einer Sperre der Bibliothek nach, ob es schon ein Dokument mit diesem Pfad und dieser Fassung gibt: Hat ein anderer Handle derselben Datei (die zweite Hälfte eines Fensters) sie angemeldet, schreibt es unter diesem Dokument, statt ein zweites anzulegen; `adopt_copy` prüft dasselbe. Liest eine Datei mehr als 64 MiB an Annotationen, bleiben die Seiten danach Teil des PDFs. Eine Annotation, die gegen eine Regel des Formats verstößt (etwa eine Zeile über 1 MiB bei Freihand mit sehr vielen Punkten), bleibt Teil des PDFs und zählt als übersprungen; das Einlesen geht weiter. Scheitert das Schreiben sonst, bleibt das Geschriebene stehen und ausgeblendet, der Fehler geht an die App, und das nächste Öffnen holt den Rest nach. Die PDF-Datei wird nie geschrieben; die Tests prüfen das an der Prüfsumme.

## Tags und Lesezeichen

Tags und Lesezeichen schreiben dieselben `LibraryMarkups` (`markups/tags.rs`, `markups/bookmarks.rs`, `docs/app.md`, Abschnitt „Annotationsliste und Lesezeichen“):

- `add_tag(id, tag)` schreibt eine Zeile `add` mit `{"value": tag}` auf die Annotation, nie `aa:tags` als Ganzes, damit zwei Geräte, die gleichzeitig Tags setzen, keinen verlieren (Datenkonzept 6.3). Der Tag muss so geschrieben sein, wie `normalize_tag` ihn lässt (ohne Leerraum am Rand und führendes #), sonst `MarkupError::Invalid`. Hat die Annotation den Tag schon, schreibt es nichts. `modified` bleibt: Ein Tag ändert keinen Inhalt.
- `remove_tag(id, tag)` schreibt `remove` mit `adds`, den Zeiten aller lebenden Hinzufügungen des Tags, die dieses Gerät gesehen hat (`ObjectState::tag_adds`). Eine Hinzufügung eines anderen Geräts, die noch nicht eingelesen ist, bleibt; ohne Hinzufügung schreibt es nichts.
- `normalize_tag(eingabe, bekannte)`: Leerraum am Rand und führende # fallen weg, ein bekannter Tag, der nur in Groß- und Kleinschreibung abweicht, gibt seine Schreibung vor; leer ist kein Tag.
- `create_bookmark(handle, seite, name)` schreibt ein `put`: Motivation `bookmarking`, nur der Seiten-Selektor, `aa:style` nur mit `kind` `bookmark`, der Name als `TextualBody` in `text/plain` mit `purpose: describing` (Datenkonzept 5.3), `aa:pdf.nm`. Ein leerer Name und eine Seite, die die Datei nicht hat, gehen nicht; eine Datei, die noch kein Dokument ist, wird eins.
- `rename_bookmark(id, name)` schreibt `patch` von `body` (der Name ersetzt den ersten Text, andere Bodies bleiben), mit Rückgängig; der gleiche Name schreibt nichts. Löschen geht über `delete`.
- `bookmarks(handle)` liest die Lesezeichen der Datei nach Seite und Zeit des Anlegens, ohne die auf Seiten, die die Datei nicht hat. `markups` liefert Lesezeichen nicht: Sie haben auf der Seite nichts zu zeichnen. `Markup::tags` und `Bookmark::tags` tragen die Tags in der Reihenfolge, in der sie zuerst gesetzt wurden.
- `filter_list(einträge, filter, palette)` filtert die Liste ohne Store (Abschnitt „Annotationsliste und Lesezeichen“ in `docs/app.md`); in `annotate-ffi` als `filter_markup_list`.

## Rückgängig

Jede Änderung, die die App als eigenen Schritt zurücknimmt, gibt in `Written::undo` einen `UndoStep` zurück (`markups/undo.rs`, `docs/app.md`, Abschnitt „Werkzeugleiste, Palette und Rückgängig“). Den Verlauf führt die Hülle; der Kern rechnet nur Schritt und Gegenschritt. Ein Schritt ist eine Liste von Reverts je Annotation:

| Änderung | Revert | erwartet |
|---|---|---|
| `create`, `create_shape`, `create_ink` | `del` | lebt |
| `delete`, `delete_many` | `restore` | im Papierkorb, nicht endgültig gelöscht |
| `set_style`, `set_ink_tool`, `set_geometry`, `move_ink`, `set_width`, `rename_bookmark` | `patch` mit den Feldern von vorher (fehlende als `null`), ohne `modified` | lebt, jedes Feld des Schritts hat noch den Wert nach der Änderung |
| `create_bookmark` | `del` | lebt |
| `add_tag` | `remove` des Tags mit der Zeit der gerade geschriebenen `add`-Zeile in `adds`, dazu spätere eigene Hinzufügungen des Tags | lebt, und eine dieser Hinzufügungen ist noch nicht entfernt |
| `remove_tag` | `add` des Tags | lebt |

- Die Werte von vorher kommen aus derselben Lesung wie die Annotation (`ObjectState::fields`), die Werte danach aus dem Stand nach dem Schreiben. `set_note`, `set_text`, `set_colors` und `adopt_copy` geben keinen Schritt: Der Text einer Notiz oder eines Textfelds ist kein eigener Schritt, und `body` mit seinen Fassungen (`base`, Datenkonzept 6.3) bleibt so außen vor.
- `apply(schritt)` prüft erst jeden Revert gegen den Stand. Passt einer nicht (ein Feld des Schritts hat einen anderen Wert, die Annotation ist gelöscht oder endgültig gelöscht), schreibt es nichts und meldet `Applied::Outdated`; `here` sagt, ob nur Felder im Weg stehen, die dieses Gerät zuletzt schrieb (`ObjectState::field_time`), damit die Hülle die Meldung richtig fasst. Die Prüfung bleibt auch dann streng: Ein eigenes Widerrufen kann den Wert eines anderen Geräts zurückschreiben, wer ein Feld zuletzt schrieb, sagt also nicht, wessen Arbeit darin steht. Sonst schreibt es der Reihe nach, einen `patch` mit `modified` von jetzt, und gibt in `Applied::Done` den Gegenschritt (Felder und Erwartung getauscht, `del` und `restore` getauscht, in umgekehrter Reihenfolge). Ein Fehler mittendrin kommt zurück, Geschriebenes bleibt. Ein anderes Feld, das ein anderes Gerät geändert hat, stört nicht.
- Den Gegenschritt baut `apply` erst nach dem Schreiben, für jede Art gleich: Widerrufen eines Hinzufügens nennt die Zeit genau der Zeile, die das Hinzufügen schrieb, und erst nach dem Schreiben eines `add` steht diese Zeit fest. Ein Tag hat kein Feld zum Vergleichen; ein `remove` nimmt die genannten Hinzufügungen und die späteren dieses Geräts (`ObjectState::tag_adds`) und passt, solange eine davon noch lebt, sonst ist der Schritt veraltet (`here` ist dann immer `false`). Die späteren eigenen gehören dazu, weil Widerrufen eines Entfernens den Tag unter einer neuen Zeit wieder hinzufügt, die ein Schritt weiter hinten im Verlauf nicht kennen kann; eine Hinzufügung eines anderen Geräts bleibt. Ein zweites Fenster desselben Geräts zählt dabei wie derselbe Verlauf: Widerruft ein Fenster ein Hinzufügen, nimmt es auch ein späteres Hinzufügen desselben Tags aus einem anderen Fenster mit, statt „veraltet“ zu melden. Nach einem Wechsel der Gerätekennung zählen frühere eigene Hinzufügungen nicht mehr als eigen; dann ist der Schritt veraltet.
- `delete_many(ids)` legt die lebenden unter `ids` in den Papierkorb, jede einmal, als einen Schritt mit einem `restore` je Annotation (ein Zug des Radierers); ohne lebende schreibt es nichts und gibt keinen Schritt.
- Das Format der Logzeile wächst dafür nicht: Ein Schritt ist eine gewöhnliche Änderung des Geräts, das widerruft, und kommt so auf alle Geräte. `annotate-ffi` reicht den Schritt als undurchsichtiges `AnnotateUndoStep` durch (`MarkupWritten`, `CreatedMarkup.undo`, `apply_undo` mit `UndoApplied`).

## Werkzeuge

`annotate_core::tools::ToolStore` hält die Breite je Werkzeug und die Favoriten dieses Geräts im Abschnitt `[tools]` von `settings.toml` im Datenordner der App (Datenkonzept, Abschnitt 10):

```toml
[tools]
version = 1

[tools.widths]
pen = "thick"

[[tools.favorites]]
tool = "marker"
color = "#FFD60A"
width = "medium"
```

- Werkzeuge: `pen`, `marker`, `fountain`, `highlight`, `underline`, `strikeout`, `squiggly`, `rect`, `ellipse`, `line`, `arrow`, `note`, `textbox`; Breiten `thin`, `medium`, `thick` (die Grundbreite kennt die Hülle). Ohne Eintrag gilt `medium`. Solange `favorites` fehlt (ohne Datei, ohne `[tools]`, nach dem Setzen nur einer Breite), gelten zwei Favoriten: Marker `#FFD60A` und Stift `#FF453A`; eine leere Liste heißt keine.
- Gelesen wird einmal beim Öffnen. Eine Datei, die kein TOML ist, wird zu `settings.toml.broken-<ms>`, danach gilt alles wie ohne Datei. Eine höhere `version` liest der Store, soweit er sie kennt, und schreibt nie; eine Datei, die da ist, aber nicht lesbar, ebenso nicht.
- Schreiben ersetzt nur, was sich ändert: die Breite eines Werkzeugs oder die Liste der Favoriten. Andere Abschnitte (die Einstellungen von #50), andere Schlüssel in `[tools]`, Breiten und Favoriten unbekannter Werkzeuge bleiben, für die App unsichtbar; Favoriten unbekannter Werkzeuge stehen hinter den eigenen. Geschrieben wird atomar (temporäre Datei, umbenennen). Mehr als zwölf Favoriten oder eine Farbe, die kein `#RRGGBB` ist, sind `Invalid`, nichts ändert sich.

## Pflichten der Hülle

- `LibraryFiles::append` kehrt erst zurück, wenn die Bytes auf der Platte stehen (`fsync`, auf Apple `F_FULLFSYNC`). Auf Apple-Geräten implementiert die Swift-Hülle das Trait mit `NSFileCoordinator` (`CoreLibraryFiles` mit `LibraryFileWriter`, `docs/app.md`).
- `LibraryFiles::create_new` legt eine Datei nur an, wenn unter dem Pfad nichts liegt, ein ausgelagerter Platzhalter zählt als vorhanden (auf Apple `.<name>.icloud`). Ob angelegt wird, entscheidet das Dateisystem in einem Schritt (`O_EXCL`), nie ein Prüfen vor dem Schreiben; eine Standardumsetzung hat das Trait deshalb nicht (#157). Angelegte Bytes stehen bei der Rückkehr auf der Platte wie bei `append`.
- Ein Store je Bibliothek und Prozess, alle mit derselben `DeviceIdentity`. Der Befehl `amiscara-annotate` schreibt nie selbst, sondern über die laufende App. Zwei Prozesse desselben Geräts mit je einem Store auf derselben Bibliothek gibt es heute nicht: Der zweite nähme nach jedem Schreiben des ersten beim Einlesen eine neue Kennung (#188, „Gerätekennung“), schreibend tat er das schon vorher beim Anhängen. Braucht ein späterer Prozess (Befehl, MCP-Server) einen eigenen lesenden Store, muss er diese Prüfung auslassen oder über die App lesen.
- `device.json` von Sicherungen ausschließen (`DeviceIdentity::path()`), nach dem Öffnen und nach jedem Wechsel der Kennung.
- Nach `NotDownloaded` den Store erneut öffnen bzw. das Anhängen wiederholen, sobald die Datei geladen ist.
- `LibraryFiles::read_from` wartet nie auf einen Sync-Dienst: Eine ausgelagerte Datei meldet es als `NotDownloaded`, statt sie zu laden, sonst hält der Store sein Lock, bis sie da ist (`LibraryFileReader`, `docs/app.md`).
- `LibraryFiles::list_folder` läuft nur den Ordner ab, wenn die Plattform das kann: Der Store listet damit beim Öffnen, Schreiben und Einlesen nur `Amiscara Annotate/log/` auf, nie die ganze Bibliothek (#35). Die Standardumsetzung filtert `list`.
- Je Bibliothek einen eigenen Cache-Ordner an `LibraryStore::open` geben und `refresh()` aufrufen, wenn sich der Begleitordner ändert und beim Wechsel in den Vordergrund (Datenkonzept 6.4); `refresh()` erneut, solange Logs ausgelagert sind (`Refreshed::evicted`), bis sie da sind.

## Tests

- `src/log/tests.rs` mit einer Bibliothek im Speicher, die Schreiben abschneiden und Lesen scheitern lassen kann: Geräteeintrag einmal, erste Zeile, Weiterzählen nach dem Öffnen (auch mit um weniger als einen Tag zurückgestellter Uhr, mehr gibt eine neue Kennung), Monatsdateien und Konfliktkopien, Monatswechsel, halbe Zeile beim Öffnen und nach einem Fehler, Lücke, doppelte Nummer und fremde Zeit beim Öffnen (ein fremdes Log bleibt dabei unberührt), fremde und fehlende Bytes vor dem Schreiben, auch in der Datei des Vormonats, ausgelagerte eigene Datei, wiederhergestellte Sicherung; `verify` (#188): höhere bekannte Nummer gibt eine neue Kennung ohne Anhängen, die nächste Zeile mit `seq` 1 und einer Zeit nach der letzten eigenen; gleiche, kleinere und keine bekannte Nummer behalten die Kennung; gekürzte eigene Datei; gescheitertes, aber gelandetes Anhängen wechselt nicht; gescheitertes Anhängen vor einer gekürzten Datei wird geklärt und wechselt, auch über einen Neustart; gescheitertes Anhängen bei ausgelagerter Datei bleibt gemerkt und zählt mit seiner Nummer; ausgelagerte eigene Datei wechselt nicht und gibt keinen Fehler.
- `src/library.rs`: neue Bibliothek (beide Dateien mit `create_new`, nie angehängt), vorhandene (auch kaputte, neuere und ausgelagerte) `library.json` bleibt unberührt, zwei Geräte legen vor dem Abgleich an, Datei kommt zwischen Prüfen und Schreiben an (ihre Zeile bleibt die einzige, ihre Kennung gilt), zwei Threads legen in 100 Runden zugleich über `FsFiles` an (genau einer legt an, eine Zeile, `LIESMICH.txt` einmal, der Gewinner liest seine Kennung, der Verlierer dieselbe oder, solange der Gewinner noch schreibt, noch keine), abgebrochenes Anlegen, Lesefehler; dazu in `src/log/tests.rs`, dass `LogStore::open` beide Dateien einmal anlegt und `created_library` nur beim Anlegen gilt, auch nicht bei einer `library.json` eines anderen Geräts. `src/fs.rs` prüft `create_new` (mit Ordnern, zweiter Aufruf, vorhandene Datei, Pfade außerhalb).
- `src/device.rs`: neue, stabile, kaputte und neuere Datei, Datenordner ohne `device.json`, gescheitertes Erneuern.
- `src/state/tests.rs`: zwei Geräte mit `put`, Notizfassungen, Tags, `del`, `restore`, Ankern und `purge` samt später berechnetem Anker, ein Anker mit eigenem `purge` in beiden Reihenfolgen; gelöschter Cache wird gleich wieder aufgebaut, auch mit umgekehrter Reihenfolge der Dateien; Neuaufbau bei anderer Bibliothek, fehlender Kennung, anderer Version, fehlender Tabelle und Müll; halbe Zeile, abgeschlossener Rest im eigenen Log (ohne Eintrag), Quarantäne mit jedem Fall aus Datenkonzept 6.5 (Absturzrest, beschädigte Zeile vor einer Lücke, falsche Prüfsumme am Ende wartet einen Tag samt `waiting`, wird vollständig übertragen oder kommt in Quarantäne, nur die letzte von mehreren beschädigten Zeilen wartet, Rest ohne Zeilenende kommt in Quarantäne und wieder heraus, ein Stück in Quarantäne wird zum Absturzrest, wenn sein Gerät es abschließt und weiterschreibt (in einem Durchlauf oder in zweien), einer ganzen Zeile fehlt nur das Zeilenende (nah oder weit in der Zukunft, auch mit der ganzen Zeile in einer Konfliktkopie), eine fällige Zeile gegen das Format wird `format`, außer im eigenen Log, ältere Fassung ohne das wartende Stück beendet das Warten, Zeile gegen das Format aus `decode` und aus `validate`, neuere Formatversion, Zeile aus der Zukunft bis zu ihrer Zeit, kürzere Datei wartet nicht erneut, fremde und eigene Konfliktkopie, erneutes Auslagern), nicht lesbares Log, Zeile gegen das Format (zählt nicht für die Uhr), kürzere, ausgelagerte (einmal angefordert, auch nach erneutem Öffnen) und verschwundene Datei, `record` mit Lücke, Blöcke samt verschobener Position, Anker folgen ihrer Annotation, Papierkorb nach Zeit und Dokument, schreibgeschützter Cache-Ordner (Unix, nicht als root).
- `src/state/fuzz.rs`: Zufallstest mit `proptest` (256 Fälle je Lauf, `PROPTEST_CASES` für mehr): Logs von bis zu drei Geräten mit Zeilen auch weit in der Zukunft, verändert wie von Sync-Diensten und Abstürzen (abgeschnitten, ein Bit gekippt, ein Zeilenende eingefügt, eine Zeile doppelt, Bytes herausgenommen, Konfliktkopie, das Ende zurückgehalten und zwischen den Durchläufen stückweise nachgeliefert), gelesen in bis zu drei Durchläufen über bis zu 72 Stunden, mit und ohne eigenes Gerät. Das Lesen scheitert nie, Positionen und Einträge der Quarantäne liegen am Anfang oder hinter einem Zeilenende, und ein Neuaufbau zur Endzeit ergibt denselben Stand.
- `src/store/tests.rs`: Schreiben und Abfragen, `base` aus dem lokalen Stand (auch Verwerfen einer anderen Fassung), abgelehntes `base`, Papierkorb nach 30 Tagen minus 1 ms und nach 30 Tagen samt Ankern und für fremde Löschungen, Wiederherstellen davor, Leeren beim Öffnen, wartendes Log hält das Leeren einen Tag auf, scheiternder Cache (die Änderung gilt, der Stand kommt aus dem Stand davor, der nächste Start baut neu), Uhr übernimmt fremde Zeiten (eine Zeile zwei Tage voraus nicht), ausgelagerte `library.json`; zurückgebrachtes eigenes Log (#188) mit und ohne Konfliktkopie (neue Kennung schon beim Öffnen, der nächste Notiztext bleibt in einem neu aufgebauten Stand erhalten, keine zwei Zeilen mit derselben Zeit), gekürzt bei offener App mit genau einem Wechsel über Einlesen und Neustart, gelöschter Cache mit Kopie (Wechsel nach dem Lesen, Uhr nach den Zeilen der Kopie, auch wenn die Wanduhr davor steht), Neustart ohne Kürzen und ältere Kopie behalten die Kennung; 200 Änderungen über `FsFiles`, Median von `record` unter 10 ms (Wert wird ausgegeben); Öffnen, Schreiben und Einlesen listen nie die ganze Bibliothek auf, nur den Ordner der Logs (#35). `src/fs.rs` prüft `list_folder` (Inhalt, fehlender Ordner, Pfade außerhalb) und die Standardumsetzung des Traits.
- `src/store/recognize/tests.rs`: jeder Fall des Datenkonzepts 4: bekannt (auch in anderer Unicode-Schreibweise, ohne zu schreiben), umbenannt und verschoben mit erhaltenen Annotationen (auch nach erneutem Öffnen), Kopie und Konfliktkopie (ignorieren schreibt nichts), Kopie übernehmen (Annotationen außerhalb des Papierkorbs und Anker derselben Fassung, danach Umzug des Originals), neue Fassung über PDF-ID und Fingerabdruck (auch verschoben, nichts geschrieben) und als Kopie neben dem Original, selbst erzeugte Fassung bekannt, gemeinsame PDF-ID fragt nach außer der Fingerabdruck entscheidet, eingebettete Kennung (übernommen, umgezogen mit neuer Fassung, unbekannte), Fehlt mit Kandidaten (ausgelagerte Datei am Pfad gilt als vorhanden), zwei Geräte erfassen offline dieselbe Datei und landen in einer Gruppe, Zusammenlegen wartet bei ausgelagertem Log, Umzug erreicht jedes Dokument der Gruppe, Wurzel im Papierkorb, eigene Datei mit fremder eingebetteter Kennung (umbenannt, geändert, ohne Original), nur der Pfad passt, Dokument im Papierkorb. `src/documents.rs`: SHA-256, Normalform C, Fingerabdruck mit 499 und 500 Zeichen, ohne Leerraum, nur erste drei Seiten und 2000 Zeichen, Seitengrenze, Umlaute.
- `src/store/simulation.rs` mit `src/testing/sync.rs` (#34): simulierter Sync-Dienst für zwei bis vier Geräte, auf denen je der echte `LibraryStore` mit eigener `DeviceIdentity`, eigenem Cache und eigener Uhr läuft (bis zu fünf Minuten auseinander). Der Dienst hält eine Cloud mit allen Fassungen, die sie je hatte, und je Gerät eine Kopie der Bibliothek und kennt Hochladen, Herunterladen, das Zurückbringen einer älteren Fassung der Cloud über eine längere auf dem Gerät (eigene Änderungen, die noch nicht oben sind, ebenso wie fremde Logs), Auslagern (das Laden stößt der Store an) und Geräte offline; Übertragungen kommen verzögert und in beliebiger Reihenfolge an, eine neue oder vorhandene Datei wird von vorn nach hinten in Stücken geschrieben, eine ausgelagerte kommt ganz in der Fassung, die die Cloud beim Ankommen hat. In der Cloud wächst eine Datei nur; eine Fassung, die nicht an die dortige anschließt, landet als Konfliktkopie. Bytes verwirft er nie: Ist von zwei Fassungen keine der Anfang der anderen, bleiben beide, eine als Konfliktkopie `<name> (Konflikt <gerät>-<n>).<endung>` im selben Ordner. Ein Ablauf sind bis zu 59 zufällige Aktionen: Änderungen an bis zu vier Annotationen (`put`, Farbe, Notiztext, Tag hinzu und weg, Papierkorb, Wiederherstellen, Anker in zwei Fassungen, endgültig löschen), Übertragungen, offline und online, Einlesen, Neustart der App und Zeit (Minuten, rund ein Tag, eine Woche; höchstens 20 Tage, damit nichts die 30 Tage des Papierkorbs erreicht). Am Ende gehen die Uhren 25 Stunden weiter (wartende Stücke kommen so in Quarantäne), der Dienst gleicht alles ab, jedes Gerät muss danach noch einmal schreiben können, und jedes Gerät liest, bis nichts mehr kommt. Dann gilt: Jede Kopie gleicht der Cloud; alle Geräte haben denselben lokalen Stand, und er gleicht dem Stand aus allen bestätigten Zeilen; jede bestätigte Zeile steht wörtlich in einem Log der Cloud, und keine zwei tragen dieselbe Zeit (Gerät und HLC); in Quarantäne stehen nur Stücke (`rest`, `damaged`). Der normale Testlauf prüft je Test 256 Abläufe (`PROPTEST_CASES` für mehr), `scripts/sync-sim.sh` 10.000 im Release-Build, einmal je PR, der den Store ändert, und vor Releases. Gefundene Fälle stehen als Saat in `src/store/simulation.proptest-regressions` und laufen in jedem Lauf zuerst. Die Bibliothek legt entweder das erste Gerät allein an (`devices_reach_the_same_state`), oder alle Geräte legen sie an und markieren unter ihrer eigenen Kennung, bevor der Dienst eine Datei eines anderen gebracht hat (`devices_that_create_the_library_at_once_reach_the_same_state`, #157); dann öffnen alle nach dem ersten Abgleich neu. Der erste Test hat dafür keinen Parameter, damit jede gespeicherte Saat genau ihren Ablauf wieder erzeugt; der lange Lauf mischt beide Arten. Am Ende liest zusätzlich jedes Gerät die Kennung der `library.json`, die die Cloud behalten hat, diese hat eine Zeile, und Konfliktkopien von ihr gibt es nur nach gleichzeitigem Anlegen, mit höchstens einer Fassung je Gerät, das verloren hat. Nicht simuliert: Dokumente und ihr Erkennen, das Leeren des Papierkorbs nach 30 Tagen, Uhren mehr als einen Tag daneben und abgebrochene Schreibvorgänge (die prüft `tests/crash.rs`). Die Simulation setzt voraus, dass ein Sync-Dienst eine Datei von vorn nach hinten schreibt und nie zwei Geräte mit derselben Kennung laufen (unten, „Grenzen“); ob Nextcloud sich so verhält, zeigt der Praxistest #41.
- `tests/crash.rs`: Ein Kindprozess schreibt über `FsFiles` und meldet jede bestätigte Zeile; nach mindestens 200 wird er hart beendet, dreimal hintereinander. Jede gemeldete Zeile muss gültig im Log stehen, `seq` lückenlos, und der nächste Store schreibt unter derselben Kennung mit der folgenden Nummer.

## Grenzen

- Schreibt eine Kopie des Geräts mit derselben Kennung in einem Monat, in dem das Gerät selbst nichts geschrieben hat, sieht das Gerät beim nächsten Monatswechsel nur seine letzte und die neue Datei und vergibt dieselben Nummern ein zweites Mal. Die Kopie erkennt das, sobald sie weiterschreibt (fremde Bytes in ihrer neuen Monatsdatei), und wechselt die Kennung, wie im Abschnitt „Gerätekennung“ für ein zurückgekehrtes Gerät beschrieben.
- Exklusiv anlegen kann ein Gerät nur auf seiner eigenen Kopie der Bibliothek. Legen zwei Geräte dieselbe Bibliothek an, bevor der Sync-Dienst die Datei des anderen gebracht hat, schreibt jedes seine eigene `library.json` mit eigener Kennung. Dann gilt die `library.json`, die der Sync-Dienst behält; die andere bleibt als Konfliktkopie liegen und wird nie gelesen (#157). Der Store schreibt keine vorhandene `library.json` neu, und keine Kennung wird nach einer Regel (etwa „die kleinere gewinnt“) zurückgeschrieben, weil die Datei sonst zwei Schreiber hätte. Der lokale Stand nimmt die gültige Kennung beim nächsten Öffnen; die Farben der Markierungen lesen sie bei jedem Aufruf neu aus `library.json` und folgen ihr in der laufenden App sofort (`docs/app.md`). Farbbedeutungen, die das unterlegene Gerät vor dem Abgleich geändert hat, gehören zur verlorenen Kennung: Die App zeigt sie danach nicht mehr, sie stehen nur noch in den Logs. Auf dem unterlegenen Gerät meldet ein Sync-Dienst wie der Nextcloud-Client einen Konflikt für `library.json`; die Meldung ist harmlos, der Nutzer sieht sie aber.
- Ein neues Gerät, bei dem `library.json` noch nicht angekommen ist, legt beim ersten Schreiben eine eigene an, auch wenn andere Geräte schon im Begleitordner stehen; es gilt die Regel oben. Darauf zu warten, verwirft #157: Ginge `library.json` verloren, könnte sonst kein neues Gerät mehr markieren. Ob ein neues Gerät wartet oder fragt und wie die Konfliktmeldung verständlich wird, klärt #193.
- Auf Netzlaufwerken (SMB, NFS) hält das Dateisystem „nur anlegen, wenn nichts da ist“ nicht überall verlässlich ein, je nach Server und Einhängeoptionen. Legen dort zwei Geräte zugleich an, können beide eine `library.json` schreiben; es gilt dieselbe Regel wie zwischen zwei Geräten.
- Gelesen wird die Kennung immer aus der ersten Zeile (`read_library_id`); eine zweite Zeile entsteht mit `create_new` nicht mehr, nur noch durch andere Programme. Das Erkennen einer fremden oder geteilten Bibliothek folgt mit #93.
- `create_new` legt eine Datei an und schreibt sie danach; dazwischen ist sie leer oder halb. Liest der unterlegene Anleger `library.json` genau dann über `FsFiles` (Windows, Linux), sieht er keine Kennung: Der lokale Stand beginnt ohne Kennung und wird beim nächsten Öffnen neu aufgebaut, die Farben lesen die Kennung bei jedem Aufruf neu. Die Swift-Hülle liest und schreibt koordiniert und sieht die Datei erst fertig. Stürzt das Gerät in diesem Moment ab, kann neben einer fertigen `library.json` eine leere oder halbe `LIESMICH.txt` stehen bleiben.
- Bricht das Schreiben von `library.json` mitten in der Zeile ab, bleibt sie halb stehen, weil der Store sie nie neu schreibt. Eine halbe `LIESMICH.txt` bleibt ebenso stehen; das nächste Öffnen ergänzt nur `library.json`.
- Bricht schon das Anlegen des Geräteeintrags ab, bleibt er halb stehen, weil der Store ihn nur anlegt, wenn er fehlt. Das Neuschreiben mit der Sync-Prüfung (#36) behebt das.
- Eine halbe Zeile bleibt im Log stehen, weil Logs nur wachsen. Andere Geräte nehmen sie als Absturzrest in Quarantäne, sobald dahinter eine Zeile steht; als letzte Zeile wartet sie bis zu 24 Stunden.
- Ein zurückgebrachtes eigenes Log erkennt das Gerät nur an Nummern, die der lokale Stand kennt, oder an der eigenen Datei, solange der Store läuft (#188, „Gerätekennung“). Ist der lokale Stand neu aufgebaut (gelöschter Cache, neue Version der Tabellen) und fehlt zugleich die Konfliktkopie mit den neueren Zeilen oder ist sie noch nicht geladen, bleibt der Rückstand unerkannt, und das Gerät vergibt die Nummern der verlorenen Zeilen ein zweites Mal. Vorsorglich bei jeder nicht geladenen eigenen Kopie die Kennung zu wechseln, wäre in den meisten Fällen unnötig.
- Scheitert beim erkannten Rückstand das Erneuern der Kennung (`device.json` lässt sich nicht schreiben), scheitert das Einlesen mit diesem Fehler und damit auch das Öffnen der Bibliothek, wie beim Öffnen mit fremden Zeilen im eigenen Log. Weitergeschrieben wird unter der alten Kennung so nie; gelesen wird erst wieder, wenn die Kennung geschrieben werden kann.
- Wurde die Uhr des Geräts seit den verlorenen eigenen Zeilen zurückgestellt und steht keine von ihnen mehr in einem Log, können die Zeilen unter der neuen Kennung vor ihnen einsortiert werden: Die Zeiten der verlorenen Zeilen kennt der lokale Stand nicht, die Uhr läuft nur ab der letzten Zeile weiter, die noch im eigenen Log steht.
- Nach einem Wechsel der Kennung gelten die Logs der alten als fremd: Ein abgeschlossener Rest darin kommt beim Neuaufbau als `rest` in Quarantäne, statt übergangen zu werden; gelesen wird dahinter trotzdem.
- Schreibt ein Sync-Dienst eine Datei in der Mitte statt als Ganzes, gilt eine Zeile in Übertragung, hinter der schon eine ganze Zeile steht, als Rest oder beschädigt und fehlt bis zum nächsten Neuaufbau. Ebenso, wenn eine Kopie des Geräts mit derselben Kennung schreibt (oben).
- Eine kopierte Geräteordner-Struktur (etwa `log/<geraet>/unter/…`) und Dateien ohne `.jsonl` liest der Store nicht. Eigene Konfliktkopien liest er nur; fehlende Zeilen übernehmen und die Kopie löschen folgt mit #186, zusammen mit dem Löschen im Dateizugriff und dem Löschen alter Logs (Datenkonzept 7).
- Der Schlüssel einer Zeile in Quarantäne ist der SHA-256 ihrer Bytes: Stehen dieselben ungültigen Bytes an zwei Stellen (etwa in einem Log und seiner Kopie), gibt es einen Eintrag, und die zweite Stelle wird ohne Warten übergangen. Eine zurückgestellte Zeile (`future`, `newer`) übernimmt den Eintrag derselben Bytes ohne Text, damit sie zu ihrer Zeit angewendet wird. Ist sie angewendet und fehlt ihrem Stück im ersten Log weiter das Zeilenende, steht dieses Stück danach wieder als `damaged` in der Liste.
- Wird ein wartendes Log kürzer als die wartende Position, liest der Store es ab dem Anfang und vergisst das Warten; ein schon angelegter Eintrag für das Stück bleibt dann stehen, auch wenn die Zeile später gelesen wird.
- Stellt jemand die Uhr eines Geräts im laufenden Betrieb zurück, wendet es eigene Zeilen mit der alten, nun mehr als 24 Stunden späteren Zeit bei `record` trotzdem an; beim nächsten Neuaufbau stellt es sie zurück, bis ihre Zeit nah genug ist. Beim nächsten Start nimmt es eine neue Kennung (oben, „Öffnen“).
- Lagert das System eine Logdatei nach dem Laden erneut aus, fordert der Store sie beim nächsten Einlesen wieder an; ob die Hülle oft genug neu einliest, klärt M4.
- Beim Öffnen gilt jeder Fehler beim Prüfen der Tabellen als „passt nicht“: Auch ein vorübergehender Fehler von SQLite baut den Cache neu auf. Das kostet nur Zeit.
- Auf dem iPad ausgelagerte Dateien lassen sich nicht lesen: Ein dort verschobenes Dokument gilt als fehlend, bis die Datei an ihrem neuen Ort geladen ist; die Begleitdaten bleiben. Kandidaten für ein fehlendes Dokument sind nur Dateien gleicher Größe; ein verschobenes und zugleich geändertes Dokument erkennt erst das Öffnen (PDF-ID, Fingerabdruck).
- Eine neue Fassung meldet der Store nur; Pfad, Hash und Anker schreibt das Neu-Verankern (#37). Bis dahin meldet jedes Öffnen wieder `NewVersion`.
- `adopt_copy` schreibt Dokument, Annotationen und Anker als einzelne Zeilen. Bricht es mittendrin ab, hat die Kopie die bis dahin kopierten Annotationen.
- Zwei Kennungen werden nur zusammengelegt, solange beide Dokumente leben und Hash und Pfad gleich sind; eine Kette über ein Dokument im Papierkorb endet bei ihm (`root`).
- `document_facts` liest die ganze Datei, bevor es die Größe prüft (`LibraryFiles` kennt keine Abfrage der Größe). `reconcile` liest nur Kandidaten mit der Größe eines erfassten Dokuments; die App ruft `reconcile` noch nicht auf, das Erkennen fehlender Dokumente kommt mit dem Bereich „Fehlende Dokumente“ (M4).
- Eine PDF-Dokument-ID über 256 Bytes zählt als fehlend.
- Die App erkennt eine Datei beim Öffnen für die Markierungen; die Lesestelle hängt bis #40 weiter am Pfad.
- Stellt ein Gerät nach langer Zeit offline eine Annotation aus dem Papierkorb wieder her, während ein anderes sie nach 30 Tagen endgültig löscht, gewinnt das Löschen (dauerhafter Grabstein, Datenkonzept 6.3). Das trifft nur Wiederherstellungen, die das andere Gerät erst nach Ablauf der Frist erreichen.
- Neu aufgebaut wird der Cache nur aus den Gründen unter „Öffnen und Neuaufbau“. Ist er an einer Stelle kaputt, die SQLite erst bei einer späteren Abfrage bemerkt, scheitern Abfragen und `record` mit `StoreError::Cache`, bis der Cache-Ordner gelöscht wird; die Änderungen stehen trotzdem im Log.
- Einzeldokumente (`single/` im Datenordner) und das Übernehmen eigener Konfliktkopien gehören nicht zu diesem Schritt.
- `sync_all` ist auf Apple-Geräten langsam. Der Swift-Probelauf (`scripts/ffi-smoke.sh`) misst 50 Markierungen über `LibraryFileWriter` (je zwei Zeilen mit `F_FULLFSYNC`) und scheitert ab einem Median von 50 ms; auf dem Mac liegt er bei rund 18 ms, auf dem iPad prüft es die Prüfung von Hand.
