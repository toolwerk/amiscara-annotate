# App für Mac und iPad

`apps/AmiscaraAnnotate` ist eine SwiftUI-App für Mac und iPad mit gemeinsamem Code. Sie öffnet PDFs über den Dateidialog des Systems in Tabs, auf Wunsch zwei nebeneinander oder untereinander, und zeigt sie fortlaufend, als Einzel- oder als Doppelseite, mit freiem Zoom, Kachel für Kachel aus dem Rust-Kern gerendert. Fenster und Tabs kommen nach dem Neustart wieder. Seitenleiste, Bibliothek und Annotieren kommen später.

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
| `App/` | Einstieg, Fenster (`WindowGroup` mit einem gelösten Tab als Wert), die Befehle der Menüs Ablage und Fenster und das Menü „Darstellung“ für das Fenster im Vordergrund |
| `Window/` | `WorkspaceState` mit Tabs und Hälften eines Fensters und ihren Regeln (ohne AppKit und UIKit, getestet), `WindowModel` mit dem Zustand und einem `DocumentModel` je Hälfte |
| `Views/` | `ContentView`: liest den gespeicherten Zustand, Dateidialog, Titel und „Seite x von N · Zoom“, Knöpfe „Teilen“, „Darstellung“ und „Erscheinungsbild“, Fehlermeldungen; `TabStrip` (Tableiste), `PaneSplit` (Hälften mit Kopf und Trennlinie, Leerzustand, „Datei nicht gefunden“); `PageTheme` und `ThemeStore` für das Erscheinungsbild |
| `Document/` | `CoreBridge.swift`, die einzige Datei mit den erzeugten Typen aus `annotate_ffi.swift`; `DocumentOpener` (Öffnen ohne die Typen des Kerns, in der App `CoreSession` über `CoreOpener.swift`, in den Tests eine Attrappe); `DocumentModel` mit dem Zustand einer Hälfte (Dokument, Datei mit Lesezeichen, Ansicht, Zoom, Seite) |
| `TileView/` | Kachelansicht: `ViewSettings`, `TileLayout`, `TileStyle`, `TiledDocumentLayer`, `TileRenderQueue`, `CanvasController`, `DocumentCanvas` |

- **Sitzung:** Eine `AnnotateSession` für die ganze App (`CoreSession.shared`), PDFium wird also einmal geladen. Startet sie nicht, zeigt jede Hälfte den Fehler statt „PDF öffnen“.
- **Öffnen:** `CoreSession.open(url:)` läuft außerhalb des Main Actors und liest die Größen aller Seiten. Den Security-Scoped-Zugriff auf die Datei hält `DocumentModel`, bis ein anderes Dokument kommt oder die Hälfte schließt, weil PDFium beim Rendern nachliest. Scheitert das Öffnen, erscheint eine Meldung (ein PDF mit Passwort: „noch nicht unterstützt“), das bisherige Dokument bleibt. Zeigen zwei Hälften dieselbe Datei, öffnet jede sie für sich.

## Ansicht und Zoom

`ViewSettings` hält je Hälfte Ansicht, Deckblatt und Zoom und wird mit dem Fenster gespeichert; je Dokument gemerkt werden sie mit #15.

