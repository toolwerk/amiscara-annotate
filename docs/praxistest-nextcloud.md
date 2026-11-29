# Praxistest: Abgleich über Nextcloud zwischen zwei Macs (#41)

Eine Bibliothek liegt im Nextcloud-Ordner zweier Macs. Beide markieren eine Woche lang ohne Abgleich, dann gleichen sie ab und müssen denselben Stand zeigen. Danach folgen kürzere Prüfungen bei laufendem Abgleich. Die Simulation des Stores (`docs/store.md`, Abschnitt „Tests“) setzt voraus, dass ein Sync-Dienst Dateien als Ganzes und von vorn nach hinten bringt; dieser Test zeigt, ob das mit dem Nextcloud-Client stimmt.

Abgedeckt sind die Erledigt-Punkte von #41, Punkt 2 des Sammel-Issues #195 (beide Geräte legen die Bibliothek offline an) und die Stände von main zu Neu-Verankern (#37), verdichtetem Stand (#38) und Nur-Lesen (#158). Die Lesestelle über Geräte (#40) ist ein Zusatz, sobald sie gemergt ist.

Dauer: gut eine Woche, davon etwa zwei Stunden am Gerät.

## Begriffe

- **Mac A, Mac B:** die beiden Rechner. Mac A legt die Testdaten an.
- **Bibliothek:** der Ordner `Praxistest Annotate` im Nextcloud-Ordner.
- **Begleitordner:** `Amiscara Annotate/` in der Bibliothek. Ihn legt die App mit der ersten Markierung an: `library.json` (Kennung der Bibliothek), `LIESMICH.txt`, `devices/` (ein Eintrag je Gerät), `log/<gerät>/<jjjj-mm>.jsonl` (die Änderungen je Gerät) und `state/` (verdichteter Stand je Gerät).
- **Prüfskript:** `tools/sync/praxistest.py` (nur Python 3, keine Pakete). Eine Kopie liegt nach Schritt V3 im Ordner `Praxistest Annotate-Material`, damit es auf beiden Macs am selben Ort liegt. Es prüft Form, Nummernfolge und Kennungen der Dateien, nicht die Prüfsumme jeder Zeile; maßgeblich für Zeilen in Quarantäne ist das Popover der Wolke in der App.

## Vorbereitung

**V1. Rechner.** Zwei Macs mit macOS 15 oder neuer, Uhrzeit automatisch. Auf beiden der Nextcloud-Desktop-Client mit demselben Konto und einem normalen Sync-Ordner (unten `~/Nextcloud`, sonst den Pfad anpassen). Virtuelle Dateien für diesen Ordner aus: Die App behandelt ausgelagerte Dateien bisher nur für iCloud.

**V2. App.** Auf beiden Macs dasselbe Commit von `main` bauen und die Kurzform notieren (`git rev-parse --short HEAD`):

```sh
./setup.sh
cd apps/AmiscaraAnnotate && xcodegen generate && open AmiscaraAnnotate.xcodeproj
```

In Xcode das Schema `AmiscaraAnnotate` mit Ziel „My Mac“ starten (⌘R). Für die Woche reicht es, die App danach aus Xcode oder über „Product“ › „Show Build Folder in Finder“ (`Products/Debug`) zu starten.

Nach dem ersten Start auf beiden Macs die Gerätekennung ansehen. Sie muss verschieden sein; ist sie gleich (Mac B wurde mit dem Migrationsassistenten von Mac A eingerichtet), auf Mac B die App beenden, die Datei löschen und die App neu starten:

```sh
cat ~/Library/Application\ Support/net.staude.amiscara.annotate/device.json
```

**V3. Testdaten (nur Mac A).** Im Repo:

```sh
python3 tools/sync/praxistest.py testdaten ~/Nextcloud/"Praxistest Annotate"
```

Das legt vier PDFs an (`Skript Statistik.pdf` mit 5 Seiten, `Artikel Lernen.pdf`, `Übungsblatt 1.pdf`, `Kapitel 2/Skript Wahrscheinlichkeit.pdf`) und daneben `Praxistest Annotate-Material/` mit `Fassung 2/Skript Statistik.pdf` (eine Seite mehr vorn, in Merksatz B ist ein Wort geändert) und `praxistest.py`. Warten, bis der Client auf beiden Macs „synchronisiert“ zeigt, und auf Mac B im Finder nachsehen, dass alles angekommen ist.

**V4. Kurzbefehle (beide Macs).** Für die folgenden Schritte im Terminal:

