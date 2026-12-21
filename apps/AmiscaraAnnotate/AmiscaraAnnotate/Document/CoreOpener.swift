// Die Sitzung des Kerns als DocumentOpener; nicht in CoreBridge.swift, weil der
// Stift-Spike diese Datei per Pfad einbindet.
import CoreGraphics
import Foundation

extension CoreDocument: OpenedDocument {
    func documentLink(page: Int, at point: CGPoint, tolerance: CGFloat) async -> DocumentLink? {
        switch await link(page: page, at: point, tolerance: tolerance) {
        case .page(let page, let left, let top): .page(page, left: left, top: top)
        case .web(let url): .web(url)
        case nil: nil
        }
    }

    func documentLinks(page: Int) async -> [PageLinkEntry] {
        await links(page: page).map { text, link in
            switch link {
            case .page(let page, let left, let top):
                PageLinkEntry(text: text, target: .page(page, left: left, top: top))
            case .web(let url): PageLinkEntry(text: text, target: .web(url))
            }
        }
    }
}

extension CoreSession: DocumentOpener {
    /// Die Sitzung der App für Fenster und Hälften.
    static var opener: Result<any DocumentOpener, CoreError> { shared.map { $0 } }

    func openDocument(at url: URL, password: String?) async throws(CoreError) -> any OpenedDocument {
        try await open(url: url, password: password)
    }
}
