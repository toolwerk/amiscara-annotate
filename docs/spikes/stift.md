# Spike Stift: PencilKit über der Kachelansicht

Stand: 21.11.2026. Issue #9 (M1-09). Versuchs-App und Anleitung in [`spikes/stift/`](../../spikes/stift/README.md).

## Ziel

Bevor M3 die Freihand baut (#29), soll feststehen:

1. ob PencilKit als Ebene je sichtbarer Seite über der Kachelansicht mit den Kacheln gemeinsam scrollt und zoomt,
2. ob gespeicherte Punktfolgen über `PKStroke` so zurückgebaut werden, dass die Striche gleich aussehen, und welche Werte dafür gespeichert werden müssen,
3. wie viel Latenz die Ebene über den Kacheln gegenüber einer reinen PencilKit-Fläche kostet. Grenze: höchstens 5 ms mehr.

## Aufbau

Eine Versuchs-App `StiftSpike` für das iPad (iPadOS 18) nutzt die Kachelansicht der App (`TileLayout`, `TiledDocumentLayer`, `TileRenderQueue`, `CoreBridge`) unverändert mit. Sie hat zwei Modi:

- **Rein:** eine bildschirmfüllende `PKCanvasView` auf Weiß.
- **Kacheln:** eine `UIScrollView` mit den Kacheln als Inhalt, Zoom 1 bis 4. Je Seite im Vorlauf (sichtbar plus eine halbe Bildschirmhöhe) eine eigene, durchsichtige `PKCanvasView` mit `drawingPolicy = .pencilOnly` und abgeschaltetem eigenem Scrollen als Unteransicht des gezoomten Inhalts. Die Fläche hat den Rahmen der Seite, Striche enden am Seitenrand. Scrollen und Zoomen der äußeren Ansicht reagieren nur auf den Finger (`allowedTouchTypes = [.direct]`), der Stift zeichnet. Nach dem Zoomen bekommt jede Fläche `contentScaleFactor = Zoom × Bildschirmskala`.

In beiden Modi liegt unter der Zeichenfläche ein Raster mit 10 pt, das Werkzeug ist der Stift von PencilKit in Schwarz mit 3 pt.

Die Zeichnungen hält die App je Seite in Punkten bei Zoom 1. Ändert sich die Breite (Drehen), rechnet sie sie über den Hin- und Rückweg (`encode` in PDF-Punkte, `decode` in der neuen Skala) um. Gespeichert wird je Strich die Tintenart, die Farbe (sRGB), der Zufallswert der Textur und die Entstehungszeit, je Kontrollpunkt Lage, Zeit, Druck, Größe, Azimut, Höhe, Deckkraft und Zweitskala, Lage und Größe in PDF-Punkten. Nur die Maske des Radierers fehlt, der Spike radiert nicht.

Zurückgebaut wird in drei Stufen:

| Stufe | Werte |
|---|---|
| Voll | alle gespeicherten Werte |
| Ohne Neigung | Azimut 0, Höhe π/2 |
| Minimal | Lage, Druck und Zeit wie in `docs/datenkonzept.md` 5.3, dazu eine Breite je Strich (Mittelwert der Größe), Deckkraft und Zweitskala 1 |

## Ergebnis

### Gemeinsames Scrollen und Zoomen

- Gebaut für den iPad-Simulator ohne Warnungen (Swift 6, strikte Nebenläufigkeit). Im Simulator (iPad Pro 11 Zoll, iOS 27.1) mit dem 756-seitigen Testdokument: Kacheln, Raster und Zeichenflächen liegen deckungsgleich auf den Seiten.
- Zeichnen mit dem Stift, Scrollen mit dem Finger und Schärfe der Striche bei 4-fachem Zoom: **offen**, braucht ein iPad mit Apple Pencil (Prüfung von Hand, Anleitung in `spikes/stift/README.md`).

### Rückbau über `PKStroke`

- Hin- und Rückweg in Stufe „Voll“ geben Lage, Größe und Druck synthetischer Striche bei einer Layout-Skala von 1,7 auf 0,01 genau zurück, ebenso Zufallswert und Entstehungszeit; das JSON ist verlustfrei, eine leere Zeichnung bleibt leer (`StrokeCodecTests`, 6 Tests grün auf dem Mac). `PKStrokePoint`, `PKStrokePath(controlPoints:creationDate:)` und `PKStroke(ink:path:)` reichen also, um einen Strich aus einer eigenen Punktfolge zu bauen.
- Abweichung je Stufe an echten Strichen („Rückbau prüfen“ direkt nach dem Zeichnen, gegen das Original, Anteil Pixel mit Kanaldifferenz > 48): **offen**, braucht das iPad.

| Stufe | Abweichung, Anteil der Seite | Abweichung, Anteil der Tinte | sichtbar gleich? |
|---|---|---|---|
| Voll | offen | offen | offen |
| Ohne Neigung | offen | offen | offen |
| Minimal | offen | offen | offen |

### Latenz

Gemessen per Zeitlupe (240 Bilder je Sekunde, rund 20 Einzelbilder je Modus, Auswertung mit `spikes/stift/tools/latency.py`), dazu die verpassten Bilder aus der App.

| Modus | n | Median (ms) | Mittel (ms) | Bilder | verpasst |
|---|---|---|---|---|---|
| Rein | offen | offen | offen | offen | offen |
| Kacheln | offen | offen | offen | offen | offen |
| **Mehrlatenz** | | **offen** | | | |

Gerät und iPadOS: offen.

## Empfehlung für #29

Vorläufig, bis die Messung auf dem iPad vorliegt:

- **Aufbau übernehmen:** je sichtbarer Seite eine eigene `PKCanvasView` im gezoomten Inhalt, nicht eine große Fläche über dem ganzen Dokument. So scrollt und zoomt die Zeichnung mit den Kacheln, ohne Koordinaten nachzuführen, und eine Seite ist die natürliche Einheit für das Speichern.
- **Speichern als Punktfolge in PDF-Punkten** wie im Spike; welche Werte zusätzlich zu Lage, Druck und Zeit nötig sind, entscheidet die Stufe, die auf dem iPad gleich aussieht. Das Datenkonzept kennt bisher keine Strichbreite. Schon die Stufe „Minimal“ braucht eine Breite je Strich, `aa:ink` (oder `aa:style`) wächst also in jedem Fall mindestens darum. Sieht „Minimal“ sichtbar anders aus, kommt die Breite je Punkt dazu (bei „Ohne Neigung“) oder zusätzlich die Neigung (nur „Voll“). Der Nachtrag in `docs/datenkonzept.md` 5.3 folgt mit dem Messergebnis.
- **Liegt die Mehrlatenz über 5 ms**, in dieser Reihenfolge prüfen: während eines Strichs keine Kacheln nachladen oder einsetzen (die Warteschlange pausiert zwischen `canvasViewDidBeginUsingTool` und `canvasViewDidEndUsingTool`), die Zeichenfläche der aktiven Seite über alle anderen Ebenen legen und die Kachelebenen beim Zeichnen nicht neu anordnen, zuletzt eine einzige Zeichenfläche über dem sichtbaren Ausschnitt, die nach dem Strich in die Seite übernommen wird.

## Offene Punkte

- Die Messung auf dem iPad mit Apple Pencil (Latenz, verpasste Bilder, Rückbau je Stufe, Schärfe beim Zoom) steht aus. Danach werden die Tabellen oben gefüllt und die Empfehlung festgezogen.
- Scharfer Zoom der Kacheln kommt mit #10; im Spike werden die Kacheln beim Zoomen nur vergrößert. Die Latenz bei Zoom über 1 ist deshalb nicht aussagekräftig und wird nur bei Zoom 1 gemessen.
- Der Mac (Maus und Trackpad, #29) ist nicht Teil des Spikes.
