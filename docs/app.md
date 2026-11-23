# App für Mac und iPad

`apps/AmiscaraAnnotate` ist eine SwiftUI-App für Mac und iPad mit gemeinsamem Code. Sie öffnet ein PDF über den Dateidialog des Systems und zeigt es fortlaufend, als Einzel- oder als Doppelseite, mit freiem Zoom, Kachel für Kachel aus dem Rust-Kern gerendert. Seitenleiste, Bibliothek, Tabs und Annotieren kommen später.

## Projekt

- Das Xcode-Projekt entsteht aus `apps/AmiscaraAnnotate/project.yml` mit xcodegen (`brew install xcodegen`), das `.xcodeproj` ist nicht eingecheckt. Nach jeder Änderung an `project.yml` und nach neuen Dateien: `xcodegen generate` im App-Ordner. Fehlt `Generated/AnnotateFFI.xcframework`, baut `xcodegen` den Kern dabei einmal mit `scripts/build-ffi.sh debug`.
- Ziel `AmiscaraAnnotate` für macOS 15 und iPadOS 18, Bundle-ID `net.staude.amiscara.annotate`, Version `0.1.0`. Auf iOS nur das iPad (`TARGETED_DEVICE_FAMILY 2`), das iPhone folgt mit V1.6.
- Das Aggregat-Ziel `AnnotateFFI` baut vor der App den Kern mit `scripts/build-ffi.sh` (`release` bei der Konfiguration `Release`, sonst `debug`). Fehlt `vendor/pdfium.xcframework`, bricht es mit dem Hinweis auf `scripts/fetch-pdfium.sh` ab.
- Die App linkt `Generated/AnnotateFFI.xcframework` statisch und bettet `vendor/pdfium.xcframework` ein, ohne es zu linken: Der Kern lädt PDFium zur Laufzeit aus `Frameworks/pdfium.framework/pdfium`. Xcode signiert das eingebettete Framework mit der Identität der App, sonst lädt die gehärtete Laufzeit des Mac es nicht.
- Mac: gehärtete Laufzeit, ohne Sandbox (Download-Version mit Developer ID, Entitlements in `AmiscaraAnnotate-macOS.entitlements`). Die Sandbox kommt mit dem Mac App Store in V1.6.
- Texte stehen in `Localizable.xcstrings`, Ausgangssprache Deutsch.

App starten: `./setup.sh` (oder `scripts/fetch-pdfium.sh`), dann `cd apps/AmiscaraAnnotate && xcodegen generate`, `AmiscaraAnnotate.xcodeproj` in Xcode öffnen und das Schema `AmiscaraAnnotate` mit dem Ziel „My Mac“ oder einem iPad-Simulator starten.

## Aufbau

| Ordner | Inhalt |
|---|---|
| `App/` | Einstieg, Fenster, der Befehl „Öffnen…“ (⌘O) und das Menü „Darstellung“ für das Fenster im Vordergrund |
| `Views/` | `ContentView`: Leerzustand mit „PDF öffnen“, Dateidialog, Titel und „Seite x von N · Zoom“, Knöpfe „Darstellung“ und „Erscheinungsbild“, Fehlermeldungen; `PageTheme` und `ThemeStore` für das Erscheinungsbild |
| `Document/` | `CoreBridge.swift`, die einzige Datei mit den erzeugten Typen aus `annotate_ffi.swift`, mit `CoreReadingStore` für die Lesestellen; `DocumentModel` mit dem Zustand eines Fensters (Dokument, Ansicht, Zoom, Seite, Lesestelle) |
| `TileView/` | Kachelansicht: `ViewSettings`, `ReadingPlace`, `TileLayout`, `TileStyle`, `TiledDocumentLayer`, `TileRenderQueue`, `CanvasController`, `DocumentCanvas` |

