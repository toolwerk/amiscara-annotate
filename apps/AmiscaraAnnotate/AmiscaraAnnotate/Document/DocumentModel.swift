// Zustand eines Fensters: das offene Dokument, die aktuelle Seite und Fehler.
import Foundation
import Observation

@MainActor
@Observable
final class DocumentModel {
    private(set) var document: CoreDocument?
    private(set) var fileName: String?
    /// Aktuelle Seite, Index ab 0.
    var currentPage = 0
    /// Meldung zum letzten gescheiterten Öffnen; das bisherige Dokument bleibt.
    var openError: String?
    /// Meldung, wenn die Sitzung des Kerns nicht startet; dann lässt sich nichts öffnen.
    let sessionError: String?

    @ObservationIgnored private let session: CoreSession?
    /// Datei mit Security-Scoped-Zugriff: PDFium liest beim Rendern nach, der Zugriff
    /// bleibt deshalb, bis ein anderes Dokument kommt oder das Fenster schließt.
    @ObservationIgnored private var accessedURL: URL?
    @ObservationIgnored private var opening = 0

    init(session: Result<CoreSession, CoreError> = CoreSession.shared) {
        switch session {
        case .success(let session):
            self.session = session
            sessionError = nil
        case .failure(let error):
            self.session = nil
            sessionError = Self.message(for: error)
        }
    }

    var pageCount: Int { document?.pageSizes.count ?? 0 }

    func open(_ url: URL) async {
        guard let session else { return }
        opening += 1
        let attempt = opening
        let accessing = url.startAccessingSecurityScopedResource()
        do {
            let document = try await session.open(url: url)
            guard attempt == opening else {
                // Inzwischen wurde eine andere Datei gewählt.
                if accessing { url.stopAccessingSecurityScopedResource() }
                return
            }
            releaseAccess()
            accessedURL = accessing ? url : nil
            self.document = document
            fileName = url.lastPathComponent
            currentPage = 0
        } catch {
            if accessing { url.stopAccessingSecurityScopedResource() }
            guard attempt == opening else { return }
            openError = Self.message(for: error)
        }
    }

    /// Fenster schließt: Dokument und Dateizugriff freigeben.
    func close() {
        opening += 1
        document = nil
        fileName = nil
        currentPage = 0
        releaseAccess()
    }

    private func releaseAccess() {
        accessedURL?.stopAccessingSecurityScopedResource()
        accessedURL = nil
    }

    static func message(for error: CoreError) -> String {
        switch error {
        case .engineUnavailable(let detail):
            String(localized: "Die PDF-Engine lässt sich nicht laden: \(detail)")
        case .fileNotReadable:
            String(localized: "Die Datei lässt sich nicht lesen.")
        case .notAPDF:
            String(localized: "Die Datei ist kein lesbares PDF.")
        case .passwordProtected:
            String(localized: "PDFs mit Passwort werden noch nicht unterstützt.")
        case .other(let detail):
            String(localized: "Das PDF lässt sich nicht öffnen: \(detail)")
        }
    }
}
