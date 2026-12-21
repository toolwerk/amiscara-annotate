// Lesestelle eines Dokuments, ohne AppKit und UIKit (docs/app.md).
import CoreGraphics

/// Wo ein Dokument zuletzt stand: Seite, Stelle in der Seite, Ansicht und Zoom.
struct ReadingPlace: Equatable, Sendable {
    /// Kleinste Bewegung in der Seite, die als Bewegung zählt; gleich `READING_OFFSET_STEP`
    /// im Kern (`annotate_core::markups`), der Swift-Probelauf prüft das.
    static let offsetStep: CGFloat = 0.01

    /// Seite vorn im Ausschnitt (oben, fortlaufend horizontal links), Index ab 0.
    var page: Int
    /// Vordere Kante des Ausschnitts in der Seite, 0 bis 1: die Oberkante in Höhen der
    /// Seite, fortlaufend horizontal die linke Kante in Breiten der Seite.
    var offset: CGFloat
    var settings: ViewSettings

    /// Die Stelle für ein Dokument mit `pageCount` Seiten: hat es weniger Seiten als
    /// gemerkt, die letzte; `offset` in 0…1, ein freier Zoom in den Grenzen des Zooms.
    func clamped(pageCount: Int) -> ReadingPlace {
        var result = self
        result.page = min(max(page, 0), max(pageCount - 1, 0))
        result.offset = offset.isFinite ? min(max(offset, 0), 1) : 0
        if case .free(let zoom) = settings.zoom {
            result.settings.zoom = .free(ViewSettings.clamp(zoom))
        }
        return result
    }
}

/// Ablage der Lesestellen; in der App `CoreReadingStore` (Kern), in den Tests eine im
/// Speicher.
protocol ReadingPlaceStore: Sendable {
    /// Gemerkte Stelle des Dokuments am Pfad `path`.
    func position(for path: String) -> ReadingPlace?
    /// Merkt die Stelle, mit `wait` erst zurück, wenn sie geschrieben ist.
    func save(_ place: ReadingPlace, for path: String, wait: Bool)
    /// Wartet, bis alles angestoßene Speichern geschrieben ist.
    func waitForPendingSaves()
}

/// Eingabe einer Seitennummer („Gehe zu“ › „Seite…“).
enum PageNumber {
    /// Seite ab 0 zur Eingabe `text`, begrenzt auf das Dokument; nil ohne Zahl oder Seiten.
    static func page(_ text: String, count: Int) -> Int? {
        guard count > 0, let number = Int(text.trimmingCharacters(in: .whitespacesAndNewlines)) else { return nil }
        return min(max(number, 1), count) - 1
    }
}