- **Sitzung:** Eine `AnnotateSession` für die ganze App (`CoreSession.shared`), PDFium wird also einmal geladen. Startet sie nicht, zeigt jedes Fenster den Fehler statt „PDF öffnen“.
- **Öffnen:** `CoreSession.open(url:)` läuft außerhalb des Main Actors und liest die Größen aller Seiten. Den Security-Scoped-Zugriff auf die Datei hält `DocumentModel`, bis ein anderes Dokument kommt oder das Fenster schließt, weil PDFium beim Rendern nachliest. Scheitert das Öffnen, erscheint eine Meldung (ein PDF mit Passwort: „noch nicht unterstützt“), das bisherige Dokument bleibt.

## Ansicht und Zoom

`ViewSettings` hält Ansicht, Deckblatt und Zoom eines Fensters; mit der Lesestelle werden sie je Dokument gemerkt (unten).

- **Ansichten:** fortlaufend (alle Seiten untereinander, gescrollt), Einzelseite und Doppelseite. Einzel- und Doppelseite blättern: eine Seite oder ein Paar füllt das Fenster. Die Doppelseite zeigt mit „Deckblatt einzeln“ (Standard) erst Seite 1 allein, dann 2|3, 4|5 …, ohne 1|2, 3|4 …; eine übrige letzte Seite steht allein.
- **Zoom:** Bildschirmpunkte je PDF-Punkt, 1 = 100 %, von 10 % bis 800 %. `fitWidth` (die breiteste Zeile samt Rand füllt die Breite), `fitPage` (die aktuelle Zeile passt ganz ins Fenster, fortlaufend jede Zeile) und `free` (Geste, Vergrößern und Verkleinern über die Stufen 10, 25, 50, 75, 100, 125, 150, 200, 300, 400, 600, 800 %, Originalgröße = 100 %). Seitenbreite und ganze Seite folgen jeder Größenänderung des Fensters, ein freier Zoom bleibt.
- **Wechsel der Ansicht:** Die Seite bleibt (auch über eine Doppelseite hinweg: Seite 3, Doppelseite 2|3, zurück auf Seite 3), fortlaufend bleibt sie die aktuelle, solange sie zu sehen ist, der Zoom geht auf den Standard der Ansicht (fortlaufend Seitenbreite, Einzel- und Doppelseite ganze Seite). Ein neues Dokument ohne gemerkte Lesestelle behält die Ansicht und setzt den Zoom ebenso zurück, mit Lesestelle gelten deren Ansicht und Zoom.
- **Menü „Darstellung“** in der Menüleiste (nach den Einträgen der Werkzeugleiste) und als Knopf in der Werkzeugleiste: Fortlaufend ⌘1, Einzelseite ⌘2, Doppelseite ⌘3, Deckblatt einzeln (nur bei Doppelseite), Vergrößern ⌘+, Verkleinern ⌘−, Originalgröße ⌘0, Seitenbreite, Ganze Seite. Ohne Dokument ist es aus. Die Kürzel hängen nur am Menü der Menüleiste, damit sie nicht doppelt belegt sind.
- **Anzeige:** „Seite x von N · 125 %“ als Untertitel des Fensters (Mac) bzw. als Zeile unter dem Titel (iPad); geblättert ist es die erste Seite der Zeile.
- **Blättern auf dem Mac:** ← → Bild auf/ab, Leertaste und ⇧Leertaste blättern eine Zeile; dafür nimmt die Scroll-Ansicht nach dem Öffnen den Fokus. Die Scrollgeste scrollt erst in der Seite und blättert erst, wenn in ihrer Richtung kein Platz mehr ist: das Trackpad einmal je Geste ab 40 pt, der Schwung danach zählt nicht; das Mausrad höchstens alle 0,25 s. Rückwärts per senkrechter Scrollgeste landet die Ansicht am unteren Rand der vorigen Zeile, sonst oben. Ein Klick in die Seite oder daneben gibt der Scroll-Ansicht den Fokus zurück.
- **Blättern auf dem iPad:** Wischen nach links oder rechts, wenn der Inhalt in die Breite passt, und dieselben Tasten wie auf dem Mac (`UIKeyCommand`).

