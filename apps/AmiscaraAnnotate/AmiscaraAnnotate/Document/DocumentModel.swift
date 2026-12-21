// Zustand einer Hälfte: das offene Dokument samt Datei für das Wiederherstellen, Ansicht
// und Zoom, die aktuelle Seite und die Lesestelle, Seitenleiste (Miniaturen,
// Inhaltsverzeichnis, Sprünge), die Abfrage des Passworts und Fehler.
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
    private(set) var document: (any OpenedDocument)?
    private(set) var fileName: String?
    /// Pfad der offenen Datei, an ihm hängen die Ausnahme des Erscheinungsbilds und die
    /// Lesestelle.
    private(set) var filePath: String?
    /// Die offene Datei zum Merken über den Neustart; das Lesezeichen ist leer, wenn es
    /// sich nicht anlegen ließ.
    private(set) var file: FileRef?
    /// Name der Datei, die sich beim Wiederherstellen nicht finden oder öffnen ließ.
    private(set) var missingFile: String?
    /// Warum sich die gemerkte Datei nicht öffnen ließ, wenn sie da ist (etwa kein PDF).
    private(set) var missingReason: String?
    /// Aktuelle Seite, Index ab 0.
    var currentPage = 0 {
        didSet { if currentPage != oldValue { updateReadingPages() } }
    }
    /// Ansicht und Zoom der Hälfte; mit der Lesestelle je Dokument gemerkt.
    var settings = ViewSettings() {
        didSet {
            guard settings != oldValue else { return }
            updateReadingPages()
            scheduleSave()
        }
    }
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
    /// Warteschlange der Hälfte: erst die Kachelansicht, dann die Miniaturen.
    let renderQueue: TileRenderQueue
    /// Miniaturen der Seitenleiste.
    let thumbnails: ThumbnailStore
    /// Inhaltsverzeichnis des offenen Dokuments, geladen beim ersten Anzeigen.
    private(set) var outline: OutlineState = .idle

    /// Abfrage des Passworts, solange ein geschütztes PDF darauf wartet.
    private(set) var passwordPrompt: PasswordPrompt?
    /// Markierter Treffer der Suche, mit dem das Dokument geöffnet wurde; geht mit einem
    /// anderen Dokument und beim Schließen.
    private(set) var highlight: PageHighlight?
    /// Markierungen der offenen Datei, Auswahl, Menü und Notiz.
    let markups: MarkupModel
    /// Die Annotationsliste der Seitenleiste mit ihren Filtern.
    let list: MarkupListModel
    /// Das Lesezeichen, dessen Name gerade abgefragt wird: gleich nach dem Setzen und über
    /// „Umbenennen…“.
    var bookmarkToRename: BookmarkItem?

    /// Stand des Inhaltsverzeichnisses.
    enum OutlineState: Equatable {
        case idle
        case loading
        case loaded(Outline)
        case failed(String)
    }

    /// Ein Dokument ist jetzt offen (auch nach der Abfrage des Passworts); das Fenster
    /// übernimmt damit die Datei.
    @ObservationIgnored var onShow: () -> Void = {}
    /// Das Öffnen mit dem eingegebenen Passwort ist an etwas anderem als dem Passwort
    /// gescheitert; die Meldung steht in `openError`.
    @ObservationIgnored var onPasswordOpenFailed: () -> Void = {}
    @ObservationIgnored private let session: (any DocumentOpener)?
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
        /// Seite und Ansicht nach dem Öffnen.
        let page: Int
        let settings: ViewSettings?
        /// Treffer der Suche, an dem das Dokument öffnet.
        let target: SearchTarget?

        func release() {
            if accessing { url.stopAccessingSecurityScopedResource() }
        }
    }

    @ObservationIgnored private var navigationCount = 0
    /// Hört auf `fileRewritten`, damit jede Hälfte mit derselben Datei sie neu öffnet.
    @ObservationIgnored nonisolated(unsafe) private var embedObserver: (any NSObjectProtocol)?

    /// Die App hat eine Datei neu geschrieben (Einbetten ins Original, Zurücknehmen, #48);
    /// `object` ist ihr Pfad. Jede Hälfte mit dieser Datei öffnet sie neu.
    static let fileRewritten = Notification.Name("net.staude.amiscara.annotate.fileRewritten")

    // Einbetten beim Schließen (#49, docs/app.md, Abschnitt „Einbetten“).
    @ObservationIgnored private let autoEmbedder: AutoEmbedder
    @ObservationIgnored nonisolated(unsafe) private var quitObserver: (any NSObjectProtocol)?
    /// Alle Hälften der App, um zu sehen, ob eine andere dieselbe Datei zeigt.
    private static let halves = NSHashTable<DocumentModel>.weakObjects()
    /// Pfad, der gerade öffnet, und ob die App die Datei währenddessen neu geschrieben hat.
    @ObservationIgnored private var openingPath: String?
    @ObservationIgnored private var rewrittenWhileOpening = false

    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "documents")

    // Lesestelle (docs/app.md, Abschnitt „Lesestelle“).
    @ObservationIgnored private let readingStore: (any ReadingPlaceStore)?
    /// Zuletzt gemeldete Stelle des offenen Dokuments.
    @ObservationIgnored private var position: (page: Int, offset: CGFloat) = (0, 0)
    @ObservationIgnored private var lastSaved: (path: String, place: ReadingPlace)?
    /// Stelle und Ansicht beim Öffnen, bis der Nutzer sie verlässt: so lange geht sie nur
    /// unter Bedingungen an die Lesestelle über alle Geräte (#40, `MarkupModel.saveReading`),
    /// sonst schriebe schon das Öffnen eine Stelle. Die erste Meldung der Kachelansicht
    /// ersetzt sie, weil die Scroll-Ansicht die gemerkte Stelle am Ende begrenzen kann.
    @ObservationIgnored private var openedAt: (page: Int, offset: CGFloat, mode: ViewMode)?
    @ObservationIgnored private var awaitingFirstReport = false
    @ObservationIgnored private var saveTask: Task<Void, Never>?
    /// Beginn des Öffnens, bis das Dokument da ist.
    @ObservationIgnored private var openBegan: ContinuousClock.Instant?
    /// Beginn des Öffnens des offenen Dokuments, bis die Kachelansicht die erste Stelle meldet.
    @ObservationIgnored private var openStarted: ContinuousClock.Instant?
    /// Beginn des Öffnens des offenen Dokuments, bis die Kachelansicht die erste Seite
    /// scharf zeigt (#52, docs/messwerte.md).
    @ObservationIgnored private var sharpStarted: ContinuousClock.Instant?

    /// Pause nach der letzten Meldung, bevor die Stelle gespeichert wird.
    static let saveDelay: Duration = .seconds(1)
    static let readingLogger = Logger(subsystem: "net.staude.amiscara.annotate", category: "reading")

    init(
        session: Result<any DocumentOpener, CoreError>,
        settings: ViewSettings = ViewSettings(),
        passwordStore: any PasswordStore = KeychainPasswordStore(),
        readingStore: (any ReadingPlaceStore)? = nil,
        markupLibraries: (any MarkupLibraries)? = nil,
        toolBox: ToolBox? = nil,
        autoEmbedder: AutoEmbedder? = nil
    ) {
        self.settings = settings
        self.autoEmbedder = autoEmbedder ?? .shared
        let markups = MarkupModel(libraries: markupLibraries, toolBox: toolBox ?? ToolBox(store: nil))
        self.markups = markups
        list = MarkupListModel(markups: markups)
        self.passwordStore = passwordStore
        self.readingStore = readingStore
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
        markups.onContinueReading = { [weak self] place in self?.continueReading(at: place) }
        embedObserver = NotificationCenter.default.addObserver(
            forName: Self.fileRewritten, object: nil, queue: .main
        ) { [weak self] note in
            guard let path = note.object as? String else { return }
            MainActor.assumeIsolated {
                guard let self else { return }
                if self.openingPath == path { self.rewrittenWhileOpening = true }
                guard self.filePath == path else { return }
                Task { await self.reopen() }
            }
        }
        quitObserver = NotificationCenter.default.addObserver(
            forName: AutoEmbedder.appWillQuit, object: nil, queue: nil
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.embedBeforeQuitting() }
        }
        Self.halves.add(self)
    }

    deinit {
        if let embedObserver { NotificationCenter.default.removeObserver(embedObserver) }
        if let quitObserver { NotificationCenter.default.removeObserver(quitObserver) }
    }

    var pageCount: Int { document?.pageSizes.count ?? 0 }

    /// Stelle, an der eine neue Kachelansicht beginnt (nach dem Öffnen oder beim Wechsel
    /// des Tabs): die zuletzt gemeldete oder gemerkte; nil ohne Dokument.
    var start: (page: Int, offset: CGFloat)? { document == nil ? nil : position }

    /// Öffnet `url` an `page`, mit `settings` oder, ohne, in der bisherigen Ansicht mit
    /// ihrem Standardzoom. true, wenn das Dokument jetzt offen ist; scheitert es, steht
    /// die Meldung in `openError` und das bisherige Dokument bleibt. Fragt ein geschütztes
    /// PDF nach dem Passwort, ist es false und `passwordPrompt` gesetzt; nach der Antwort
    /// meldet `onShow` das offene Dokument. Mit `target`, einem Treffer der Suche, öffnet es
    /// an dessen Seite und markiert ihn (docs/app.md, Abschnitt „Suche“).
    @discardableResult
    func open(_ url: URL, page: Int = 0, settings: ViewSettings? = nil, target: SearchTarget? = nil) async -> Bool {
        guard let session else { return false }
        // Die Stelle des bisherigen Dokuments.
        flush()
        openBegan = ContinuousClock.now
        opening += 1
        let attempt = opening
        beginOpening(url)
        releasePending()
        let accessing = url.startAccessingSecurityScopedResource()
        do {
            let document = try await session.openDocument(at: url, password: nil)
            let rects = await Self.rects(of: target, in: document)
            guard attempt == opening else {
                // Inzwischen wurde eine andere Datei gewählt.
                if accessing { url.stopAccessingSecurityScopedResource() }
                return false
            }
            show(
                document, url: url, accessing: accessing, page: page, settings: settings,
                target: target, rects: rects)
            return true
        } catch .passwordProtected {
            await unlock(
                url, accessing: accessing, attempt: attempt, session: session, page: page,
                settings: settings, target: target)
            return attempt == opening && document != nil && filePath == url.standardizedFileURL.path
                && passwordPrompt == nil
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
            // Fragt das PDF nach dem Passwort, wartet die Hälfte auf die Antwort.
            if document == nil, passwordPrompt == nil {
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
    /// verwirft die Kachelansicht den Sprung. true, wenn dort ein Link liegt (dann gilt der
    /// Klick nicht für eine Markierung).
    @discardableResult
    func linkTapped(page: Int, point: CGPoint, tolerance: CGFloat, generation: Int) async -> Bool {
        guard let document else { return false }
        let link = await document.documentLink(page: page, at: point, tolerance: tolerance)
        guard document === self.document, let link else { return false }
        open(link, generation: generation)
        return true
    }

    /// Öffnet einen Link: im Dokument als Sprung, eine Webadresse nach der Rückfrage.
    func open(_ link: DocumentLink, generation: Int? = nil) {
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

    /// Rechtecke des Treffers `target` im Dokument, leer ohne Treffer.
    private static func rects(of target: SearchTarget?, in document: any OpenedDocument) async -> [CGRect] {
        guard let target else { return [] }
        return await document.textRects(page: target.page, start: target.charStart, count: target.charCount)
    }

    /// Geschütztes PDF: erst ein gemerktes Passwort versuchen, sonst danach fragen.
    private func unlock(
        _ url: URL, accessing: Bool, attempt: Int, session: any DocumentOpener, page: Int,
        settings: ViewSettings?, target: SearchTarget?
    ) async {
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
                let document = try await session.openDocument(at: url, password: saved)
                let rects = await Self.rects(of: target, in: document)
                guard attempt == opening else { return stop() }
                show(
                    document, url: url, accessing: accessing, page: page, settings: settings,
                    target: target, rects: rects)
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
            url: url, accessing: accessing, fingerprint: fingerprint, attempt: attempt,
            page: page, settings: settings, target: target)
        passwordPrompt = PasswordPrompt(fileName: url.lastPathComponent, wrong: false)
    }

    /// Antwort auf die Abfrage. Mit `remember` merkt die App das Passwort, wenn es passt.
    /// Die Abfrage endet sofort, das Öffnen läuft danach.
    func submitPassword(_ password: String, remember: Bool) {
        guard let session, let file = pending else { return }
        openBegan = ContinuousClock.now
        beginOpening(file.url)
        pending = nil
        passwordPrompt = nil
        Task { await self.tryPassword(password, remember: remember, file: file, session: session) }
    }

    private func tryPassword(
        _ password: String, remember: Bool, file: PendingFile, session: any DocumentOpener
    ) async {
        do {
            let document = try await session.openDocument(at: file.url, password: password)
            let rects = await Self.rects(of: file.target, in: document)
            guard file.attempt == opening else { return file.release() }
            show(
                document, url: file.url, accessing: file.accessing, page: file.page,
                settings: file.settings, target: file.target, rects: rects)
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
            onPasswordOpenFailed()
        }
    }

    /// Abfrage abgebrochen: das bisherige Dokument bleibt.
    func cancelPassword() {
        releasePending()
    }

    /// Abstand über dem Treffer, wenn ein Dokument an ihm öffnet, in Punkten der Seite.
    static let hitMargin: CGFloat = 24

    private func show(
        _ document: any OpenedDocument, url: URL, accessing: Bool, page: Int, settings: ViewSettings?,
        target: SearchTarget? = nil, rects: [CGRect] = []
    ) {
        // Die Stelle des bisherigen Dokuments, falls seit dem Beginn gescrollt wurde.
        flush()
        // Eine andere Datei in der Hälfte schließt die bisherige (#49).
        let left = filePath == url.standardizedFileURL.path ? nil : leaveFile()
        releaseAccess()
        accessedURL = accessing ? url : nil
        self.document = document
        fileName = url.lastPathComponent
        filePath = url.standardizedFileURL.path
        file = FileRef(
            bookmark: Self.bookmark(of: url), name: url.lastPathComponent, path: url.standardizedFileURL.path)
        missingFile = nil
        missingReason = nil
        outline = .idle
        bookmarkToRename = nil
        resetNavigation()
        thumbnails.setDocument(document)
        openStarted = openBegan
        sharpStarted = openBegan
        openBegan = nil
        let path = url.standardizedFileURL.path
        let stored = readingStore?.position(for: path)?.clamped(pageCount: document.pageSizes.count)
        highlight = nil
        list.reset()
        // Nur eine neu gewählte Datei öffnet an der gemerkten Stelle; mit Treffer oder Vorgabe
        // ist die Stelle beim Öffnen keine Lesestelle (#40).
        markups.setDocument(
            document, url: url, localPlace: stored != nil, opensAtLocalPlace: target == nil && settings == nil && stored != nil)
        if let left { embed(left) }
        if let target {
            // Treffer der Suche: seine Seite statt der Lesestelle, knapp vor dem Treffer in
            // Leserichtung; Ansicht und Zoom aus der Lesestelle, ohne sie die Ansicht der Hälfte.
            let start = min(max(target.page, 0), max(document.pageSizes.count - 1, 0))
            if let stored {
                self.settings = stored.settings
            } else {
                self.settings.zoom = ViewSettings.defaultZoom(for: self.settings.mode)
            }
            // Die Stelle misst entlang der Achse der Ansicht wie die Lesestelle: senkrecht die
            // Oberkante in Höhen, fortlaufend horizontal die linke Kante in Breiten der Seite.
            let horizontal = self.settings.mode.axis == .horizontal
            let size = document.pageSizes.indices.contains(start) ? document.pageSizes[start] : .zero
            let length = horizontal ? size.width : size.height
            var offset: CGFloat = 0
            if let first = rects.first, length > 0 {
                let value = ((horizontal ? first.minX : first.minY) - Self.hitMargin) / length
                offset = value.isFinite ? min(max(value, 0), 1) : 0
            }
            position = (start, offset)
            currentPage = start
            if !rects.isEmpty, start == target.page { highlight = PageHighlight(page: start, rects: rects) }
        } else if settings == nil, let stored {
            // Neu gewählte Datei: die gemerkte Lesestelle samt Ansicht und Zoom.
            position = (stored.page, stored.offset)
            currentPage = stored.page
            lastSaved = (path, stored)
            self.settings = stored.settings
        } else {
            // Mit Vorgabe (Wiederherstellen, Teilen, Tab in neuem Fenster) gelten deren Seite
            // und Ansicht; die Stelle in der Seite kommt aus der Lesestelle derselben Seite,
            // wenn sie entlang derselben Achse gemessen ist (Höhen bzw. Breiten der Seite).
            let start = min(max(page, 0), max(document.pageSizes.count - 1, 0))
            let axis = (settings ?? self.settings).mode.axis
            let reuse = stored.map { $0.page == start && $0.settings.mode.axis == axis } ?? false
            position = (start, reuse ? stored?.offset ?? 0 : 0)
            currentPage = start
            if let settings {
                self.settings = settings
            } else {
                // Die Ansicht bleibt, der Zoom geht auf ihren Standard.
                self.settings.zoom = ViewSettings.defaultZoom(for: self.settings.mode)
            }
        }
        openedAt = (position.page, position.offset, self.settings.mode)
        awaitingFirstReport = true
        updateReadingPages()
        // Das Einbetten beim Schließen hat die Datei ersetzt, während sie öffnete (#49): Offen
        // ist vielleicht noch die alte Fassung.
        let outdated = rewrittenWhileOpening
        openingPath = nil
        rewrittenWhileOpening = false
        onShow()
        if outdated { Task { await self.reopen() } }
    }

    private func beginOpening(_ url: URL) {
        openingPath = url.standardizedFileURL.path
        rewrittenWhileOpening = false
    }

    // MARK: Einbetten beim Schließen (#49)

    /// Die Hälfte gibt ihre Datei ab: was danach einzubetten ist, nil, wenn eine andere Hälfte
    /// sie noch zeigt (dann bettet erst das letzte Schließen ein) oder die Datei kein Dokument
    /// einer Bibliothek ist.
    private func leaveFile() -> (job: AutoEmbedJob, path: String)? {
        guard document != nil, let filePath, let job = markups.autoEmbedJob(),
            !Self.halves.allObjects.contains(where: {
                $0 !== self && $0.document != nil && $0.filePath == filePath
            })
        else { return nil }
        return (job, filePath)
    }

    /// Bettet ein, was `leaveFile` gab, sobald geschrieben ist, was das Schließen noch schreibt.
    private func embed(_ left: (job: AutoEmbedJob, path: String)) {
        var job = left.job
        job.pending = markups.pendingWrites
        autoEmbedder.submit(job, path: left.path)
    }

    /// Die App wird beendet: reicht das offene Dokument ein, ohne es zu schließen. Zeigen es
    /// mehrere Hälften, läuft es einmal, nach dem Schreiben aller. Notiz und Textfeld
    /// schließen dabei über ihre Reihe, damit nichts Älteres ihren Text überholt.
    private func embedBeforeQuitting() {
        autoEmbedder.hold(markups.pendingWrites)
        guard document != nil, let filePath, let job = markups.autoEmbedJob() else { return }
        markups.closeNote()
        markups.closeTextBox()
        embed((job, filePath))
    }

    private func releasePending() {
        pending?.release()
        pending = nil
        passwordPrompt = nil
    }

    // MARK: Links aus dem Export (#45)

    /// So lange leuchtet eine Annotation nach einem Link auf.
    static let flashDuration: Duration = .milliseconds(1500)

    /// Springt nach einem Link zur Annotation `annotation` (UUID) an ihre heutige Stelle und
    /// lässt sie kurz aufleuchten (docs/app.md, Abschnitt „Links aus dem Export“). Ein
    /// Lesezeichen springt an seine Seite. Ist sie verwaist, gilt die Seite `fallbackPage`
    /// (ab 0) aus dem Link, und die Liste der Verwaisten geht auf; ohne sie gilt nur die Seite.
    func reveal(annotation: String?, fallbackPage: Int?) async {
        if let annotation {
            let path = filePath
            await markups.whenLoaded()
            // Hat die Hälfte inzwischen ein anderes Dokument, gilt der Link nicht mehr.
            guard filePath == path else { return }
            let key = Self.linkKey(annotation)
            if let item = markups.markups.first(where: { Self.linkKey($0.id) == key }) {
                go(page: item.page, top: max(0, MarkupModel.top(of: item) - MarkupListModel.jumpMargin))
                flash(item)
                return
            }
            if let bookmark = markups.bookmarks.first(where: { Self.linkKey($0.id) == key }) {
                go(page: bookmark.page, top: nil)
                return
            }
            if markups.orphans.contains(where: { Self.linkKey($0.id) == key }) {
                if let fallbackPage { go(page: fallbackPage, top: nil) }
                markups.showsOrphans = true
                return
            }
        }
        if let fallbackPage { go(page: fallbackPage, top: nil) }
    }

    /// Springt für einen Link an `page` und `top`: Die Kachelansicht, die schon steht, folgt
    /// dem Sprung; eine, die erst mit dem Wechsel des Tabs entsteht, verwirft Sprünge von
    /// vorher und beginnt an der Stelle, die hier mit gesetzt wird.
    private func go(page: Int, top: CGFloat?) {
        guard let document, document.pageSizes.indices.contains(page) else { return }
        let horizontal = settings.mode.axis == .horizontal
        let size = document.pageSizes[page]
        let length = horizontal ? size.width : size.height
        var offset: CGFloat = 0
        if let top, !horizontal, length > 0 {
            offset = min(max(top / length, 0), 1)
        }
        position = (page, offset)
        currentPage = page
        jump(page: page, top: top)
    }

    /// Kennung einer Annotation ohne `urn:uuid:`, klein, wie Links sie nennen.
    static func linkKey(_ id: String) -> String {
        let lower = id.lowercased()
        return lower.hasPrefix("urn:uuid:") ? String(lower.dropFirst(9)) : lower
    }

    /// Lässt `item` kurz in der Farbe eines Treffers aufleuchten.
    private func flash(_ item: MarkupItem) {
        let rects: [CGRect]
        if let bounds = item.inkBounds {
            rects = [bounds]
        } else if let geometry = item.geometry {
            rects = [geometry.bounds()]
        } else {
            rects = item.corners.map(\.bounds)
        }
        guard !rects.isEmpty else { return }
        let shown = PageHighlight(page: item.page, rects: rects)
        highlight = shown
        Task { [weak self] in
            try? await Task.sleep(for: Self.flashDuration)
            if self?.highlight == shown { self?.highlight = nil }
        }
    }

    // MARK: Export

    /// Ob „Exportieren…“ geht: Dokument offen und etwas zu exportieren (#42).
    var canExportMarkdown: Bool { document != nil && markups.canExport }

    /// Das Modell des Sheets „Exportieren“ für das offene Dokument; nil, wenn es
    /// nichts zu exportieren gibt. Ein Fehler beim Lesen steht als Meldung der Markierungen da.
    func markdownExport(
        templates: any ExportTemplateStore, defaults: UserDefaults = .standard, today: Date = .now
    ) async -> MarkdownExportModel? {
        guard canExportMarkdown, let fileName else { return nil }
        let day = today.formatted(Date.ISO8601FormatStyle(timeZone: .current).year().month().day().dateSeparator(.dash))
        let now = today.formatted(Date.ISO8601FormatStyle())
        do throws(MarkupFailure) {
            guard let source = try await markups.markdownSource(file: fileName, today: day, now: now) else { return nil }
            return MarkdownExportModel(source: source, templates: templates, defaults: defaults)
        } catch {
            markups.message = error.message
            return nil
        }
    }

    // MARK: Einbetten (#48)

    /// Ob „In PDF schreiben…“ geht: ein Dokument, dessen Markierungen sich einbetten lassen.
    var canEmbed: Bool { document != nil && markups.canEmbed }

    /// Ob „Einbettung zurücknehmen“ geht: nur auf dem Einbett-Gerät mit einer Einbettung.
    var canUndoEmbedding: Bool { canEmbed && markups.canUndoEmbedding }

    /// Das Modell des Dialogs „In PDF schreiben“; nil, wenn es nichts einzubetten gibt. Ein
    /// Fehler beim Lesen steht als Meldung der Markierungen da.
    func embedModel() async -> EmbedModel? {
        guard canEmbed, let fileName, filePath != nil else { return nil }
        let markups = markups
        do throws(MarkupFailure) {
            let info = try await markups.embedInfo()
            return EmbedModel(
                info: info, fileName: fileName,
                embed: { [weak self] target, allowSigned throws(MarkupFailure) -> EmbedResult in
                    switch target {
                    case .original:
                        guard try await markups.embedOriginal() > 0 else { return .nothing }
                        self?.announceRewrite()
                        return .original
                    case .copy:
                        return try await Self.embeddedCopy(markups: markups, allowSigned: allowSigned)
                    }
                },
                switchDevice: { () throws(MarkupFailure) -> EmbedInfo in try await markups.becomeEmbedDevice() },
                undo: { [weak self] () throws(MarkupFailure) -> EmbedUndone in
                    guard let self else { throw .notMarkable }
                    return try await self.takeEmbeddingBack()
                },
                switchAutoEmbed: { on throws(MarkupFailure) in try await markups.setAutoEmbed(on) })
        } catch {
            markups.message = error.embedMessage
            return nil
        }
    }

    /// Die Bytes der Kopie mit den Markierungen, über eine Datei im temporären Ordner. Ohne
    /// etwas zu ändern legt der Kern keine Datei an: dann `.nothing`.
    private static func embeddedCopy(
        markups: MarkupModel, allowSigned: Bool
    ) async throws(MarkupFailure) -> EmbedResult {
        let temp = FileManager.default.temporaryDirectory
            .appending(path: "amiscara-annotate-\(UUID().uuidString).pdf")
        defer { try? FileManager.default.removeItem(at: temp) }
        guard try await markups.embedCopy(to: temp.path, allowSigned: allowSigned) > 0 else { return .nothing }
        do {
            return .copy(try Data(contentsOf: temp))
        } catch {
            throw .failed(error.localizedDescription)
        }
    }

    /// Nimmt die letzte Einbettung ins Original zurück und öffnet die Datei neu; ein Fehler
    /// steht als Meldung der Markierungen da.
    func undoEmbedding() async {
        guard canUndoEmbedding else { return }
        do throws(MarkupFailure) {
            if try await takeEmbeddingBack() == .nothing { markups.message = EmbedUndone.nothingMessage }
        } catch {
            markups.message = error.embedMessage
        }
    }

    /// Nimmt die letzte Einbettung zurück und meldet jeder Hälfte mit der Datei, sie neu zu
    /// öffnen, wenn sich die Datei geändert hat; für Menü und Sheet.
    private func takeEmbeddingBack() async throws(MarkupFailure) -> EmbedUndone {
        let undone = try await markups.undoEmbedding()
        if undone != .nothing { announceRewrite() }
        return undone
    }

    /// Meldet jeder Hälfte mit dieser Datei, auch dieser, dass sie neu zu öffnen ist.
    private func announceRewrite() {
        guard let filePath else { return }
        NotificationCenter.default.post(name: Self.fileRewritten, object: filePath)
    }

    /// Öffnet die offene Datei neu, an derselben Seite in derselben Ansicht: nach dem
    /// Einbetten oder Zurücknehmen ist sie eine neue Fassung.
    func reopen() async {
        guard document != nil, let filePath else { return }
        let url = accessedURL ?? URL(fileURLWithPath: filePath)
        await open(url, page: currentPage, settings: settings)
    }

    // MARK: Seitenleiste

    /// Springt auf `page`, mit `top` (Punkte der Seite) an diese Stelle; eine Seite, die es
    /// nicht gibt, ändert nichts. Der Sprung kommt wie ein Link in den Verlauf für Zurück.
    func jump(page: Int, top: CGFloat? = nil) {
        guard (0..<pageCount).contains(page) else { return }
        navigate(.follow(CanvasLocation(page: page, top: top)))
    }

    /// Springt zur Annotation einer Zeile der Liste, mit Zurück-Verlauf; sie wird nicht
    /// ausgewählt, damit kein Menü über der Seite aufgeht.
    func show(_ row: MarkupListModel.Row) {
        jump(page: row.page, top: row.top)
        markups.shown(fromList: row.id)
    }

    /// Der Name eines neuen Lesezeichens auf `page`: der Abschnitt des Inhaltsverzeichnisses,
    /// in dem die Seite liegt, sonst „Seite N“.
    func bookmarkName(page: Int) async -> String {
        await loadOutline()
        // Lädt es gerade für den Reiter „Inhalt“, kurz warten statt gleich „Seite N“ zu nehmen.
        let deadline = ContinuousClock.now + Self.outlineWait
        while outline == .loading, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
        guard case .loaded(let outline) = outline else { return Self.bookmarkName(page: page, outline: nil) }
        return Self.bookmarkName(page: page, outline: outline)
    }

    /// So lange wartet der Name eines neuen Lesezeichens höchstens auf das Inhaltsverzeichnis.
    static let outlineWait: Duration = .seconds(2)

    /// Der Abschnitt aus `outline`, in dem `page` liegt, sonst „Seite N“.
    static func bookmarkName(page: Int, outline: Outline?) -> String {
        let title = outline?.current(page: page)?.title.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return title.isEmpty ? String(localized: "Seite \(page + 1)") : title
    }

    /// Setzt auf der aktuellen Seite ein Lesezeichen oder entfernt das, das sie hat (⌘D und
    /// Knopf der Werkzeugleiste). Ein neues lässt sich gleich umbenennen.
    @discardableResult
    func toggleBookmark() async -> BookmarkItem? {
        guard document != nil, markups.canMark else { return nil }
        if let existing = markups.bookmark(onPage: currentPage) {
            await markups.deleteAnnotation(existing.id)
            return nil
        }
        return await addBookmark()
    }

    /// Setzt auf der aktuellen Seite ein Lesezeichen, wenn sie noch keins hat („+“ im Reiter),
    /// benannt nach dem Abschnitt des Inhaltsverzeichnisses; der Name lässt sich gleich ändern.
    @discardableResult
    func addBookmark() async -> BookmarkItem? {
        guard let document, markups.canMark else { return nil }
        let page = currentPage
        guard markups.bookmark(onPage: page) == nil else { return nil }
        let name = await bookmarkName(page: page)
        // Während der Name gesucht wurde, kam vielleicht eins dazu, oder die Hälfte zeigt ein
        // anderes Dokument: dann nicht in dieses schreiben.
        guard document === self.document, markups.bookmark(onPage: page) == nil else { return nil }
        let created = await markups.toggleBookmark(page: page, name: name)
        if let created { bookmarkToRename = created }
        return created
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

    /// Meldung der Kachelansicht: Lesestelle (Seite vorn im Ausschnitt, vordere Kante in ihr).
    /// Gespeichert wird `saveDelay` nach der letzten Meldung.
    /// Eine späte Meldung eines vorigen Dokuments (`from`) zählt nicht.
    func positionChanged(page: Int, offset: CGFloat, from document: any OpenedDocument) {
        guard document === self.document else { return }
        if let started = openStarted {
            openStarted = nil
            Self.readingLogger.info("Lesestelle nach \(Self.milliseconds(since: started)) ms")
        }
        position = (page, offset)
        if awaitingFirstReport {
            awaitingFirstReport = false
            if openedAt != nil { openedAt = (page, offset, settings.mode) }
        }
        scheduleSave()
    }

    /// Speichert die Lesestelle und eine getippte Notiz sofort, etwa wenn die App in den
    /// Hintergrund geht; mit `wait` stehen sie danach in der Datei (beim Beenden der App).
    func flush(wait: Bool = false) {
        saveTask?.cancel()
        saveTask = nil
        save(wait: wait, final: true)
        markups.flushNote(wait: wait)
        // Was noch ins Log geht, hält das Beenden und auf dem iPad die App im Hintergrund (#328).
        autoEmbedder.hold(markups.pendingWrites)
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

    /// Merkt die Stelle in `reading.json` und gibt sie an die Markierungen für die Lesestelle
    /// über alle Geräte (#40); `final` beim Verlassen des Dokuments, der Kern entscheidet, ob
    /// eine Zeile entsteht.
    private func save(wait: Bool = false, final: Bool = false) {
        guard document != nil, let path = filePath else { return }
        let place = ReadingPlace(page: position.page, offset: position.offset, settings: settings)
        if let openedAt, openedAt.page == position.page, abs(openedAt.offset - position.offset) < ReadingPlace.offsetStep,
            openedAt.mode == settings.mode
        {
            // Seit dem Öffnen nicht bewegt: nur beim Verlassen, und nur unter Bedingungen.
            if final { markups.saveReading(place, final: true, wait: wait, moved: false) }
        } else {
            openedAt = nil
            markups.saveReading(place, final: final, wait: wait)
        }
        guard let readingStore else { return }
        if let lastSaved, lastSaved.path == path, lastSaved.place == place {
            // Schon angestoßen, vielleicht aber noch nicht geschrieben.
            if wait { readingStore.waitForPendingSaves() }
            return
        }
        lastSaved = (path, place)
        readingStore.save(place, for: path, wait: wait)
    }

    /// Gibt den Markierungen die Seiten, die die Hälfte zeigt: in der Doppelseite beide der
    /// Zeile, damit eine angebotene Lesestelle auf der Seite daneben nicht stehen bleibt (#40).
    private func updateReadingPages() {
        let spreads = TileLayout.spreads(pageCount: pageCount, mode: settings.mode, coverAlone: settings.coverAlone)
        let shown = spreads.first { $0.contains(currentPage) } ?? [currentPage]
        let pages = Set(shown)
        if markups.readingPages != pages { markups.readingPages = pages }
        // Weitergeblättert: Tasten und Befehle sollen nicht einer Auswahl gelten, die keiner sieht.
        if settings.mode.isPaged, let selection = markups.selection, !pages.contains(selection.page) {
            markups.clearSelection()
        }
    }

    /// Springt an die Lesestelle eines anderen Geräts (#40): auf ihre Seite, senkrecht in
    /// beiden Ansichten auch an die Stelle in der Seite; der Sprung kommt in den Verlauf für
    /// Zurück. Ansicht und Zoom bleiben.
    func continueReading(at place: SyncedReadingPlace) {
        guard let document, !document.pageSizes.isEmpty else { return }
        let page = min(max(place.page, 0), document.pageSizes.count - 1)
        let vertical = settings.mode.axis == .vertical && place.mode?.axis == .vertical
        let top = vertical && place.offset > 0 ? place.offset * document.pageSizes[page].height : nil
        jump(page: page, top: top)
    }

    /// Meldung der Kachelansicht: Die erste sichtbare Seite ist scharf, alle ihre Kacheln
    /// in der Skala des Zooms sind da. Einmal je Öffnen „Erste Seite scharf nach N ms“ ab
    /// dem Beginn des Öffnens; eine Meldung eines vorigen Dokuments (`from`) zählt nicht.
    /// true, wenn diese Meldung den Eintrag geschrieben hat.
    @discardableResult
    func firstPageSharp(from document: any OpenedDocument) -> Bool {
        guard document === self.document, let started = sharpStarted else { return false }
        sharpStarted = nil
        Self.readingLogger.info("Erste Seite scharf nach \(Self.milliseconds(since: started)) ms")
        return true
    }

    /// Ganze Millisekunden seit `start`, für die Einträge im Log `reading`.
    private static func milliseconds(since start: ContinuousClock.Instant) -> Int64 {
        let elapsed = start.duration(to: .now).components
        return elapsed.seconds * 1000 + elapsed.attoseconds / 1_000_000_000_000_000
    }

    /// Eine Geste hat den Zoom gesetzt.
    func userZoomed(_ zoom: CGFloat) {
        settings.zoom = .free(zoom)
        self.zoom = zoom
    }

    /// Hälfte schließt: Dokument und Dateizugriff freigeben. Mit `moving` zieht das Dokument
    /// nur in ein anderes Fenster um; das zählt nicht als Schließen (#49).
    func close(moving: Bool = false) {
        flush()
        let left = moving ? nil : leaveFile()
        opening += 1
        document = nil
        fileName = nil
        filePath = nil
        file = nil
        missingFile = nil
        missingReason = nil
        currentPage = 0
        openStarted = nil
        sharpStarted = nil
        highlight = nil
        list.reset()
        markups.setDocument(nil, url: nil)
        if let left { embed(left) }
        resetNavigation()
        outline = .idle
        bookmarkToRename = nil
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