```sh
export PT_BIB="$HOME/Nextcloud/Praxistest Annotate"
export PT="$HOME/Nextcloud/Praxistest Annotate-Material/praxistest.py"
python3 "$PT" pruefen "$PT_BIB"
```

Erwartet: „Noch kein Begleitordner“.

**V5. Bibliothek in der App.** Auf beiden Macs „Bibliothek hinzufügen…“ (⇧⌘O) und `Praxistest Annotate` wählen. Noch nichts markieren. Die Wolke in der Kopfzeile zeigt im Popover „Noch keine Begleitdaten. Sie entstehen mit der ersten Markierung.“

## Teil 1: eine Woche ohne Abgleich

**1.1 Abgleich anhalten (Tag 0, beide Macs).** Im Nextcloud-Client „Synchronisierung pausieren“ (oder das Netzwerk ganz aus). Nach jedem Neustart des Macs in der Woche nachsehen, dass die Pause noch gilt; ein Neustart des Clients kann sie aufheben.

**1.2 Erste Markierungen auf Mac A.**

- `Skript Statistik.pdf`: genau zwei Markierungen, nur auf Mac A und bis Teil 3 keine weitere in diesem Dokument: Merksatz A auf Seite 2 (ganzer Satz über beide Zeilen, Gelb) und Merksatz B auf Seite 3 (ganzer Satz über beide Zeilen, Grün).
- `Artikel Lernen.pdf`: drei Markierungen in verschiedenen Arten, eine mit der Notiz „Notiz von Mac A“.
- Bedeutung der Farbe Violett: eine Markierung anklicken, im Menü darüber den violetten Punkt mit der rechten Maustaste anklicken, „Bedeutung ändern…“ und „Von Mac A“ eingeben. Das geht erst nach der ersten Markierung.

**1.3 Erste Markierungen auf Mac B.**

- `Übungsblatt 1.pdf`: zwei Markierungen, eine mit der Notiz „Notiz von Mac B“.
- `Kapitel 2/Skript Wahrscheinlichkeit.pdf`: zwei Markierungen.
- `Artikel Lernen.pdf`: eine Markierung an einer anderen Stelle als auf Mac A.
- Bedeutung von Violett wie auf Mac A, aber „Von Mac B“.

**1.4 Stand ansehen (beide Macs).** `python3 "$PT" pruefen "$PT_BIB"`: ein Gerät, keine Befunde. Die Kennung aus `library.json` notieren; sie ist auf beiden Macs verschieden, das ist hier richtig.

**1.5 Tage 1 bis 6.** An mindestens drei verschiedenen Tagen auf jedem Mac die App öffnen und je Tag: zwei oder drei neue Markierungen (nicht in `Skript Statistik.pdf`), bei einer die Farbe ändern, eine eigene löschen, eine Notiz ändern. Mindestens einmal den Mac neu starten und einmal über Nacht ruhen lassen.

**1.6 Vor dem Abgleich (Tag 7 oder später, beide Macs).** Je Dokument die Zahl der Markierungen im Reiter „Annotationen“ in die Tabelle unten eintragen. Dann den Stand sichern:

```sh
python3 "$PT" pruefen "$PT_BIB" > ~/Desktop/praxistest-vorher-$(hostname -s).txt
```

## Teil 2: Abgleich

**2.1** Auf Mac A die Pause im Nextcloud-Client beenden und warten, bis er „synchronisiert“ zeigt. Dann auf Mac B. Auf einem Mac (erwartet Mac B, weil Mac A zuerst hochgeladen hat) meldet der Client einen Konflikt für `library.json`. **Den Konflikt nicht auflösen** und keine Fassung auswählen: Das würde die Kennung der Bibliothek ändern. Der Hinweis ist harmlos (`docs/store.md`, „Grenzen“). Bis der Client auf beiden Macs „synchronisiert“ zeigt, nichts markieren und die App nicht neu starten: Der Client benennt die eigene `library.json` erst um und lädt dann die andere; ein Öffnen dazwischen legte eine dritte Kennung an.

**2.2** Die App auf beiden Macs beenden und neu starten (erst dann übernimmt der lokale Stand die gültige Kennung der Bibliothek), zwei Minuten warten, dann auf beiden Macs prüfen und das Ergebnis sichern:

```sh
python3 "$PT" pruefen "$PT_BIB" | tee ~/Desktop/praxistest-nachher-$(hostname -s).txt
```

Zwischen den beiden Läufen nichts markieren; weicht die Prüfsumme ab, fünf Minuten warten und auf beiden erneut prüfen.

**Erwartet:**