### Lesestelle

Jedes Dokument öffnet dort, wo zuletzt gelesen wurde: gleiche Seite, gleiche Stelle in der Seite, gleiche Ansicht samt Deckblatt und gleicher Zoom. Ohne gemerkte Stelle öffnet es wie bisher auf Seite 1, mit der Ansicht des Fensters und deren Standardzoom.

- **Ablage:** `annotate_core::ReadingStore` liest und schreibt `reading.json` im Datenordner der App (Mac `~/Library/Application Support/net.staude.amiscara.annotate/`, iPad `Application Support` im Container; `docs/datenkonzept.md`, Abschnitte 2 und 10), in der App über `CoreReadingStore.shared`. Die Datei wird einmal gelesen, das Lesen danach kommt aus dem Speicher; geschrieben wird über eine temporäre Datei, die umbenannt wird, nacheinander auf einer eigenen Warteschlange außerhalb des Main Actors. Fehler stehen nur im Log (Kategorie `reading`). Das Lesen beim Öffnen wartet auf vorher angestoßenes Speichern. Eine fehlende oder kaputte Datei gibt eine leere Ablage, die das nächste Speichern überschreibt; eine Datei mit neuerer Version oder eine, die da ist, sich aber nicht lesen lässt, bleibt unberührt.
- **Schlüssel:** der Pfad der Datei (`DocumentModel.filePath`), wie beim Erscheinungsbild „Nur für dieses Dokument“; nach Umbenennen oder Verschieben beginnt das Dokument wieder auf Seite 1. Mit der Dokument-Kennung aus #25 zieht die Lesestelle dorthin um, der Abgleich über Geräte folgt mit #40.
- **Stelle:** die Seite an der Oberkante des Ausschnitts (geblättert die erste der Zeile) und die Oberkante in ihr in Höhen der Seite (0 bis 1). `CanvasController` meldet sie über `onPositionChange` bei neuer Seite oder einer Änderung ab 0,005; `DocumentModel` speichert sie samt `settings` eine Sekunde nach der letzten Meldung oder Änderung der Ansicht, sofort beim Öffnen eines anderen Dokuments, beim Schließen des Fensters wenn die Szene nicht mehr aktiv ist (`scenePhase`) und auf dem Mac beim Beenden (`willTerminateNotification`); in den beiden letzten Fällen wartet die App, bis die Datei geschrieben ist.
- **Öffnen:** `DocumentModel.open` holt die Stelle, klemmt sie mit `ReadingPlace.clamped(pageCount:)` (weniger Seiten als gemerkt: die letzte; ein freier Zoom in den Grenzen) und gibt sie als `start` an die Kachelansicht. `CanvasController.setDocument(_:settings:start:)` baut die Zeile der Seite, `DocumentCanvas` scrollt mit `CanvasAnchor.position` dorthin (Mac in Punkten der Clip-View, iPad mal Zoom unter den Leisten, beide auf das Dokument begrenzt). Hat die Scroll-Ansicht noch keine Größe, wendet der erste `refresh` mit Größe die Stelle an; bis dahin meldet die Kachelansicht keine Stelle. Ein Wechsel der Ansicht oder Blättern vorher verwirft sie.
- **Zeit:** Das Log `reading` zeigt „Lesestelle nach N ms“ vom Beginn des Öffnens bis zur ersten gemeldeten Stelle, also bis die Seite an der Lesestelle steht.

## Darstellung

Fünf Erscheinungsbilder (`PageTheme`) bestimmen Oberfläche und Seitenfarben:

| Erscheinungsbild | Oberfläche | Seiten (`TileStyle`) |
|---|---|---|
| Wie System (Standard) | wie das System | in ihren Farben |
| Hell | hell | in ihren Farben |
| Sepia | hell, Hintergrund um die Seiten `#E8DCC2` | warm getönt: Weiß wird `#F4ECD8`, Schwarz `#433422`, Bilder ebenso |
| Dunkel | dunkel | in ihren Farben, also weiß |
| Nacht | dunkel | dunkel mit heller Schrift, Bilder unverändert |

