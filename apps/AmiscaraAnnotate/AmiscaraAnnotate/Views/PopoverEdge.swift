// Kante des Pfeils der Popover je Plattform (docs/app.md, Abschnitte „Sync“ und „Annotationen
// und Lesezeichen“). Auf dem Mac gehen sie über ihrem Knopf auf, auf dem iPad drückte das ein
// Popover am oberen Rand auf einen Streifen zusammen (#240, #259).
import SwiftUI

enum PopoverEdge {
    /// Für Knöpfe am oberen Rand: auf dem Mac der Pfeil unten am Knopf, auf dem iPad hängt das
    /// Popover unter dem Knopf (Pfeil oben), weil darüber kaum Platz ist.
    static var belowOnPad: Edge? {
        #if os(macOS)
        .bottom
        #else
        .top
        #endif
    }

    /// Für Knöpfe ohne feste Lage (etwa im Menü einer Markierung): auf dem Mac wie
    /// `belowOnPad`, auf dem iPad wählt das System die Seite mit dem meisten Platz (`nil`,
    /// ab iOS 18.1 beachtet).
    static var freeOnPad: Edge? {
        #if os(macOS)
        .bottom
        #else
        nil
        #endif
    }
}
