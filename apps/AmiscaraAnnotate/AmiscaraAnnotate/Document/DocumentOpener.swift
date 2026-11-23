// Öffnen eines PDFs, ohne die erzeugten Typen des Kerns, damit die Tests Fenster und
// Hälften mit einer Attrappe prüfen können (docs/app.md).
import Foundation

/// Ein offenes PDF: Kacheln und Inhaltsverzeichnis; in der App `CoreDocument`.
protocol OpenedDocument: TileRenderer {
    /// Inhaltsverzeichnis des Dokuments, außerhalb des Main Actors gelesen.
    func outline() async throws(CoreError) -> [OutlineItem]
}

/// Öffnet ein PDF; in der App `CoreSession` (`CoreOpener.swift`), in den Tests eine Attrappe.
protocol DocumentOpener: Sendable {
    /// Öffnet `url` außerhalb des Main Actors und liest die Größen aller Seiten. Ist es
    /// geschützt, wirft es ohne oder mit falschem `password` `.passwordProtected`.
    func openDocument(at url: URL, password: String?) async throws(CoreError) -> any OpenedDocument
}