- Jedes Dokument zeigt auf beiden Macs alle Markierungen beider Geräte: die Summe der Spalten aus 1.6. Gelöschte fehlen auf beiden.
- Beide zeigen dieselben Farben und für Violett dieselbe Bedeutung, die des Macs ohne Konfliktkopie (erwartet „Von Mac A“). Dass die Bedeutung des anderen fehlt, ist eine bekannte Grenze (#193).
- Notizen beider Geräte sind da, fremde mit „Anderes Gerät“.
- Popover der Wolke: zwei Geräte („Mac“ mit den letzten vier Zeichen der Kennung), eines davon „dieses Gerät“, Zustand abgeglichen, keine Zeilen in Quarantäne, kein „Vom Mac fehlen Änderungen …“, kein Schloss.
- Prüfskript auf beiden: „keine Befunde“, dieselbe Kennung von `library.json`, dieselbe „Prüfsumme Logs“ und dieselben Zeilen je Gerät. Auf dem Mac, der den Konflikt gemeldet hat, ein Hinweis „Konfliktkopie von library.json“ mit der Kennung, die er in 1.4 hatte; auf dem anderen fehlt sie meist, weil der Client Konfliktkopien nicht hochlädt. Eine Konfliktkopie von `LIESMICH.txt` ist ebenso harmlos, ebenso mit Python ab 3.14 ein Hinweis „state/… gehört zur Bibliothek …“ für den Stand, den ein Mac vor dem Abgleich abgelegt hat (er wird am nächsten Tag ersetzt, 3.3).

**Befund**, wenn eine Markierung fehlt oder doppelt ist, die Macs verschiedene Farben zeigen, die App beim Öffnen scheitert oder hängt, das Skript einen Befund nennt (etwa eine Konfliktkopie eines Logs oder eine Lücke) oder die Prüfsummen nach dem Warten verschieden bleiben.

## Teil 3: bei laufendem Abgleich

**3.1 Live.** Auf beiden Macs `Übungsblatt 1.pdf` öffnen. Auf Mac A eine Markierung setzen: Sie erscheint auf Mac B ohne Zutun, notieren, nach wie vielen Sekunden. Dasselbe umgekehrt, dazu eine Notiz ändern. Erwartet: unter einer Minute (der Client sieht in Abständen auf dem Server nach).

**3.2 Neu-Verankern (#37).** `Skript Statistik.pdf` auf beiden Macs schließen. Auf Mac A im Finder `Praxistest Annotate-Material/Fassung 2/Skript Statistik.pdf` in die Bibliothek kopieren und die alte Datei ersetzen. Dann auf Mac A öffnen.

- Erwartet auf Mac A: Hinweis „Die Datei wurde außerhalb der App geändert (6 statt 5 Seiten).“ und „1 von 2 Markierungen wiedergefunden, 1 verwaist.“ Merksatz A ist auf Seite 3 markiert. „Verwaiste zeigen“ nennt Merksatz B mit einer ähnlichen Stelle auf Seite 4 und „Hier verankern“; noch nicht anklicken.
- Eine Minute warten, dann auf Mac B öffnen. Erwartet: Merksatz A auf Seite 3, im Reiter „Annotationen“ „Verwaist (1)“ mit Merksatz B. Zeigt Mac B den Hinweis selbst, ist das in Ordnung.
- Auf Mac A „Hier verankern“. Erwartet auf beiden: Merksatz B auf Seite 4, nichts mehr verwaist. Prüfskript auf beiden: keine Befunde, gleiche Prüfsumme.

**3.3 Verdichteter Stand (#38).** Jedes Gerät legt höchstens einmal am Tag nach einem vollständigen Abgleich und einer Änderung seinen Stand ab, auch schon in der Woche ohne Abgleich. Das Prüfskript zeigt die Änderungszeit der Datei auf diesem Mac; für das andere Gerät übernimmt der Client meist die Zeit, zu der es die Datei geschrieben hat. Am Tag nach Teil 2 auf beiden Macs etwas markieren und die App offen lassen, bis der Abgleich durch ist. Erwartet danach: Für beide Geräte nennt das Skript einen verdichteten Stand mit einer Zeit nach Teil 2, und es gibt keinen Hinweis „gehört zur Bibliothek …“ (den Kopf liest das Skript nur mit Python ab 3.14). Dann auf Mac B die App beenden, ihren Zwischenstand löschen (das betrifft alle Bibliotheken der App auf diesem Mac, sie werden neu aufgebaut) und die App neu starten:

```sh
rm -rf ~/Library/Caches/net.staude.amiscara.annotate/state
```

Erwartet: dieselben Markierungen, Notizen, Farben und Verwaisten wie vorher, Prüfskript ohne Befunde. Ob die App dabei vom verdichteten Stand gestartet ist, zeigt sie nicht an. Wer auch den Stand von Mac B als Quelle prüfen will, wiederholt das auf Mac A.

**3.4 Nur zum Lesen (#158).** Prüfsumme notieren, dann auf Mac A:

```sh
python3 "$PT" format "$PT_BIB" 2
```

Warten, bis der Client synchronisiert hat. Erwartet auf beiden Macs nach dem nächsten Abgleich oder dem Öffnen des Popovers: Wolke mit Schloss, im Popover „Diese Bibliothek stammt aus einer neueren Version von Amiscara Annotate. Markierungen lassen sich ansehen, aber erst nach einem Update ändern.“ Markieren, Notiz, Farbe und Löschen zeigen denselben Text als Meldung, nichts entsteht; die Prüfsumme bleibt gleich. Danach auf Mac A `python3 "$PT" format "$PT_BIB" 1`, synchronisieren lassen und die App auf beiden Macs neu starten: Markieren geht wieder.

**3.5 Zusatz: Lesestelle (#40), sobald gemergt.** Auf Mac A `Artikel Lernen.pdf` bis Seite 3 lesen und schließen. Auf Mac B öffnen. Erwartet: das Angebot, auf Seite 3 weiterzulesen.

## Ankreuzliste

- [ ] V1 bis V5: Commit, Versionen und Gerätekennungen notiert, Kennungen verschieden
- [ ] 1.1 bis 1.4: Abgleich angehalten, erste Markierungen auf beiden Macs, je ein Gerät und eine eigene Kennung der Bibliothek
- [ ] 1.5: an mindestens drei Tagen auf jedem Mac markiert, geändert, gelöscht; Pause nach jedem Neustart geprüft
- [ ] 1.6: Zahlen eingetragen, Stand vorher gesichert
- [ ] 2.2: alle Markierungen beider Geräte auf beiden Macs, gleiche Farben, Popover ohne Hinweis
- [ ] 2.2: Prüfskript auf beiden ohne Befunde, gleiche Prüfsumme, Konfliktkopie von `library.json` vermerkt
- [ ] 3.1: Live-Abgleich in beide Richtungen, Sekunden notiert
- [ ] 3.2: Neu-Verankern wie erwartet auf beiden Macs
- [ ] 3.3: verdichteter Stand für beide Geräte, Neustart ohne Zwischenstand mit gleichem Stand
- [ ] 3.4: Nur zum Lesen auf beiden Macs und wieder zurück
- [ ] 3.5 (Zusatz, nach #40): Weiterlesen auf Mac B
- [ ] Jeder Befund als eigenes Issue (Schritt, Erwartung, Beobachtung, Ausgabe des Prüfskripts, macOS- und Client-Version, Commit; keine vollständigen Pfade mit dem Benutzernamen)
- [ ] #195, Punkt 2, abgehakt (Teil 1 und 2 decken ihn ab) und Ergebnis als Kommentar an #41

## Protokoll

| | Mac A | Mac B |
|---|---|---|
| Commit, macOS, Nextcloud-Client | | |
| Gerätekennung (letzte vier Zeichen) | | |
| Kennung von `library.json` in 1.4 | | |
| Markierungen in 1.6: `Skript Statistik.pdf` | 2 | 0 |
| `Artikel Lernen.pdf` | | |
| `Übungsblatt 1.pdf` | | |
| `Kapitel 2/Skript Wahrscheinlichkeit.pdf` | | |
| Prüfsumme Logs nach 2.2 | | |
| Konfliktkopie von `library.json` (ja/nein) | | |
| Live-Abgleich 3.1 (Sekunden) | | |

## Bekannte Grenzen, kein Befund

- Die Farbbedeutung des Macs, dessen `library.json` zur Konfliktkopie wurde, fehlt danach; der Client meldet dort einen Konflikt (`docs/store.md`, „Grenzen“, #193).
- In der Woche ohne Abgleich zeigt das Popover nur das eigene Gerät, weil keines vom anderen weiß.
- Kommt #193 vor dem Test, ändert sich das Verhalten eines neuen Geräts ohne `library.json` nur, wenn es schon andere Geräte im Begleitordner sieht; in diesem Ablauf sieht keines das andere.
- Virtuelle Dateien des Clients und das iPad mit der Nextcloud-App gehören nicht zu diesem Test.