- **Ansichten:** fortlaufend (alle Seiten untereinander, gescrollt), Einzelseite und Doppelseite. Einzel- und Doppelseite blättern: eine Seite oder ein Paar füllt das Fenster. Die Doppelseite zeigt mit „Deckblatt einzeln“ (Standard) erst Seite 1 allein, dann 2|3, 4|5 …, ohne 1|2, 3|4 …; eine übrige letzte Seite steht allein.
- **Zoom:** Bildschirmpunkte je PDF-Punkt, 1 = 100 %, von 10 % bis 800 %. `fitWidth` (die breiteste Zeile samt Rand füllt die Breite), `fitPage` (die aktuelle Zeile passt ganz ins Fenster, fortlaufend jede Zeile) und `free` (Geste, Vergrößern und Verkleinern über die Stufen 10, 25, 50, 75, 100, 125, 150, 200, 300, 400, 600, 800 %, Originalgröße = 100 %). Seitenbreite und ganze Seite folgen jeder Größenänderung des Fensters, ein freier Zoom bleibt.
- **Wechsel der Ansicht:** Die Seite bleibt (auch über eine Doppelseite hinweg: Seite 3, Doppelseite 2|3, zurück auf Seite 3), fortlaufend bleibt sie die aktuelle, solange sie zu sehen ist, der Zoom geht auf den Standard der Ansicht (fortlaufend Seitenbreite, Einzel- und Doppelseite ganze Seite). Ein neues Dokument in einer Hälfte behält deren Ansicht, ein neuer Tab übernimmt die der aktiven Hälfte; der Zoom geht ebenso auf den Standard.
- **Menü „Darstellung“** in der Menüleiste (nach den Einträgen der Werkzeugleiste) und als Knopf in der Werkzeugleiste, beides für die aktive Hälfte: Fortlaufend ⌘1, Einzelseite ⌘2, Doppelseite ⌘3, Deckblatt einzeln (nur bei Doppelseite), Vergrößern ⌘+, Verkleinern ⌘−, Originalgröße ⌘0, Seitenbreite, Ganze Seite. Ohne Dokument ist es aus. Die Kürzel hängen nur am Menü der Menüleiste, damit sie nicht doppelt belegt sind.
- **Anzeige:** „Seite x von N · 125 %“ der aktiven Hälfte als Untertitel des Fensters (Mac) bzw. als Zeile unter dem Titel (iPad); geblättert ist es die erste Seite der Zeile.
- **Blättern auf dem Mac:** ← → Bild auf/ab, Leertaste und ⇧Leertaste blättern eine Zeile; dafür nimmt die Scroll-Ansicht nach dem Öffnen den Fokus. Die Scrollgeste scrollt erst in der Seite und blättert erst, wenn in ihrer Richtung kein Platz mehr ist: das Trackpad einmal je Geste ab 40 pt, der Schwung danach zählt nicht; das Mausrad höchstens alle 0,25 s. Rückwärts per senkrechter Scrollgeste landet die Ansicht am unteren Rand der vorigen Zeile, sonst oben. Ein Klick in die Seite oder daneben gibt der Scroll-Ansicht den Fokus zurück. Geteilt nimmt nur die aktive Hälfte den Fokus.
- **Blättern auf dem iPad:** Wischen nach links oder rechts, wenn der Inhalt in die Breite passt, und dieselben Tasten wie auf dem Mac (`UIKeyCommand`).

## Tabs und Fenster

Jedes Fenster hat auf Mac und iPad eine eigene Tableiste, immer sichtbar; die Fenstertabs des Mac sind aus (`NSWindow.allowsAutomaticWindowTabbing = false`). Ein Tab zeigt eine Hälfte oder zwei, nebeneinander oder untereinander. Die Regeln stehen in `WorkspaceState` (ohne AppKit und UIKit, getestet in `WorkspaceStateTests`):

