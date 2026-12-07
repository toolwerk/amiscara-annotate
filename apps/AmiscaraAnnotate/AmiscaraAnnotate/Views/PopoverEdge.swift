// Kante des Pfeils der Popover je Plattform (docs/app.md, Abschnitte „Markierungen“ (Neue
// Fassung), „Annotationsliste und Lesezeichen“ und „Sync“). Auf dem Mac bleibt `.bottom`; auf
// dem iPad drückte `.bottom` ein Popover am oberen Rand auf den Streifen über seinem Knopf
// zusammen (#240, #259). iOS beachtet die Kante erst ab 18.1, auf 18.0 wählt das System die
// Seite selbst.
import SwiftUI

enum PopoverEdge {
    /// Für Knöpfe am oberen Rand: auf dem Mac `.bottom` wie bisher, auf dem iPad hängt das
    /// Popover unter dem Knopf (Pfeil oben), weil darüber kaum Platz ist.
    static var belowOnPad: Edge? {
        #if os(macOS)
        .bottom
        #else
        .top
        #endif
    }

    /// Für Knöpfe ohne feste Lage (etwa im Menü einer Markierung): auf dem Mac wie
    /// `belowOnPad`, auf dem iPad wählt das System die Seite mit dem meisten Platz (`nil`).
    static var freeOnPad: Edge? {
        #if os(macOS)
        belowOnPad
        #else
        nil
        #endif
    }
}
