// Öffnen eines PDFs, ohne die erzeugten Typen des Kerns, damit die Tests Fenster und
// Hälften mit einer Attrappe prüfen können (docs/app.md).
import CoreGraphics
import Foundation

/// Ziel eines Links, wie `CoreLink` des Kerns.
enum DocumentLink: Equatable, Sendable {
    /// Stelle im Dokument: Seite ab 0 und der Punkt der Seite oben links in der Ansicht,
    /// `nil` lässt diese Achse.
    case page(Int, left: CGFloat?, top: CGFloat?)
    /// Adresse außerhalb, wird erst nach Rückfrage geöffnet.
    case web(URL)
}

/// Ein Link einer Seite mit seinem Text für die Liste „Links auf der Seite“.
struct PageLinkEntry: Equatable, Sendable {
    let text: String
    let target: DocumentLink

    /// Der Text, ohne Text (etwa auf einem Bild) das Ziel.
    var title: String { text.isEmpty ? destination : text }

    /// „Seite 5“ oder die Adresse.
    var destination: String {
        switch target {
        case .page(let page, _, _): String(localized: "Seite \(page + 1)")
        case .web(let url): url.absoluteString
        }
    }
}

/// Ein offenes PDF: Kacheln, Inhaltsverzeichnis und Links; in der App `CoreDocument`.
protocol OpenedDocument: TileRenderer {
    /// Inhaltsverzeichnis des Dokuments, außerhalb des Main Actors gelesen.
    func outline() async throws(CoreError) -> [OutlineItem]
    /// Link an `point` (Punkte der Seite) mit `tolerance`, nil ohne Link.
    func documentLink(page: Int, at point: CGPoint, tolerance: CGFloat) async -> DocumentLink?
    /// Links der Seite in ihrer Reihenfolge, ohne solche, die die App nicht öffnet.
    func documentLinks(page: Int) async -> [PageLinkEntry]
    /// Rechtecke der Zeichen `start ..< start + count` des Textes der Seite `page`, eins je
    /// Zeile, in Punkten der Seite oben links 0; leer bei einem Fehler.
    func textRects(page: Int, start: Int, count: Int) async -> [CGRect]
}

/// Öffnet ein PDF; in der App `CoreSession` (`CoreOpener.swift`), in den Tests eine Attrappe.
protocol DocumentOpener: Sendable {
    /// Öffnet `url` außerhalb des Main Actors und liest die Größen aller Seiten. Ist es
    /// geschützt, wirft es ohne oder mit falschem `password` `.passwordProtected`.
    func openDocument(at url: URL, password: String?) async throws(CoreError) -> any OpenedDocument
}