- **Tabs:** Ein Fenster hat immer mindestens einen Tab; ein leerer Tab ist eine Hälfte ohne Datei und zeigt „Kein PDF geöffnet“ mit „PDF öffnen“. Ein neuer Tab (⌘T, „+“) ist leer und steht rechts vom aktiven. Schließen (⌘W, „×“, Kontextmenü) aktiviert beim aktiven Tab den rechten Nachbarn, sonst den linken; der letzte Tab schließt auf dem Mac das Fenster, auf dem iPad bleibt ein leerer Tab. Nächster Tab ⇧⌘], voriger ⇧⌘[, jeweils mit Umlauf. Ziehen ordnet die Tabs eines Fensters um, ein Tab nimmt den Platz des Ziels ein.
- **Öffnen:** „Öffnen…“ (⌘O, Ordner-Knopf) holt eine Datei, die in einer Hälfte des Fensters schon offen ist (gleicher Pfad), mit Tab und Hälfte nach vorn; sonst füllt sie den aktiven Tab, wenn er leer ist, und sonst einen neuen Tab rechts vom aktiven. Der Ordner-Knopf im Kopf einer Hälfte ersetzt deren Datei.
- **Teilen:** Knopf „Teilen“ und Menü „Darstellung“ mit Nebeneinander, Untereinander und Teilung aufheben, ohne Kürzel. Teilen eines Tabs mit Datei legt eine zweite, aktive Hälfte mit derselben Datei, Seite und Ansicht an; ein leerer Tab lässt sich nicht teilen; geteilt wechselt nur die Achse. „Teilung aufheben“ behält die aktive Hälfte, „×“ im Kopf einer Hälfte die andere. Die Trennlinie lässt sich verschieben, die erste Hälfte bekommt 20 bis 80 %.
- **Hälften:** Geteilt hat jede Hälfte einen Kopf mit Name, Seite, Ordner-Knopf und „×“; die aktive trägt einen Strich in der Akzentfarbe. Ein Klick (Mac) oder Tippen (iPad) in eine Hälfte macht sie zur aktiven, auch der Ordner-Knopf. Die Trennlinie hat eine Griff-Fläche von 8 pt zwischen den Hälften. Titel und Untertitel des Fensters, das Erscheinungsbild der Oberfläche und die Menüs „Darstellung“ und „Erscheinungsbild“ folgen der aktiven Hälfte, die Seiten jeder Hälfte haben das Erscheinungsbild ihrer Datei.
- **Tab in neuem Fenster:** Kontextmenü eines Tabs und Menü „Fenster“, ab zwei Tabs. Der Tab geht mit Seiten und Ansichten als Wert von `WindowGroup(for: TabState.self)` an ein neues Fenster (`openWindow(value:)`), das die Dateien über ihre Lesezeichen neu öffnet. Auf dem iPad steht das neue Fenster als eigene Szene, etwa per Split View neben einem anderen (`UIApplicationSupportsMultipleScenes` ist an).
- **Tabwechsel:** Jede Hälfte hat ein eigenes `DocumentModel`, angelegt, wenn ihr Tab das erste Mal vorn ist. Die Kachelansicht entsteht beim Wechsel neu und beginnt an der Seite des Modells (`CanvasController.setDocument(_:settings:page:)`), Ansicht und Zoom bleiben.

**Wiederherstellen:** `ContentView` legt den Zustand des Fensters per `@SceneStorage("workspace")` ab, als JSON mit `version` 1: Tabs, aktiver Tab, je Tab Hälften, Achse, Anteil und aktive Hälfte, je Hälfte Datei, Seite und Ansicht samt Zoom. Die Datei ist ein Lesezeichen (`bookmarkData(options: [])`, angelegt beim Öffnen, solange der Zugriff läuft), dazu Name und Pfad. Lässt sich kein Lesezeichen anlegen, wird die Hälfte nicht gespeichert. Beim Start öffnet nur der aktive Tab seine Dateien (`URL(resolvingBookmarkData:options:bookmarkDataIsStale:)` mit `withoutUI` und `withoutMounting`, damit ein fehlendes Laufwerk das Fenster nicht aufhält; ein veraltetes Lesezeichen wird erneuert), die übrigen beim ersten Anwählen. Lässt sich eine Datei nicht finden oder öffnen, zeigt die Hälfte „Datei nicht gefunden: <Name>“ mit „PDF öffnen“, ist die Datei da, mit dem Grund (etwa kein lesbares PDF); die Datei bleibt für den nächsten Start gemerkt, und „Öffnen…“ mit demselben Pfad öffnet sie in ihrer Hälfte neu. Fehlende, kaputte Daten oder eine andere Version ergeben einen leeren Tab, unbekannte Werte werden begrenzt (aktiver Tab, höchstens zwei Hälften, aktive Hälfte, Anteil, Seite). Der Mac stellt Fenster nach jedem Beenden wieder her, auch wenn „Fenster beim Beenden schließen“ in den Systemeinstellungen an ist (`NSQuitAlwaysKeepsWindows` im Bereich der App); das iPad stellt seine Szenen selbst wieder her.

**Befehle:** Ablage: Neues Fenster ⌘N, Neuer Tab ⌘T, Öffnen… ⌘O, Tab schließen ⌘W, Fenster schließen ⇧⌘W (nur Mac). Fenster: Nächster Tab ⇧⌘], Voriger Tab ⇧⌘[, Tab in neuem Fenster (auf dem Mac vor der Liste der Fenster, auf dem iPad vor dem Anordnen).

## Darstellung

Fünf Erscheinungsbilder (`PageTheme`) bestimmen Oberfläche und Seitenfarben:

| Erscheinungsbild | Oberfläche | Seiten (`TileStyle`) |
|---|---|---|
| Wie System (Standard) | wie das System | in ihren Farben |
| Hell | hell | in ihren Farben |
| Sepia | hell, Hintergrund um die Seiten `#E8DCC2` | warm getönt: Weiß wird `#F4ECD8`, Schwarz `#433422`, Bilder ebenso |
| Dunkel | dunkel | in ihren Farben, also weiß |
| Nacht | dunkel | dunkel mit heller Schrift, Bilder unverändert |

- **Menü „Erscheinungsbild“** in der Werkzeugleiste, neben „Darstellung“: die fünf zur Wahl und „Nur für dieses Dokument“ (für die Datei der aktiven Hälfte, ohne Dokument aus). An legt eine Ausnahme mit dem aktuellen Erscheinungsbild an, aus entfernt sie; die Wahl ändert die Ausnahme, wenn das Dokument eine hat, sonst das globale. Die Oberfläche setzt `preferredColorScheme`.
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

- Ansicht und Zoom gelten je Hälfte, je Dokument gemerkt werden sie mit #15. Horizontal fortlaufend kommt mit #122.
- Gemeinsames Scrollen beider Hälften kommt mit einem eigenen Issue. Tabs lassen sich nicht zwischen Fenstern ziehen, nur über „Tab in neuem Fenster“ lösen. Die Seite kommt nach dem Neustart wieder, die Lage in der Seite nicht.
- Die Lesezeichen haben keinen Security Scope; die Sandbox des Mac App Store (#97) braucht sie mit `withSecurityScope`.
- Die Sitzung ruft die Engine noch direkt auf; den Render-Worker mit Vorrang, echtem Abbruch und Kachel-Cache schließt #113 an. Bis dahin rendert die App eine Kachel, die sie schon einmal hatte, beim Zurückzoomen und Zurückscrollen neu; die Vorschau deckt die Seite so lange ab.
- Kein Passwort-Dialog, keine Bibliothek, kein Annotieren.

## Prüfung

`scripts/check.sh` erzeugt auf dem Mac das Projekt (`xcodegen generate`), führt die Tests der App auf dem Mac aus (`xcodebuild test`, `platform=macOS`) und baut die App für den iPad-Simulator (`generic/platform=iOS Simulator`), beide mit Derived Data in `${CARGO_TARGET_DIR:-target}/xcode`. Die Tests decken Layout, Seitenpaare, Zoomstufen, den Wechsel der Ansicht samt Seite, das Blättern an Anfang und Ende, den Zoom nach einer Geste, Vorschauen, die Ebene der vorigen Skala, die Reihenfolge der Warteschlange, das Vorab-Rendern der Nachbarzeilen, den Wechsel des Stils, das Merken des Erscheinungsbilds, den Start an einer Seite und die Regeln für Tabs und Hälften samt Speichern und kaputten Daten sowie das Öffnen, Wiederherstellen, Teilen, Ersetzen und Lösen in `WindowModel` mit einer Attrappe des Öffnens (`WindowModelTests`) ab. Anzeige, Gesten, Blättern, Tableiste, geteilte Ansicht und das Wiederherstellen nach dem Neustart auf den Geräten prüft das nicht, das bleibt eine Prüfung von Hand.
