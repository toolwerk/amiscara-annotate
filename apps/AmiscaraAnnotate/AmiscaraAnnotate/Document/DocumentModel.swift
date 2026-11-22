// Zustand eines Fensters: das offene Dokument, Ansicht und Zoom, die aktuelle Seite,
// Seitenleiste (Miniaturen, Inhaltsverzeichnis, Sprünge) und Fehler.
import CoreGraphics
import Foundation
import Observation
import os

@MainActor
@Observable
final class DocumentModel {
    private(set) var document: CoreDocument?
    private(set) var fileName: String?
    /// Pfad der offenen Datei, an ihm hängt die Ausnahme des Erscheinungsbilds.
    private(set) var filePath: String?
    /// Aktuelle Seite, Index ab 0.
    var currentPage = 0
    /// Ansicht und Zoom des Fensters; je Dokument gemerkt werden sie mit #15.
    var settings = ViewSettings()
    /// Zoom, wie gerade angezeigt (Bildschirmpunkte je PDF-Punkt).
    private(set) var zoom: CGFloat = 1
    /// Meldung zum letzten gescheiterten Öffnen; das bisherige Dokument bleibt.
    var openError: String?
    /// Meldung, wenn die Sitzung des Kerns nicht startet; dann lässt sich nichts öffnen.
    let sessionError: String?
    /// Warteschlange des Fensters: erst die Kachelansicht, dann die Miniaturen.
    let renderQueue: TileRenderQueue
    /// Miniaturen der Seitenleiste.
    let thumbnails: ThumbnailStore
    /// Inhaltsverzeichnis des offenen Dokuments, geladen beim ersten Anzeigen.
    private(set) var outline: OutlineState = .idle
    /// Letzter Sprung aus der Seitenleiste; die Kachelansicht führt jeden einmal aus.
    private(set) var jumpRequest: JumpRequest?

    /// Stand des Inhaltsverzeichnisses.
    enum OutlineState: Equatable {
        case idle
        case loading
        case loaded(Outline)
        case failed(String)
    }

    @ObservationIgnored private let session: CoreSession?
    /// Datei mit Security-Scoped-Zugriff: PDFium liest beim Rendern nach, der Zugriff
    /// bleibt deshalb, bis ein anderes Dokument kommt oder das Fenster schließt.
    @ObservationIgnored private var accessedURL: URL?
    @ObservationIgnored private var opening = 0
    @ObservationIgnored private var jumps = 0

    init(session: Result<CoreSession, CoreError> = CoreSession.shared) {
        let queue = TileRenderQueue()
        renderQueue = queue
        thumbnails = ThumbnailStore(queue: queue)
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
            filePath = url.standardizedFileURL.path
            currentPage = 0
            outline = .idle
            jumpRequest = nil
            thumbnails.setDocument(document)
            // Die Ansicht bleibt, der Zoom geht auf ihren Standard.
            settings.zoom = ViewSettings.defaultZoom(for: settings.mode)
        } catch {
            if accessing { url.stopAccessingSecurityScopedResource() }
            guard attempt == opening else { return }
            openError = Self.message(for: error)
        }
    }

    // MARK: Seitenleiste

    /// Springt auf `page`, mit `top` (Punkte der Seite) an diese Stelle; eine Seite, die es
    /// nicht gibt, ändert nichts.
    func jump(page: Int, top: CGFloat? = nil) {
        guard (0..<pageCount).contains(page) else { return }
        jumps += 1
        jumpRequest = JumpRequest(id: jumps, page: page, top: top)
    }

    /// Lädt das Inhaltsverzeichnis, einmal je Dokument.
    func loadOutline() async {
        guard let document, outline == .idle else { return }
        outline = .loading
        let result: OutlineState
        do {
            result = .loaded(Outline(try await document.outline()))
        } catch {
            TileRenderQueue.logger.error(
                "Inhaltsverzeichnis gescheitert: \(String(describing: error), privacy: .public)")
            result = .failed(String(localized: "Das Inhaltsverzeichnis lässt sich nicht lesen."))
        }
        // Inzwischen ein anderes Dokument: das Ergebnis gehört nicht mehr dazu.
        guard document === self.document else { return }
        outline = result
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

    /// Fenster schließt: Dokument und Dateizugriff freigeben.
    func close() {
        opening += 1
        document = nil
        fileName = nil
        filePath = nil
        currentPage = 0
        outline = .idle
        jumpRequest = nil
        thumbnails.setDocument(nil)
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
