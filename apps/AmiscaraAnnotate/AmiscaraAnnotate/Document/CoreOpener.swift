// Die Sitzung des Kerns als DocumentOpener; nicht in CoreBridge.swift, weil der
// Stift-Spike diese Datei per Pfad einbindet.
import Foundation

extension CoreSession: DocumentOpener {
    /// Die Sitzung der App für Fenster und Hälften.
    static var opener: Result<any DocumentOpener, CoreError> { shared.map { $0 } }

    func openDocument(at url: URL) async throws(CoreError) -> any TileRenderer {
        try await open(url: url)
    }
}
