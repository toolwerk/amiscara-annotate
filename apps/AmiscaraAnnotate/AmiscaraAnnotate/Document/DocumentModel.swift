// Zustand eines Fensters: das offene Dokument, Ansicht und Zoom, die aktuelle Seite,
// die Lesestelle und Fehler.
import CoreGraphics
import Foundation
import Observation
import os

@MainActor
@Observable
final class DocumentModel {
    private(set) var document: CoreDocument?
    private(set) var fileName: String?
    /// Pfad der offenen Datei, an ihm hängen die Ausnahme des Erscheinungsbilds und die
    /// Lesestelle.
    private(set) var filePath: String?
    /// Aktuelle Seite, Index ab 0.
    var currentPage = 0
    /// Ansicht und Zoom; mit der Lesestelle je Dokument gemerkt, ohne gemerkte Stelle
    /// bleibt die Ansicht des Fensters.
    var settings = ViewSettings() {
        didSet { if settings != oldValue { scheduleSave() } }
    }
    /// Lesestelle, an der die Kachelansicht das Dokument öffnet; nil heißt oben.
    private(set) var start: (page: Int, offset: CGFloat)?
    /// Zoom, wie gerade angezeigt (Bildschirmpunkte je PDF-Punkt).
    private(set) var zoom: CGFloat = 1
    /// Meldung zum letzten gescheiterten Öffnen; das bisherige Dokument bleibt.
    var openError: String?
    /// Meldung, wenn die Sitzung des Kerns nicht startet; dann lässt sich nichts öffnen.
    let sessionError: String?

    @ObservationIgnored private let session: CoreSession?
    /// Datei mit Security-Scoped-Zugriff: PDFium liest beim Rendern nach, der Zugriff
    /// bleibt deshalb, bis ein anderes Dokument kommt oder das Fenster schließt.
    @ObservationIgnored private var accessedURL: URL?
    @ObservationIgnored private var opening = 0
    @ObservationIgnored private let readingStore: CoreReadingStore?
    /// Zuletzt gemeldete Stelle des offenen Dokuments.
    @ObservationIgnored private var position: (page: Int, offset: CGFloat) = (0, 0)
    @ObservationIgnored private var lastSaved: (path: String, place: ReadingPlace)?
    @ObservationIgnored private var saveTask: Task<Void, Never>?
    /// Beginn des Öffnens, bis die Kachelansicht die erste Stelle meldet.
    @ObservationIgnored private var openStarted: ContinuousClock.Instant?

    /// Pause nach der letzten Meldung, bevor die Stelle gespeichert wird.
    static let saveDelay: Duration = .seconds(1)

    init(
        session: Result<CoreSession, CoreError> = CoreSession.shared,
        readingStore: CoreReadingStore? = .shared
    ) {
        self.readingStore = readingStore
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
        flush()
        let started = ContinuousClock.now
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
            // Die Stelle des bisherigen Dokuments, falls seit dem Beginn gescrollt wurde.
            flush()
            releaseAccess()
            accessedURL = accessing ? url : nil
            let path = url.standardizedFileURL.path
            let place = readingStore?.position(for: path)?.clamped(pageCount: document.pageSizes.count)
            self.document = document
            fileName = url.lastPathComponent
            filePath = path
            openStarted = started
            if let place {
                position = (place.page, place.offset)
                lastSaved = (path, place)
                start = position
                currentPage = place.page
                settings = place.settings
            } else {
                position = (0, 0)
                start = nil
                currentPage = 0
                // Die Ansicht bleibt, der Zoom geht auf ihren Standard.
                settings.zoom = ViewSettings.defaultZoom(for: settings.mode)
            }
        } catch {
            if accessing { url.stopAccessingSecurityScopedResource() }
            guard attempt == opening else { return }
            openError = Self.message(for: error)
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

    /// Meldung der Kachelansicht: Lesestelle (Seite oben im Ausschnitt, Oberkante in ihr).
    /// Gespeichert wird `saveDelay` nach der letzten Meldung.
    /// Eine späte Meldung eines vorigen Dokuments (`from`) zählt nicht.
    func positionChanged(page: Int, offset: CGFloat, from document: CoreDocument) {
        guard document === self.document else { return }
        if let started = openStarted {
            openStarted = nil
            let elapsed = started.duration(to: .now).components
            let milliseconds = elapsed.seconds * 1000 + elapsed.attoseconds / 1_000_000_000_000_000
            Self.logger.info("Lesestelle nach \(milliseconds) ms")
        }
        position = (page, offset)
        scheduleSave()
    }

    /// Speichert die Lesestelle sofort, etwa wenn die App in den Hintergrund geht; mit
    /// `wait` steht sie danach in der Datei (beim Beenden der App).
    func flush(wait: Bool = false) {
        saveTask?.cancel()
        saveTask = nil
        save(wait: wait)
    }

    private func scheduleSave() {
        guard document != nil else { return }
        saveTask?.cancel()
        saveTask = Task { [weak self] in
            try? await Task.sleep(for: Self.saveDelay)
            guard !Task.isCancelled else { return }
            self?.saveTask = nil
            self?.save()
        }
    }

    private func save(wait: Bool = false) {
        guard let readingStore, document != nil, let path = filePath else { return }
        let place = ReadingPlace(page: position.page, offset: position.offset, settings: settings)
        if let lastSaved, lastSaved.path == path, lastSaved.place == place {
            // Schon angestoßen, vielleicht aber noch nicht geschrieben.
            if wait { readingStore.waitForPendingSaves() }
            return
        }
        lastSaved = (path, place)
        readingStore.save(place, for: path, wait: wait)
    }

    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "reading")

    /// Eine Geste hat den Zoom gesetzt.
    func userZoomed(_ zoom: CGFloat) {
        settings.zoom = .free(zoom)
        self.zoom = zoom
    }

    /// Fenster schließt: Dokument und Dateizugriff freigeben.
    func close() {
        flush()
        opening += 1
        document = nil
        fileName = nil
        filePath = nil
        currentPage = 0
        start = nil
        openStarted = nil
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
