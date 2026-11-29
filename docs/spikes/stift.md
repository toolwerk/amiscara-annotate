# Spike Stift: PencilKit über der Kachelansicht

Stand: 22.11.2026. Issue #9 (M1-09). Versuchs-App und Anleitung in [`spikes/stift/`](../../spikes/stift/README.md).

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
| Minimal | Lage, Druck und Zeit wie in `docs/datenkonzept.md` 5.3, dazu Breite und Höhe der Spitze je Strich (Mittelwerte), Deckkraft und Zweitskala 1; Tintenart, Zufallswert und Entstehungszeit bleiben |

## Ergebnis

Gerät: iPad Pro 13 Zoll (M5) mit Apple Pencil, iPadOS 27.0.1, Versuchs-App als Release-Build.

### Gemeinsames Scrollen und Zoomen

- Gebaut für das iPad und den iPad-Simulator ohne Warnungen (Swift 6, strikte Nebenläufigkeit).
- Auf dem iPad: Mit dem Stift gezeichnet, mit dem Finger gescrollt und gezoomt. Die Striche bleiben an ihrer Stelle auf der Seite und sind nach dem Zoomen scharf.

### Rückbau über `PKStroke`

- Hin- und Rückweg in Stufe „Voll“ geben Lage, Größe und Druck synthetischer Striche bei einer Layout-Skala von 1,7 auf 0,01 genau zurück, ebenso Zufallswert und Entstehungszeit. „Ohne Neigung“ behält Größe und Druck und setzt Azimut 0 und Höhe π/2, „Minimal“ zusätzlich eine Größe je Strich. Das JSON ist verlustfrei, eine leere Zeichnung bleibt leer (`StrokeCodecTests`, grün auf dem Mac). `PKStrokePoint`, `PKStrokePath(controlPoints:creationDate:)` und `PKStroke(ink:path:)` reichen also, um einen Strich aus einer eigenen Punktfolge zu bauen.
- Auf dem iPad: Striche gespeichert und in jeder Stufe wieder geladen. **Keine Stufe sah nach dem Laden sichtbar anders aus**, auch „Minimal“ nicht. Weil „Laden“ die gezeichnete Fassung ersetzt, ist das ein Vergleich mit dem Gedächtnis und zwischen den Stufen, kein Bild-gegen-Bild-Vergleich; die Prozentwerte aus „Rückbau prüfen“, die das zeigen würden, wurden nicht festgehalten. Gezeichnet wurde nur mit dem Stift (`.pen`, 3 pt, rund). „Minimal“ nutzt zwei Werte je Strich (mittlere Breite und Höhe der Spitze) und behält Tintenart, Zufallswert und Entstehungszeit. Dass bei der runden Spitze Breite und Höhe gleich sind und Zufallswert und Entstehungszeit beim Stift ohne Textur keine Wirkung haben, ist eine Annahme, nicht gemessen.

### Bildtakt und Latenz

Gezählt hat die App zwischen Aufsetzen und Abheben des Stifts Bilder und verpasste Bilder (Display-Link bis 120 Hz, verpasst bei einem Abstand über 1,5 Bildern), je Lauf nach „Zurücksetzen“, alle Läufe bei Zoom 1:

| Modus | Bilder je Lauf | verpasst je Lauf | Bilder gesamt | verpasst gesamt | Anteil |
|---|---|---|---|---|---|
| Rein | 966 / 564 / 2332 | 17 / 15 / 60 | 3862 | 92 | **2,4 %** |
| Kacheln | 3168 / 77 / 19 / 436 | 33 / 7 / 1 / 11 | 3700 | 52 | **1,4 %** |