- **Menü „Erscheinungsbild“** in der Werkzeugleiste, neben „Darstellung“: die fünf zur Wahl und „Nur für dieses Dokument“ (ohne Dokument aus). An legt eine Ausnahme mit dem aktuellen Erscheinungsbild an, aus entfernt sie; die Wahl ändert die Ausnahme, wenn das Dokument eine hat, sonst das globale. Die Oberfläche setzt `preferredColorScheme`.
- **Merken:** `ThemeStore` legt das globale Erscheinungsbild (`pageTheme`) und die Ausnahmen (`pageThemeByDocument`, Pfad der Datei auf den Namen) in `UserDefaults`, bis sie mit den Einstellungen der App (#50) umziehen. Die Ausnahme hängt am Pfad der Datei (`DocumentModel.filePath`): nach Umbenennen oder Verschieben gilt wieder das globale. Unbekannte Werte fallen weg.
- **Farben im Kern:** Die Seiten färbt `annotate_core::style` beim Rendern jeder Kachel ein (`render_tile_styled`), nicht ein Filter der Ebenen, den es auf dem iPad nicht gibt. Nacht kehrt die Helligkeit um und behält den Farbton (je Kanal `c + 255 − max − min`, dann in 30 bis 225 gestaucht: Weiß wird `#1E1E1E`, Schwarz `#E1E1E1`, Rot bleibt rot). Bildflächen der Seite (`image_rects` der Engine, je Seite einmal geholt und gemerkt) bleiben unverändert, damit Fotos nicht wie Negative aussehen; ein Bild ab 80 % der Seitenfläche gilt als Scan und wird mit umgekehrt, sonst bliebe er hell.
- **Umschalten:** `CanvasController.setStyle` gibt den Stil an `TiledDocumentLayer.setStyle`, ohne das Dokument neu zu öffnen. Die Generation steigt, die Vorschauen werden neu angefordert, die vorhandenen Kacheln wandern wie bei neuem Zoom in die Ebene der vorigen Skala und bleiben dort, bis die neuen die Seite abdecken; die alte Vorschau bleibt an der Seite, bis die neue kommt; scheitert die neue, fällt die alte weg und die Seite zeigt ihr Papier. Der Grund der Seiten hat die Farbe des Papiers im Stil. Lesestelle und Zoom bleiben.

## Kacheln

`TileLayout` (ohne AppKit und UIKit, getestet in `Tests/AmiscaraAnnotateTests`) rechnet in PDF-Punkten, den Zoom übernimmt die Scroll-Ansicht:

- `spreads(pageCount:mode:coverAlone:)` liefert die Zeilen einer Ansicht. `init(pageSizes:spreads:)` legt sie untereinander, Rand und Abstand 16 pt; die Seiten einer Zeile stehen nebeneinander und vertikal zentriert, jede Zeile zentriert in der Breite der breitesten Zeile plus Rand (`contentSize`). Fortlaufend stehen alle Zeilen im Layout, geblättert nur die aktuelle.
- `renderScale(zoom:displayScale:)` = Zoom mal Bildschirmskala, auf Tausendstel gerundet und höchstens 64 (Grenze des Kerns). Eine Seite hat `round(pt * renderScale)` Pixel und zerfällt in Kacheln von 512 Pixeln, am rechten und unteren Rand kleiner; der Rahmen einer Kachel in Punkten der Seite ist ihr Pixelausschnitt durch `renderScale`. Für den Ausschnitt rechnet `TileLayout` nur die berührten Zeilen und Spalten einer Seite aus.
- `previewScale(pageSize:)`: Die Vorschau einer Seite hat an der längeren Kante höchstens 512 Pixel.
- `fitWidthZoom(viewport:)` und `fitPageZoom(viewport:)` rechnen die beiden Zoomstufen aus, in den Grenzen des Zooms. `CanvasController` rechnet die Seitenbreite immer über alle Zeilen (die breiteste, sonst wäre das Deckblatt doppelt so groß wie die Doppelseiten), die ganze Seite geblättert für die aktuelle Zeile und fortlaufend über alle Zeilen (die breiteste und die höchste, sonst pumpt der Zoom beim Scrollen über verschieden große Seiten). Haben Nachbarzeilen beim Blättern mit ganzer Seite ein anderes Format, rendern ihre vorab gerenderten Kacheln in der Skala der aktuellen Zeile; nach dem Blättern zeigt die Seite sie vergrößert und wird 0,3 s später scharf.
- Ein unbrauchbares Seitenmaß aus dem Kern (nicht endlich, 0 oder negativ) macht `CoreBridge` zu 1 pt, die Seite bleibt dann weiß; gültige Maße bleiben unverändert, weil der Kern mit dem echten Maß rendert.
- `wantedTiles(visible:renderScale:)`: alle Kacheln im sichtbaren Rechteck und eine halbe Fensterhöhe darüber und darunter, die nächsten zur Mitte zuerst.
- `currentPage(visible:)`: die erste Seite der Zeile unter der Mitte des Ausschnitts, sonst der nächsten Zeile (binäre Suche über die Zeilen).

`TiledDocumentLayer` hält die Ebenen, alles ohne implizite Animation. Je Seite gibt es einen `CALayer` in PDF-Punkten in der Farbe des Papiers (Abschnitt „Darstellung“) mit `masksToBounds`, darin von unten nach oben:

1. **Vorschau:** ein Bild der ganzen Seite (höchstens 512 Pixel), das sofort steht, bis die scharfen Kacheln da sind. Die letzten 40 bleiben im Speicher (etwa 30 MB), unabhängig vom Zoom; ein neues Dokument leert sie. Eine gescheiterte Vorschau lässt die Seite in der Farbe ihres Papiers, steht im Log und wird nicht wiederholt.
2. **Kacheln der vorigen Skala** (`stale`): Wechselt die Render-Skala, wandern die vorhandenen Kacheln jeder Seite hierher (hat eine Seite noch keine neuen, bleibt die alte Ebene; gibt es die alte Ebene noch, weil die neuen sie noch nicht abgedeckt hatten, bleibt die, die mehr Fläche deckt). Sie fallen weg, sobald alle gewünschten Kacheln der Seite in der neuen Skala da sind oder die Seite geht. So blitzt beim Zoomen nichts weiß auf.
3. **Kacheln** der aktuellen Skala, je fertiger Kachel eine Unterebene mit dem Bild als `contents`.

`update(layout:displayScale:zoom:visible:prefetch:liveZoom:)` nimmt Layout, Zoom und Ausschnitt. Weicht die Render-Skala des Zooms von der der Kacheln ab, wird nichts angefordert, solange die Geste läuft (`liveZoom`); sonst wechselt die Skala 0,3 s nach der letzten Änderung des Zooms (`rescaleDelay`, Scrollen schiebt das nicht auf), nach dem Ende der Geste sofort (`zoomSettled()`), bei neuer Bildschirmskala und vor der ersten Kachel ebenfalls sofort. Ein Wechsel hebt die Generation; Kacheln einer alten Generation werden verworfen. Zurück auf die Skala der Kacheln vor Ablauf der Pause rendert nichts neu.

Reihenfolge der Warteschlange: Vorschauen der sichtbaren Seiten, sichtbare Kacheln (die Mitte zuerst), Vorschauen im Vorlauf (eine Fensterhöhe und mindestens zwei Seiten je Richtung) und der Nachbarzeilen, Kacheln im Vorlauf, zuletzt Kacheln der Nachbarzeilen (`prefetch`, ein Fenster groß am oberen Rand der Seite, in der aktuellen Skala). Die Seitenebenen der Nachbarzeilen hängen nicht im Dokument und werden beim Blättern eingehängt, ihre Kacheln sind dann schon da. Seiten außerhalb von Vorlauf und Nachbarzeilen fallen weg.

`DocumentCanvas` bettet das in SwiftUI ein. `CanvasController` (ohne AppKit und UIKit, getestet) hält Einstellungen, aktuelle Zeile und Layout, blättert (`flip(by:)`), rechnet den Zoom der Einstellung für das Fenster aus und meldet Seite und Zoom an `DocumentModel`. Nach einer Zoom-Geste gilt deren Zoom sofort; bis das Modell ihn gemeldet hat, überschreiben dessen alte Einstellungen ihn nicht, ein neuer Befehl oder eine andere Ansicht schon.

- **Mac:** `NSScrollView` mit `allowsMagnification` (Grenzen des Zooms), beiden Scrollern und einer Clip-View, die kleineren Inhalt zentriert; Ausschnitt aus `documentVisibleRect`, Bildschirmskala aus `backingScaleFactor`. `willStartLiveMagnify` und `didEndLiveMagnify` begrenzen die Geste; danach gilt ihr Zoom als frei, ebenso ein Zoom ohne Live-Geste (Doppeltippen mit zwei Fingern). Befehle zoomen per `setMagnification(_:centeredAt:)` um die Mitte des Ausschnitts.
- **iPad:** `UIScrollView` mit der Leinwand als `viewForZooming`, deren `bounds` die PDF-Punkte sind; `contentInset` zentriert kleineren Inhalt, der Ausschnitt ist `bounds` umgerechnet in die Leinwand, die Skala `displayScale`. `scrollViewWillBeginZooming` und `scrollViewDidEndZooming` begrenzen die Geste wie auf dem Mac.

## Warteschlange

`TileRenderQueue` ruft den Kern für genau eine Kachel zur Zeit auf. Auf dem Main Actor nimmt sie die erste noch gewünschte Kachel ohne Bild, rendert sie außerhalb und setzt das Bild nur, wenn Generation und Wunsch noch stimmen. Was beim Blättern aus dem Bild läuft, wird so gar nicht erst angefordert; eine laufende Kachel rendert aber zu Ende. Scheitert eine Kachel, bleibt sie weiß, der Fehler steht im Log (Subsystem `net.staude.amiscara.annotate`, Kategorie `tiles`), und in dieser Generation gibt es keinen neuen Versuch.

## Grenzen

- Die Lesestelle hängt am Pfad der Datei und bleibt auf diesem Gerät (#25, #40). Horizontal fortlaufend kommt mit #122.
- Die Sitzung ruft die Engine noch direkt auf; den Render-Worker mit Vorrang, echtem Abbruch und Kachel-Cache schließt #113 an. Bis dahin rendert die App eine Kachel, die sie schon einmal hatte, beim Zurückzoomen und Zurückscrollen neu; die Vorschau deckt die Seite so lange ab.
- Kein Passwort-Dialog, keine Bibliothek, kein Annotieren.

## Prüfung

`scripts/check.sh` erzeugt auf dem Mac das Projekt (`xcodegen generate`), führt die Tests der App auf dem Mac aus (`xcodebuild test`, `platform=macOS`) und baut die App für den iPad-Simulator (`generic/platform=iOS Simulator`), beide mit Derived Data in `${CARGO_TARGET_DIR:-target}/xcode`. Die Tests decken Layout, Seitenpaare, Zoomstufen, den Wechsel der Ansicht samt Seite, das Blättern an Anfang und Ende, den Zoom nach einer Geste, Vorschauen, die Ebene der vorigen Skala, die Reihenfolge der Warteschlange, das Vorab-Rendern der Nachbarzeilen, den Wechsel des Stils, das Merken des Erscheinungsbilds und Start und Meldung der Lesestelle samt `ReadingPlace.clamped` ab; die Ablage der Lesestellen testet `annotate-core`, den Weg über die Swift-Anbindung `scripts/ffi-smoke.sh`. Anzeige, Gesten und Blättern auf den Geräten prüft das nicht, das bleibt eine Prüfung von Hand.
