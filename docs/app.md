# App für Mac und iPad

`apps/AmiscaraAnnotate` ist eine SwiftUI-App für Mac und iPad mit gemeinsamem Code. Sie öffnet ein PDF über den Dateidialog des Systems und zeigt alle Seiten untereinander, Kachel für Kachel aus dem Rust-Kern gerendert. Zoom, Seitenleiste, Bibliothek, Tabs und Annotieren kommen später.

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
| `App/` | Einstieg, Fenster und der Befehl „Öffnen…“ (⌘O) für das Fenster im Vordergrund |
| `Views/` | `ContentView`: Leerzustand mit „PDF öffnen“, Dateidialog, Titel und „Seite x von N“, Fehlermeldungen |
| `Document/` | `CoreBridge.swift`, die einzige Datei mit den erzeugten Typen aus `annotate_ffi.swift`; `DocumentModel` mit dem Zustand eines Fensters |
| `TileView/` | Kachelansicht: `TileLayout`, `TiledDocumentLayer`, `TileRenderQueue`, `DocumentCanvas` |

- **Sitzung:** Eine `AnnotateSession` für die ganze App (`CoreSession.shared`), PDFium wird also einmal geladen. Startet sie nicht, zeigt jedes Fenster den Fehler statt „PDF öffnen“.
- **Öffnen:** `CoreSession.open(url:)` läuft außerhalb des Main Actors und liest die Größen aller Seiten. Den Security-Scoped-Zugriff auf die Datei hält `DocumentModel`, bis ein anderes Dokument kommt oder das Fenster schließt, weil PDFium beim Rendern nachliest. Scheitert das Öffnen, erscheint eine Meldung (ein PDF mit Passwort: „noch nicht unterstützt“), das bisherige Dokument bleibt.

## Kacheln

`TileLayout` (ohne AppKit und UIKit, getestet in `Tests/AmiscaraAnnotateTests`) legt die Seiten fortlaufend untereinander:

- Rand und Abstand zwischen den Seiten 16 pt. Die breiteste Seite füllt die Fensterbreite abzüglich der Ränder (`layoutScale = (Breite - 32) / größte Seitenbreite`), schmalere Seiten stehen zentriert.
- `renderScale = layoutScale * displayScale`, auf Tausendstel gerundet und höchstens 64 (Grenze des Kerns). Eine Seite hat `round(pt * renderScale)` Pixel und zerfällt in Kacheln von 512 Pixeln, am rechten und unteren Rand kleiner. Der Rahmen einer Kachel in Punkten ist ihr Pixelausschnitt mal `layoutScale / renderScale`, ohne Begrenzung also Pixel durch `displayScale`. Für den Ausschnitt rechnet `TileLayout` nur die berührten Zeilen und Spalten einer Seite aus.
- Ein unbrauchbares Seitenmaß aus dem Kern (nicht endlich, 0 oder negativ) macht `CoreBridge` zu 1 pt, die Seite bleibt dann weiß; gültige Maße bleiben unverändert, weil der Kern mit dem echten Maß rendert. Bleibt die begrenzte Render-Skala bei einer Größenänderung gleich, zählt die Layout-Skala als Änderung, damit die Kacheln neu gerahmt werden.
- `wantedTiles(visible:)`: alle Kacheln im sichtbaren Rechteck und eine halbe Bildschirmhöhe darüber und darunter, die nächsten zur Mitte zuerst.
- `currentPage(visible:)`: die Seite unter der Mitte des Ausschnitts, sonst die nächste. Daraus entsteht „Seite x von N“.

`TiledDocumentLayer` hält die Ebenen: je Seite im Vorlauf einen weißen `CALayer` mit `masksToBounds`, darin je fertiger Kachel eine Unterebene mit dem Bild als `contents`, alles ohne implizite Animation. Kacheln, die nicht mehr gewünscht sind, fallen weg, ebenso Seiten außerhalb des Vorlaufs. Eine Generation steigt bei neuem Dokument, neuer `renderScale` oder neuer Bildschirmskala; Kacheln einer alten Generation werden verworfen. Ändert sich die Breite, folgen die Seitenrahmen sofort, die vorhandenen Kacheln werden bis dahin skaliert gezeigt, neu gerendert wird 0,3 s nach der letzten Änderung.

`DocumentCanvas` bettet das in SwiftUI ein: auf dem Mac ein `NSScrollView` mit gekippter Dokumentansicht (Ausschnitt aus den Grenzen des Clip-Views, Bildschirmskala aus `backingScaleFactor`), auf dem iPad ein `UIScrollView` (Ausschnitt aus `bounds`, Skala aus `displayScale`). Bei neuer Breite bleibt die relative Lage im Dokument erhalten.

## Warteschlange

`TileRenderQueue` ruft den Kern für genau eine Kachel zur Zeit auf. Auf dem Main Actor nimmt sie die erste noch gewünschte Kachel ohne Bild, rendert sie außerhalb und setzt das Bild nur, wenn Generation und Wunsch noch stimmen. Was beim Blättern aus dem Bild läuft, wird so gar nicht erst angefordert; eine laufende Kachel rendert aber zu Ende. Scheitert eine Kachel, bleibt sie weiß, der Fehler steht im Log (Subsystem `net.staude.amiscara.annotate`, Kategorie `tiles`), und in dieser Generation gibt es keinen neuen Versuch.

## Grenzen

- Kein Zoom und nur die fortlaufende Ansicht, beides kommt mit #10.
- Die Sitzung ruft die Engine noch direkt auf; den Render-Worker mit Vorrang, echtem Abbruch und Kachel-Cache schließt #113 an. Bis dahin rendert die App eine Kachel, die sie schon einmal hatte, beim Zurückscrollen neu.
- Kein Passwort-Dialog, keine Bibliothek, kein Annotieren.

## Prüfung

`scripts/check.sh` erzeugt auf dem Mac das Projekt (`xcodegen generate`), führt die Tests der App auf dem Mac aus (`xcodebuild test`, `platform=macOS`) und baut die App für den iPad-Simulator (`generic/platform=iOS Simulator`), beide mit Derived Data in `${CARGO_TARGET_DIR:-target}/xcode`. Anzeige und Blättern prüft das nicht, das bleibt eine Prüfung von Hand.
