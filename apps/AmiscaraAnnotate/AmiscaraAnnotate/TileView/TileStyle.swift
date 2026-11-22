// Farben der gerenderten Seiten, ohne Typen des Kerns, damit Tests und der Stift-Spike
// sie ohne FFI sehen (docs/app.md, Abschnitt „Darstellung“).
import CoreGraphics

/// Wie der Kern die Kacheln einfärbt: normal, Sepia oder Nacht.
enum TileStyle: Sendable, Equatable {
    case normal
    case sepia
    case night

    /// Grund der Seite, solange noch keine Kachel liegt; wie das Papier im Stil.
    var pageColor: CGColor {
        switch self {
        case .normal: CGColor(gray: 1, alpha: 1)
        // #F4ECD8, das Papier von Sepia im Kern.
        case .sepia: CGColor(srgbRed: 0xF4 / 255, green: 0xEC / 255, blue: 0xD8 / 255, alpha: 1)
        // #1E1E1E, das Weiß der Seite im Nachtmodus des Kerns.
        case .night: CGColor(gray: 0x1E / 255, alpha: 1)
        }
    }

    /// Hintergrund der Scroll-Ansicht um die Seiten, nil für den des Systems.
    var canvasColor: CGColor? {
        switch self {
        // #E8DCC2, eine Stufe dunkler als das Papier.
        case .sepia: CGColor(srgbRed: 0xE8 / 255, green: 0xDC / 255, blue: 0xC2 / 255, alpha: 1)
        case .normal, .night: nil
        }
    }
}
