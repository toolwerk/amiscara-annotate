# Stift-Spike: reine PencilKit-Fläche als Vergleich

Versuchs-App für das iPad zu #9. Ergebnis und Empfehlung stehen in [`docs/spikes/stift.md`](../../docs/spikes/stift.md). Seit der Freihand der App (#29) misst die Zeitlupe die App selbst; die Versuchs-App liefert nur noch die reine Zeichenfläche als Vergleich. Sie ist kein Teil des Produkts und läuft nicht in `scripts/check.sh`.

## Aufbau

- `project.yml`: Projekt `StiftSpike` für xcodegen, nur iPadOS 18, Bundle-ID `net.staude.amiscara.annotate.spike-stift`. Ohne Kern und ohne Dateien der App, damit sie unabhängig von deren Stand baut. Der frühere Modus „Kacheln“ mit einer Kopie der Kachelansicht ist entfallen, die App zeichnet die Freihand jetzt selbst über ihren Kacheln.
- `Sources/PlainCanvasView.swift`: „Rein“, eine bildschirmfüllende `PKCanvasView` auf Weiß mit einem Raster von 10 pt, Werkzeug Stift in Schwarz mit 3 pt, nur für den Stift.
- `Sources/FrameMonitor.swift`: zählt zwischen Aufsetzen und Abheben des Stifts Bilder und verpasste Bilder (Abstand über 1,5 Bildern, jedes ausgefallene Bild einzeln, `FrameGap`) mit einem `CADisplayLink` bis 120 Hz.
- `Sources/StrokeCodec.swift`: der Hin- und Rückweg der Striche aus dem Spike (`Voll`, `Ohne Neigung`, `Minimal`), nur noch für die Tests. Das Format der App steht in `docs/datenkonzept.md` 5.3, ihr Codec in `apps/AmiscaraAnnotate/AmiscaraAnnotate/Document/InkCodec.swift`.
- `Tests/`: `StrokeCodecTests` und `FrameGapTests` auf dem Mac, ohne Gerät.
- `tools/latency.py` und `messung.csv`: Auswertung der Zeitlupenmessung; `tools/raster.py` legt ein PDF mit demselben Raster für die App an.

## Starten

Voraussetzungen: xcodegen und Xcode.

```bash
cd spikes/stift
xcodegen generate
xcodebuild test -scheme StrokeCodecTests -destination 'platform=macOS'
open StiftSpike.xcodeproj
```

In Xcode das Schema `StiftSpike` mit einem iPad mit Apple Pencil als Ziel starten (Signierung mit dem eigenen Team). Im Simulator lässt sich die Oberfläche ansehen, aber kein Stift messen.

## Messung der Latenz

Gebraucht werden das iPad mit Apple Pencil und ein iPhone mit Zeitlupe (240 Bilder je Sekunde). Gemessen wird die Mehrlatenz der Freihand der App über den Kacheln gegenüber der reinen Zeichenfläche dieser Versuchs-App; die Grenze ist 5 ms.

1. `python3 tools/raster.py raster.pdf` legt eine Seite A4 mit Raster von 10 pt an. Das PDF in eine Bibliothek der App legen und öffnen, Zoom 1 („Originalgröße“), Freihand mit dem Stift wählen.
2. iPhone fest über dem iPad, das Raster gut im Bild. Je Modus einige zügige, gerade Striche entlang einer Rasterlinie ziehen und filmen: in der App (`app`) und in dieser Versuchs-App (`rein`).
3. Aus der Mitte jedes Strichs rund 20 Einzelbilder je Modus auswählen. Je Bild in `messung.csv` eintragen:
   - `modus`: `rein` oder `app` (`kacheln` aus dem früheren Modus der Versuchs-App wird noch gelesen)
   - `bild`: Nummer des Einzelbilds (nur zur Nachverfolgung)
   - `abstand`: Weg von der Stiftspitze bis zum Ende des gezeichneten Strichs, in Rastereinheiten auf ein Zehntel
   - `schritt`: Weg der Spitze seit dem vorigen Einzelbild, in Rastereinheiten auf ein Zehntel
   Dezimalzahlen mit Punkt schreiben (`2.5`); eine Zeile mit Komma als Dezimalzeichen hat zu viele Felder und wird übersprungen.
4. `python3 tools/latency.py` (oder `tools/latency.py <datei> --fps 240`) gibt je Modus Anzahl, Median und Mittel in ms aus, danach die Mehrlatenz als Differenz der Mediane (`app` minus `rein`). Zeilen ohne Zahl oder mit `schritt` 0 werden mit Meldung übersprungen, unter 5 Werten je Modus kommt eine Warnung.

Liegt die Mehrlatenz über 5 ms, setzt ein Folge-Issue den Ausweg aus `docs/spikes/stift.md` um; er ändert in der App nur `TileView/InkCapture.swift`. Dazu nach jedem Strich „Bilder n, verpasst m“ in der Leiste ablesen; „Zurücksetzen“ leert Zeichnung und Zähler.
