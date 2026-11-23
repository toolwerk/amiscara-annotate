// Zustand einer Hälfte: das offene Dokument, Ansicht und Zoom, die aktuelle Seite
// und Fehler.
import CoreGraphics
import Foundation
import Observation
import os

@MainActor
@Observable
final class DocumentModel {
    private(set) var document: (any TileRenderer)?
    private(set) var fileName: String?
    /// Pfad der offenen Datei, an ihm hängt die Ausnahme des Erscheinungsbilds.
    private(set) var filePath: String?
    /// Die offene Datei zum Merken über den Neustart; das Lesezeichen ist leer, wenn es
    /// sich nicht anlegen ließ.
    private(set) var file: FileRef?
    /// Name der Datei, die sich beim Wiederherstellen nicht finden oder öffnen ließ.
    private(set) var missingFile: String?
    /// Warum sich die gemerkte Datei nicht öffnen ließ, wenn sie da ist (etwa kein PDF).
    private(set) var missingReason: String?
    /// Aktuelle Seite, Index ab 0.
    var currentPage = 0
    /// Ansicht und Zoom der Hälfte; je Dokument gemerkt werden sie mit #15.
    var settings = ViewSettings()
    /// Zoom, wie gerade angezeigt (Bildschirmpunkte je PDF-Punkt).
    private(set) var zoom: CGFloat = 1
    /// Meldung zum letzten gescheiterten Öffnen; das bisherige Dokument bleibt.
    var openError: String?
    /// Meldung, wenn die Sitzung des Kerns nicht startet; dann lässt sich nichts öffnen.
    let sessionError: String?

    @ObservationIgnored private let session: (any DocumentOpener)?
    /// Datei mit Security-Scoped-Zugriff: PDFium liest beim Rendern nach, der Zugriff
    /// bleibt deshalb, bis ein anderes Dokument kommt oder das Fenster schließt.
    @ObservationIgnored private var accessedURL: URL?
    @ObservationIgnored private var opening = 0

    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "documents")

    init(session: Result<any DocumentOpener, CoreError>, settings: ViewSettings = ViewSettings()) {
        self.settings = settings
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

    /// Öffnet `url` an `page`, mit `settings` oder, ohne, in der bisherigen Ansicht mit
    /// ihrem Standardzoom. true, wenn das Dokument jetzt offen ist; scheitert es, steht
    /// die Meldung in `openError` und das bisherige Dokument bleibt.
    @discardableResult
    func open(_ url: URL, page: Int = 0, settings: ViewSettings? = nil) async -> Bool {
        guard let session else { return false }
        opening += 1
        let attempt = opening
        let accessing = url.startAccessingSecurityScopedResource()
        do {
            let document = try await session.openDocument(at: url)
            guard attempt == opening else {
                // Inzwischen wurde eine andere Datei gewählt.
                if accessing { url.stopAccessingSecurityScopedResource() }
                return false
            }
            releaseAccess()
            accessedURL = accessing ? url : nil
            self.document = document
            fileName = url.lastPathComponent
            filePath = url.standardizedFileURL.path
            file = FileRef(bookmark: Self.bookmark(of: url), name: url.lastPathComponent, path: url.standardizedFileURL.path)
            missingFile = nil
            missingReason = nil
            currentPage = min(max(page, 0), max(document.pageSizes.count - 1, 0))
            if let settings {
                self.settings = settings
            } else {
                // Die Ansicht bleibt, der Zoom geht auf ihren Standard.
                self.settings.zoom = ViewSettings.defaultZoom(for: self.settings.mode)
            }
            return true
        } catch {
            if accessing { url.stopAccessingSecurityScopedResource() }
            guard attempt == opening else { return false }
            openError = Self.message(for: error)
            return false
        }
    }

    /// Öffnet eine gemerkte Datei wieder, an `page` mit `settings`. Lässt sie sich nicht
    /// finden oder öffnen, steht ihr Name in `missingFile`; ein veraltetes Lesezeichen
    /// wird beim Öffnen erneuert.
    func restore(_ stored: FileRef, page: Int, settings: ViewSettings) async {
        currentPage = max(page, 0)
        self.settings = settings
        var stale = false
        // Ohne Dialog und ohne Einbinden fehlender Laufwerke, sonst hängt das Fenster.
        // Ohne Lesezeichen (es ließ sich nicht anlegen) bleibt der Pfad. Gespeichert wird
        // so eine Hälfte nicht, aber Teilen und „Tab in neuem Fenster“ geben sie weiter.
        let resolved =
            stored.bookmark.isEmpty
            ? URL(fileURLWithPath: stored.path)
            : try? URL(
                resolvingBookmarkData: stored.bookmark, options: [.withoutUI, .withoutMounting],
                bookmarkDataIsStale: &stale)
        guard let url = resolved else {
            Self.logger.notice("Lesezeichen von \(stored.name, privacy: .private) lässt sich nicht auflösen")
            missingFile = stored.name
            return
        }
        if stale { Self.logger.info("Lesezeichen von \(stored.name, privacy: .private) wird erneuert") }
        guard await open(url, page: page, settings: settings) else {
            if document == nil {
                missingFile = stored.name
                missingReason = openError
            }
            openError = nil
            return
        }
    }

    /// Die gewählte Datei ließ sich in einer Hälfte ohne Dokument nicht öffnen; die
    /// Meldung ist schon gezeigt.
    func markMissing(_ name: String) {
        missingFile = name
        missingReason = nil
    }

    /// Lesezeichen der Datei, solange der Zugriff läuft; leer, wenn es scheitert.
    private static func bookmark(of url: URL) -> Data {
        do {
            return try url.bookmarkData(options: [])
        } catch {
            logger.error("Lesezeichen für \(url.lastPathComponent, privacy: .private) scheitert: \(String(describing: error), privacy: .public)")
            return Data()
        }
    }

    // MARK: Ansicht und Zoom

    func setMode(_ mode: ViewMode) {
        settings.setMode(mode)
    }

    func setCoverAlone(_ coverAlone: Bool) {
        settings.coverAlone = coverAlone
    }

    func zoomIn() {
        settings.zoom = .free(ViewSettings.zoomIn(from: zoom))
    }

    func zoomOut() {
        settings.zoom = .free(ViewSettings.zoomOut(from: zoom))
    }

    /// Originalgröße: 100 %, ein PDF-Punkt je Bildschirmpunkt.
    func actualSize() {
        settings.zoom = .free(1)
    }

    func fitWidth() {
        settings.zoom = .fitWidth
    }

    func fitPage() {
        settings.zoom = .fitPage
    }

    /// Meldung der Kachelansicht: aktuelle Seite und angezeigter Zoom.
    func viewChanged(page: Int, zoom: CGFloat) {
        currentPage = page
        self.zoom = zoom
    }

    /// Eine Geste hat den Zoom gesetzt.
    func userZoomed(_ zoom: CGFloat) {
        settings.zoom = .free(zoom)
        self.zoom = zoom
    }

    /// Hälfte schließt: Dokument und Dateizugriff freigeben.
    func close() {
        opening += 1
        document = nil
        fileName = nil
        filePath = nil
        file = nil
        missingFile = nil
        missingReason = nil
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
