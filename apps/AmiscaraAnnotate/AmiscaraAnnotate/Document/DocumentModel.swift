// Zustand eines Fensters: das offene Dokument, Ansicht und Zoom, die aktuelle Seite,
// Seitenleiste (Miniaturen, Inhaltsverzeichnis, Sprünge), die Abfrage des Passworts
// und Fehler.
import CoreGraphics
import Foundation
import Observation
import os

/// Abfrage des Passworts für ein geschütztes PDF.
struct PasswordPrompt: Equatable {
    let fileName: String
    /// Der letzte Versuch hatte ein falsches Passwort.
    let wrong: Bool
}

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
    /// Ob Zurück und Vorwärts ein Ziel haben (Sprünge über Links, docs/app.md).
    private(set) var canGoBack = false
    private(set) var canGoForward = false
    /// Jüngster Auftrag an die Kachelansicht: Link folgen, zurück, vorwärts.
    private(set) var navigation: CanvasNavigation?
    /// Webadresse eines angeklickten Links, die auf die Rückfrage wartet.
    var pendingURL: URL?
    /// Warteschlange des Fensters: erst die Kachelansicht, dann die Miniaturen.
    let renderQueue: TileRenderQueue
    /// Miniaturen der Seitenleiste.
    let thumbnails: ThumbnailStore
    /// Inhaltsverzeichnis des offenen Dokuments, geladen beim ersten Anzeigen.
    private(set) var outline: OutlineState = .idle

    /// Abfrage des Passworts, solange ein geschütztes PDF darauf wartet.
    private(set) var passwordPrompt: PasswordPrompt?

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
    @ObservationIgnored private let passwordStore: any PasswordStore
    /// Geschützte Datei, die auf das Passwort wartet. Ihr Zugriff bleibt offen, bis sie
    /// geöffnet ist, die Abfrage abbricht, eine andere Datei kommt oder das Fenster schließt.
    @ObservationIgnored private var pending: PendingFile?

    private struct PendingFile {
        let url: URL
        let accessing: Bool
        let fingerprint: String
        /// Stand von `opening`, als die Datei gewählt wurde.
        let attempt: Int

        func release() {
            if accessing { url.stopAccessingSecurityScopedResource() }
        }
    }

    @ObservationIgnored private var navigationCount = 0
    /// Meldet jede Datei, die das Fenster jetzt zeigt, auch nach der Abfrage des Passworts;
    /// die Bibliothek merkt sie in „Zuletzt“.
    @ObservationIgnored var onOpened: ((URL) -> Void)?

    init(
        session: Result<CoreSession, CoreError> = CoreSession.shared,
        passwordStore: any PasswordStore = KeychainPasswordStore()
    ) {
        self.passwordStore = passwordStore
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
        releasePending()
        let accessing = url.startAccessingSecurityScopedResource()
        do {
            let document = try await session.open(url: url)
            guard attempt == opening else {
                // Inzwischen wurde eine andere Datei gewählt.
                if accessing { url.stopAccessingSecurityScopedResource() }
                return
            }
            show(document, url: url, accessing: accessing)
        } catch .passwordProtected {
            await unlock(url, accessing: accessing, attempt: attempt, session: session)
        } catch {
            if accessing { url.stopAccessingSecurityScopedResource() }
            guard attempt == opening else { return }
            openError = Self.message(for: error)
        }
    }

    // MARK: Links, Zurück und Vorwärts

    func goBack() {
        guard canGoBack else { return }
        navigate(.back)
    }

    func goForward() {
        guard canGoForward else { return }
        navigate(.forward)
    }

    /// Meldung der Kachelansicht: ob Zurück und Vorwärts ein Ziel haben.
    func historyChanged(back: Bool, forward: Bool) {
        canGoBack = back
        canGoForward = forward
    }

    /// Klick oder Tippen an `point` der Seite `page`: ein Link im Dokument springt, eine
    /// Webadresse wartet auf die Rückfrage. Ist inzwischen ein anderes Dokument offen,
    /// gilt der Klick nicht; hat sich die Ansicht seit dem Klick bewegt (`generation`),
    /// verwirft die Kachelansicht den Sprung.
    func linkTapped(page: Int, point: CGPoint, tolerance: CGFloat, generation: Int) async {
        guard let document else { return }
        let link = await document.link(page: page, at: point, tolerance: tolerance)
        guard document === self.document, let link else { return }
        switch link {
        case .page(let page, let left, let top):
            navigate(.follow(CanvasLocation(page: page, left: left, top: top), generation: generation))
        case .web(let url):
            pendingURL = url
        }
    }

    private func navigate(_ action: CanvasNavigation.Action) {
        navigationCount += 1
        navigation = CanvasNavigation(id: navigationCount, action: action)
    }

    private func resetNavigation() {
        navigation = nil
        pendingURL = nil
        canGoBack = false
        canGoForward = false
    }

    /// Geschütztes PDF: erst ein gemerktes Passwort versuchen, sonst danach fragen.
    private func unlock(_ url: URL, accessing: Bool, attempt: Int, session: CoreSession) async {
        let stop = { if accessing { url.stopAccessingSecurityScopedResource() } }
        let fingerprint: String
        do {
            fingerprint = try await Task.detached(priority: .userInitiated) {
                try FileFingerprint.sha256(of: url)
            }.value
        } catch {
            stop()
            guard attempt == opening else { return }
            openError = Self.message(for: .fileNotReadable)
            return
        }
        guard attempt == opening else { return stop() }

        let store = passwordStore
        if let saved = await Task.detached(operation: { store.password(for: fingerprint) }).value {
            guard attempt == opening else { return stop() }
            do {
                let document = try await session.open(url: url, password: saved)
                guard attempt == opening else { return stop() }
                show(document, url: url, accessing: accessing)
                return
            } catch .passwordProtected {
                // Die Datei hat inzwischen ein anderes Passwort: Eintrag weg, neu fragen.
                await Task.detached { store.remove(for: fingerprint) }.value
                guard attempt == opening else { return stop() }
            } catch {
                stop()
                guard attempt == opening else { return }
                openError = Self.message(for: error)
                return
            }
        }

        guard attempt == opening else { return stop() }
        pending = PendingFile(
            url: url, accessing: accessing, fingerprint: fingerprint, attempt: attempt)
        passwordPrompt = PasswordPrompt(fileName: url.lastPathComponent, wrong: false)
    }

    /// Antwort auf die Abfrage. Mit `remember` merkt die App das Passwort, wenn es passt.
    /// Die Abfrage endet sofort, das Öffnen läuft danach.
    func submitPassword(_ password: String, remember: Bool) {
        guard let session, let file = pending else { return }
        pending = nil
        passwordPrompt = nil
        Task { await self.tryPassword(password, remember: remember, file: file, session: session) }
    }

    private func tryPassword(
        _ password: String, remember: Bool, file: PendingFile, session: CoreSession
    ) async {
        do {
            let document = try await session.open(url: file.url, password: password)
            guard file.attempt == opening else { return file.release() }
            show(document, url: file.url, accessing: file.accessing)
            if remember {
                let store = passwordStore
                let label = "Amiscara Annotate: \(file.url.lastPathComponent)"
                await Task.detached {
                    store.save(password, for: file.fingerprint, label: label)
                }.value
            }
        } catch .passwordProtected {
            guard file.attempt == opening else { return file.release() }
            pending = file
            passwordPrompt = PasswordPrompt(fileName: file.url.lastPathComponent, wrong: true)
        } catch {
            file.release()
            guard file.attempt == opening else { return }
            openError = Self.message(for: error)
        }
    }

    /// Abfrage abgebrochen: das bisherige Dokument bleibt.
    func cancelPassword() {
        releasePending()
    }

    private func show(_ document: CoreDocument, url: URL, accessing: Bool) {
        releaseAccess()
        accessedURL = accessing ? url : nil
        self.document = document
        fileName = url.lastPathComponent
        filePath = url.standardizedFileURL.path
        currentPage = 0
        outline = .idle
        resetNavigation()
        thumbnails.setDocument(document)
        // Die Ansicht bleibt, der Zoom geht auf ihren Standard.
        settings.zoom = ViewSettings.defaultZoom(for: settings.mode)
        onOpened?(url)
    }

    private func releasePending() {
        pending?.release()
        pending = nil
        passwordPrompt = nil
    }

    // MARK: Seitenleiste

    /// Springt auf `page`, mit `top` (Punkte der Seite) an diese Stelle; eine Seite, die es
    /// nicht gibt, ändert nichts. Der Sprung kommt wie ein Link in den Verlauf für Zurück.
    func jump(page: Int, top: CGFloat? = nil) {
        guard (0..<pageCount).contains(page) else { return }
        navigate(.follow(CanvasLocation(page: page, top: top)))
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

    /// Zurück zur Bibliothek oder Fenster schließt: Dokument und Dateizugriff freigeben.
    func close() {
        opening += 1
        document = nil
        fileName = nil
        filePath = nil
        currentPage = 0
        resetNavigation()
        outline = .idle
        thumbnails.setDocument(nil)
        releaseAccess()
        releasePending()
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
            String(localized: "Das PDF ist mit einem Passwort geschützt.")
        case .other(let detail):
            String(localized: "Das PDF lässt sich nicht öffnen: \(detail)")
        }
    }
}
