// Rechnung der Pfeiltasten im Raster der Bibliothek (`LibraryGrid`).
import CoreGraphics

/// Wohin eine Pfeiltaste im Raster führt, ohne SwiftUI-Zustand (getestet).
enum GridMove {
    case left, right, up, down

    static let minimumWidth: CGFloat = 140
    static let spacing: CGFloat = 20
    static let padding: CGFloat = 20

    /// Spalten bei der Breite `width`, wie `GridItem(.adaptive)` sie legt.
    static func columns(width: CGFloat) -> Int {
        max(1, Int((width - 2 * padding + spacing) / (minimumWidth + spacing)))
    }

    /// Stelle nach dem Schritt ab `index` (nil: noch nichts gewählt, dann die erste); am Rand
    /// bleibt sie stehen, in eine kürzere letzte Zeile führt ↓ auf ihr letztes Dokument.
    func index(from index: Int?, columns: Int, count: Int) -> Int? {
        guard count > 0 else { return nil }
        guard let index, index < count else { return 0 }
        switch self {
        case .left: return max(index - 1, 0)
        case .right: return min(index + 1, count - 1)
        case .up: return index >= columns ? index - columns : index
        case .down:
            if index + columns < count { return index + columns }
            return index / columns < (count - 1) / columns ? count - 1 : index
        }
    }
}
