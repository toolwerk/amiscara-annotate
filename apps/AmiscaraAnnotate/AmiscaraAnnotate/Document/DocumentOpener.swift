// Öffnen eines PDFs, ohne die erzeugten Typen des Kerns, damit die Tests Fenster und
// Hälften mit einer Attrappe prüfen können (docs/app.md).
import Foundation

/// Öffnet ein PDF; in der App `CoreSession` (`CoreOpener.swift`), in den Tests eine Attrappe.
protocol DocumentOpener: Sendable {
    /// Öffnet `url` außerhalb des Main Actors und liest die Größen aller Seiten.
    func openDocument(at url: URL) async throws(CoreError) -> any TileRenderer
}
