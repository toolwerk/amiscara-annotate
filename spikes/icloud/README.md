# Spike: iCloud-Bibliothek über ein UniFFI Foreign Trait

Versuchs-App für Mac und iPad zu Issue #8. Sie prüft, ob der Rust-Kern eine Bibliothek in einem vom Nutzer gewählten iCloud-Ordner zuverlässig sieht, ausgelagerte Dateien erkennt und nachlädt und fremde Änderungen ohne Neustart mitbekommt. Das Ergebnis und die Empfehlung für M4 stehen in [`docs/spikes/icloud.md`](../../docs/spikes/icloud.md).

Die App ist bewusst klein und bleibt neben der echten App in `apps/AmiscaraAnnotate`: Sie trägt nur die Versuche und wird nicht weitergepflegt. Was sich bewährt, wandert in M4 in die echte Hülle.

## Was sie zeigt

- den gewählten Ordner, den Gerätenamen und die Gerätekennung dieses Geräts
- alle Dateien der Bibliothek mit Zustand (lokal, nicht geladen, wird geladen) und Größe, bei einer nicht geladenen Datei den Knopf „Laden“
- je Logdatei unter `Amiscara Annotate/log/` die letzten 20 Zeilen und zu jeder Zeile die gemessene Verzögerung: erste Anzeige auf diesem Gerät minus Zeit in der Zeile, in Millisekunden. Zeilen, die beim Wählen des Ordners schon dort lagen, stehen als „beim Start vorhanden, nicht gemessen“ da, damit Median und Maximum nur echte Messwerte enthalten. Gemessen wird gegen die Uhr des anderen Geräts, der Wert enthält also Übertragung plus Gangunterschied der beiden Uhren
- „Zeile anhängen“ schreibt `<ISO 8601 mit Millisekunden>\t<Gerätename>\t<laufende Nummer>` nach `Amiscara Annotate/log/<gerätekennung>/spike.txt` (der Begleitordner nach [Datenkonzept, Abschnitt 3](../../docs/datenkonzept.md))

Den Dateizugriff erfüllt `ICloudFiles` (Foreign Trait `LibraryFiles` aus `annotate-ffi`): auflisten über einen Enumerator mit Downloadstatus, lesen und anhängen über `NSFileCoordinator`, nachladen über `startDownloadingUbiquitousItem`. Eine ausgelagerte Datei wird vor dem Lesen erkannt und als „nicht geladen“ gemeldet, statt im koordinierten Lesezugriff auf das Nachladen zu warten. `FolderPresenter` beobachtet den Ordner mit `NSFilePresenter` und löst nach 200 ms Ruhe einen Durchlauf des Kerns aus; er gehört dem Koordinator von `ICloudFiles`, damit die eigenen Schreibvorgänge nicht als fremde Änderung zurückkommen. Die Lese-Logik selbst (Position je Logdatei, letzte Zeilen, Laden anstoßen) steckt im Kern in `annotate-core/src/library.rs`.

## Voraussetzungen

- Xcode, [xcodegen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`) und ein Apple-Entwickler-Team für die Signierung.
- Der Kern als XCFramework: `scripts/build-ffi.sh debug` im Wurzelverzeichnis des Repos. Die Versuchs-App bindet `apps/AmiscaraAnnotate/Generated/AnnotateFFI.xcframework` und `annotate_ffi.swift` statisch ein. PDFium braucht sie nicht, sie öffnet kein PDF.
- Für die Versuche ein echtes iPad und ein Mac mit derselben Apple-ID. Im Simulator lässt sich das Auslagern von Dateien nicht verlässlich nachstellen.

```bash
cd "$(git rev-parse --show-toplevel)"
scripts/build-ffi.sh debug
cd spikes/icloud && xcodegen generate
open SpikeICloud.xcodeproj
```

Das `.xcodeproj` ist nicht eingecheckt, nach Änderungen an `project.yml` neu erzeugen. Der Spike läuft nicht in `scripts/check.sh`: Die Versuche brauchen Signierung und ein Gerät. Dass er baut, prüft man von Hand:

```bash
cd spikes/icloud && xcodegen generate
xcodebuild -scheme SpikeICloud -destination 'generic/platform=macOS' CODE_SIGNING_ALLOWED=NO build
xcodebuild -scheme SpikeICloud -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
```

## Ablauf der Versuche

Vorbereitung: einen leeren Ordner in iCloud Drive anlegen (z. B. `iCloud Drive/Amiscara Spike`), ein paar PDFs hineinlegen, die App auf dem Mac und auf dem iPad starten und dort jeweils über „Ordner wählen“ denselben Ordner wählen.

1. **Änderung vom Mac auf dem iPad, ohne Neustart.** Auf dem Mac mindestens zehnmal „Zeile anhängen“, dazwischen jeweils einige Sekunden warten. Das iPad bleibt dabei im Vordergrund. Erwartet: Jede Zeile erscheint auf dem iPad von selbst, mit der gemessenen Verzögerung. Notiert werden Median und Maximum.
2. **Ausgelagerte Datei.** Auf dem iPad in „Dateien“ bei einem PDF des Ordners „Download entfernen“ wählen. Erwartet: Die App zeigt es als „nicht geladen“, „Laden“ setzt es auf „wird geladen“ und danach wieder auf „lokal“. Notiert wird, wie lange das Nachladen dauert und ob die Datei als `.icloud`-Platzhalter oder mit echtem Namen auftaucht.
3. **Hintergrund.** Die App auf dem iPad in den Hintergrund schicken, auf dem Mac zwei Zeilen anhängen, die App wieder öffnen. Erwartet: Beide Zeilen erscheinen, spätestens durch das Neueinlesen im Vordergrund.

Die Messwerte und die Antworten auf die offenen Fragen (Platzhalter, Meldungen des Presenters, Hintergrund, Dauer des Nachladens, Berechtigungen, Swift-6-Fallen) stehen in [`docs/spikes/icloud.md`](../../docs/spikes/icloud.md).