- Über alle Bilder zusammengerechnet verpassen die Kacheln weniger (1,4 % gegen 2,4 %), dieser Wert hängt aber zu 86 % am längsten Kachel-Lauf. Je Lauf gemittelt liegen die Kacheln höher (Mittel 4,5 % gegen 2,4 %, Median 3,9 % gegen 2,6 %), und sie streuen stärker: Rein 1,8 / 2,7 / 2,6 %, Kacheln 1,0 / 9,1 / 5,3 / 2,5 %. Nur der längste Kachel-Lauf (3168 Bilder, 1,0 %) liegt deutlich unter den Rein-Läufen, die beiden sehr kurzen (77 und 19 Bilder) liegen darüber, der mittlere (436 Bilder, 2,5 %) gleichauf. Ein klarer Vor- oder Nachteil der Kachelansicht lässt sich aus diesen Läufen nicht ablesen, eine Ursache für die verpassten Bilder lässt sich aus drei bzw. vier Läufen aber nicht ableiten. Der Display-Link misst Aussetzer auf dem Main Thread, nicht das Zeichnen von PencilKit.
- Die Zählung lief mit einem Build vom Stand vor `FrameGap` (Commit f58e138), also noch mit der ersten Fassung des Zählers, die eine Lücke über mehrere Bilder als ein verpasstes Bild zählte. Die Zahlen liegen in beiden Modi also höchstens zu niedrig (exakt, solange keine Lücke länger als 2,5 Bilder war). Wie stark, hängt von der Länge der Hänger ab: Verursachten die Kacheln wenige, aber lange Hänger, wären sie stärker unterzählt, und der Vergleich könnte kippen. Der Zähler zählt inzwischen jedes ausgefallene Bild (`FrameGap`); ein Nachlauf je Modus damit macht den Vergleich belastbar.
- **Die Latenz in Millisekunden ist nicht gemessen.** Abweichend vom Plan (Zeitlupe mit 240 Bildern je Sekunde) wurde auf das Video verzichtet. Verpasste Bilder ersetzen die Latenz nicht: Eine zusätzliche Ebene kann ein Bild Verzögerung kosten, ohne dass ein Bild ausfällt. Ob die Mehrlatenz bei höchstens 5 ms liegt, ist damit offen. Entschieden ist: Der Spike verzichtet auf die Messung, der Bericht nennt unten den Ausweg, und die Messung ist als Erledigt-Punkt an #29 übergeben, wo sie an der echten Freihand stattfindet. Messvorlage und Auswertung (`spikes/stift/tools/latency.py`, Anleitung in `spikes/stift/README.md`) liegen bereit.

## Empfehlung für #29

- **Aufbau übernehmen:** je sichtbarer Seite eine eigene `PKCanvasView` im gezoomten Inhalt, nicht eine große Fläche über dem ganzen Dokument. So scrollt und zoomt die Zeichnung mit den Kacheln, ohne Koordinaten nachzuführen, und eine Seite ist die natürliche Einheit für das Speichern. Scrollen und Zoomen nur mit dem Finger, `drawingPolicy = .pencilOnly`, nach dem Zoomen `contentScaleFactor` der Zeichenflächen nachziehen.
- **Speichern als Punktfolge in PDF-Punkten mit Lage, Druck und Zeit und einer Breite je Strich.** Das reicht für den runden Stift, die Stufe „Minimal“ sieht gleich aus. `docs/datenkonzept.md` 5.3 ist um die Breite ergänzt. Für Marker und Füller ist das nicht geprüft: Beim Füller hängt die Breite von Neigung und Richtung ab, #29 prüft beim Bau der Werkzeuge, ob dafür Neigung, Breite je Punkt oder (beim Marker) Deckkraft je Punkt dazukommen. Dass für den Stift genau eine Breite ohne Zufallswert reicht, ist aus dem Spike abgeleitet, aber in genau dieser Form nicht gezeichnet worden; #29 bestätigt es beim Rückbau.
- **Ausweg, falls #29 mehr als 5 ms Mehrlatenz misst**, in dieser Reihenfolge prüfen: während eines Strichs keine Kacheln nachladen oder einsetzen (die Warteschlange pausiert zwischen `canvasViewDidBeginUsingTool` und `canvasViewDidEndUsingTool`), die Zeichenfläche der aktiven Seite über alle anderen Ebenen legen und die Kachelebenen beim Zeichnen nicht neu anordnen, zuletzt eine einzige Zeichenfläche über dem sichtbaren Ausschnitt, die nach dem Strich in die Seite übernommen wird.

## Offene Punkte

