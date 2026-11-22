# Stift-Spike: PencilKit über der Kachelansicht

Versuchs-App für das iPad zu #9. Ergebnis und Empfehlung stehen in [`docs/spikes/stift.md`](../../docs/spikes/stift.md). Die App ist kein Teil des Produkts und läuft nicht in `scripts/check.sh`.

## Aufbau

- `project.yml`: Projekt `StiftSpike` für xcodegen, nur iPadOS 18, Bundle-ID `net.staude.amiscara.annotate.spike-stift`. Die Kachelansicht (`TileLayout`, `TiledDocumentLayer`, `TileRenderQueue`) liegt als Kopie im Stand des Spikes in `Sources/TileView/`, weil die App sie mit #10 auf Zoom in der Scroll-Ansicht umgestellt hat; `CoreBridge.swift` und `CoreError.swift` kommen unverändert per Pfad aus `apps/AmiscaraAnnotate`, ebenso `Generated/` mit dem Kern.
- `Sources/StrokeCodec.swift`: Striche als Punktfolge (`SpikeStroke`, `SpikePoint`) in PDF-Punkten und zurück über `PKStrokePoint`, `PKStrokePath` und `PKStroke`, in drei Stufen: `Voll` (alle Werte), `Ohne Neigung` (Azimut 0, Höhe π/2), `Minimal` (Lage, Druck und Zeit wie im Datenkonzept, dazu eine Breite je Strich als mittlere Größe, Deckkraft und Zweitskala 1). Gespeichert wird alles, was `PKStrokePoint` hat, dazu Zufallswert und Entstehungszeit des Strichs; nur die Maske des Radierers nicht, der Spike radiert nicht.
- `Sources/PageCanvasView.swift`: Modus „Kacheln“. Scroll-Ansicht mit Zoom 1 bis 4, die Kacheln werden beim Zoomen nur vergrößert. Je Seite im Vorlauf ein Raster und eine durchsichtige `PKCanvasView` (`pencilOnly`), Striche enden am Seitenrand. Scrollen und Zoomen nur mit dem Finger.
- `Sources/PlainCanvasView.swift`: Modus „Rein“, eine bildschirmfüllende `PKCanvasView` auf Weiß mit demselben Raster und Werkzeug (Stift, Schwarz, 3 pt).
- `Sources/FrameMonitor.swift`: zählt zwischen Aufsetzen und Abheben des Stifts Bilder und verpasste Bilder (Abstand über 1,5 Bildern) mit einem `CADisplayLink` bis 120 Hz, je Modus.
- `Sources/StrokeStore.swift`: „Speichern“ schreibt `[Seite: [Strich]]` nach `Documents/strokes.json`, „Laden“ ersetzt alle Zeichnungen in der gewählten Stufe. „Rückbau prüfen“ vergleicht für die Seite in der Mitte das Original mit dem Rückbau jeder Stufe (`PKDrawing.image(from:scale: 2)`, Anteil Pixel mit Kanaldifferenz > 48, bezogen auf die Seite und auf die Pixel mit Tinte).
- `Tests/StrokeCodecTests.swift`: Hin- und Rückweg auf dem Mac, ohne Gerät.
- `tools/latency.py` und `messung.csv`: Auswertung der Zeitlupenmessung.

## Starten

Voraussetzungen wie für die App: `scripts/fetch-pdfium.sh` (oder `./setup.sh`), xcodegen, Xcode.

```bash
cd spikes/stift
xcodegen generate
xcodebuild test -scheme StrokeCodecTests -destination 'platform=macOS'
open StiftSpike.xcodeproj
```

In Xcode das Schema `StiftSpike` mit einem iPad mit Apple Pencil als Ziel starten (Signierung mit dem eigenen Team). Im Simulator lässt sich die Oberfläche ansehen, aber kein Stift messen; dort öffnet `SIMCTL_CHILD_SPIKE_PDF=<pfad> xcrun simctl launch <gerät> net.staude.amiscara.annotate.spike-stift` ein PDF ohne Dateidialog.

## Messung der Latenz

Gebraucht werden das iPad mit Apple Pencil und ein iPhone mit Zeitlupe (240 Bilder je Sekunde).

1. Versuchs-App starten, ein PDF öffnen, Zoom 1 lassen.
2. iPhone fest über dem iPad, das Raster gut im Bild. Je Modus („Rein“, „Kacheln“) einige zügige, gerade Striche entlang einer Rasterlinie ziehen und filmen.
3. Aus der Mitte jedes Strichs rund 20 Einzelbilder je Modus auswählen. Je Bild in `messung.csv` eintragen:
   - `modus`: `rein` oder `kacheln`
   - `bild`: Nummer des Einzelbilds (nur zur Nachverfolgung)
   - `abstand`: Weg von der Stiftspitze bis zum Ende des gezeichneten Strichs, in Rastereinheiten auf ein Zehntel
   - `schritt`: Weg der Spitze seit dem vorigen Einzelbild, in Rastereinheiten auf ein Zehntel
   Dezimalzahlen mit Punkt schreiben (`2.5`); eine Zeile mit Komma als Dezimalzeichen hat zu viele Felder und wird übersprungen.
4. `python3 tools/latency.py` (oder `tools/latency.py <datei> --fps 240`) gibt je Modus Anzahl, Median und Mittel in ms aus, danach die Mehrlatenz als Differenz der Mediane. Zeilen ohne Zahl oder mit `schritt` 0 werden mit Meldung übersprungen, unter 5 Werten je Modus kommt eine Warnung.

Dazu nach jedem Strich „Bilder n, verpasst m“ in der Leiste ablesen; „Zurücksetzen“ leert Zeichnung und Zähler des aktuellen Modus.

## Rückbau prüfen

1. Im Modus „Kacheln“ auf zwei Seiten zeichnen, mit dem Finger scrollen und bis 4-fach zoomen.
2. Direkt nach dem Zeichnen, noch vor dem Speichern, die Seite in die Mitte holen und „Rückbau prüfen“: Die Leiste zeigt je Stufe die Abweichung des Rückbaus vom gezeichneten Original. Geprüft wird immer gegen die Zeichnung, die gerade zu sehen ist; nach einem „Laden“ ist das schon ein Rückbau.
3. „Speichern“, App beenden und neu starten, dasselbe PDF öffnen, „Laden“ in jeder Stufe: Die Striche erscheinen wieder an ihrer Stelle, die Stufen lassen sich mit dem Auge vergleichen.