- Die Latenz in Millisekunden ist nicht gemessen (siehe oben); die Messung ist Erledigt-Punkt von #29. Ein Nachlauf der Bildzähler mit `FrameGap` je Modus macht den Vergleich der verpassten Bilder belastbar.
- Marker und Füller sind nicht geprüft, das Format für sie ist Erledigt-Punkt von #29.
- Scharfer Zoom der Kacheln kommt mit #10; im Spike werden die Kacheln beim Zoomen nur vergrößert.
- Der Mac (Maus und Trackpad, #29) ist nicht Teil des Spikes.

## Nachtrag zu #29

Stand: 24.11.2026. Die Freihand der App übernimmt den Aufbau der Empfehlung: je Seite im Vorlauf eine eigene `PKCanvasView` im gezoomten Inhalt, nur für den Stift, Scrollen und Zoomen mit dem Finger, `contentScaleFactor` nach dem Zoom (`apps/AmiscaraAnnotate/AmiscaraAnnotate/TileView/InkCapture.swift`, `docs/app.md`, Abschnitt „Freihand“). Die Fläche nimmt nur den laufenden Strich auf; gespeicherte Striche malt die App auf Mac und iPad gleich als Bild aus den gespeicherten Punkten. Der erste Schritt des Auswegs ist schon eingebaut: Zwischen `canvasViewDidBeginUsingTool` und `canvasViewDidEndUsingTool` pausiert die Warteschlange der Kacheln.

- **Format:** Ein Versuch auf dem Mac mit `PKDrawing.image` zeigt, was PencilKit beim Malen eines gespeicherten Strichs nutzt: Lage und Größe der Spitze je Punkt, beim Marker und beim Füller auch die Neigung, beim Marker dazu die Deckkraft je Punkt. Kraft, Zeit, Zufallswert und Zweitskala ändern das Bild nicht. Eine Breite je Strich als Mittelwert ändert das Bild deutlich, sobald die Größe der Spitze im Strich wechselt (rund die Hälfte der Pixel mit Tinte), anders als die Stufe „Minimal“ es auf dem iPad nahelegte. Gespeichert wird deshalb je Strich die größte Breite und je Punkt als Druck ihr Anteil daran; Marker und Füller speichern die Neigung, der Stift nicht. Die Deckkraft je Punkt setzt die App auf 1. Das Format steht in `docs/datenkonzept.md` 5.3, der Bildvergleich in `InkCodecTests`.
- **Latenz:** Gemessen wird jetzt die App gegen die reine Zeichenfläche dieser Versuchs-App, nach `spikes/stift/README.md`; die Versuchs-App hat dafür ihren Modus „Kacheln“ abgegeben und hängt nicht mehr am Kern. Die Messung ist eine Prüfung von Hand im Sammel-Issue von #29; liegt die Mehrlatenz über 5 ms, setzt ein Folge-Issue die weiteren Schritte des Auswegs um.
- **Offen:** Ob PencilKit beim Marker auf dem iPad die Größe, die Neigung oder die Deckkraft je Punkt anders aufnimmt als im synthetischen Versuch, zeigt sich nur auf dem Gerät: Weicht der gespeicherte Strich nach dem Abheben sichtbar vom gezeichneten ab, fehlt ein Wert im Format. Das prüft das Sammel-Issue von #29.

## Nachtrag zu #212

Stand: 29.11.2026. Die Breite in `aa:ink` ist die sichtbare Linienbreite, nicht mehr die Größe der Spitze (Datenkonzept 5.3). PencilKit malt eine Spitze der Größe s beim Stift genau 2s - 4 Punkte breit, beim Füller an der breiten Seite ebenso, beim Marker gut ein Viertel breiter als s; `InkCodec` rechnet beim Malen und Aufnehmen um. Weil beide Richtungen zueinander passen, malt der gespeicherte Strich dieselben Spitzen wie der laufende, der Übergang nach dem Abheben bleibt ohne Sprung. Das Werkzeug der Zeichenfläche bekommt eine Breite, mit der der laufende Strich die gewählte Breite hat; gemessen ist das im Simulator mit dem Finger ohne Druck, mit dem Pencil prüft es das Sammel-Issue zu #212.
