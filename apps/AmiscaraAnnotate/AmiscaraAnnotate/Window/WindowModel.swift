// Ein Fenster: Tabs und Hälften (WorkspaceState) und je Hälfte ein DocumentModel
// (docs/app.md, Abschnitt „Tabs und Fenster“).
import Foundation
import Observation

@MainActor
@Observable
final class WindowModel {
    private(set) var state: WorkspaceState
    /// Modelle der Hälften, angelegt, sobald ihr Tab das erste Mal vorn ist.
    private(set) var models: [UUID: DocumentModel] = [:]
    /// Meldung zum letzten gescheiterten Öffnen; das bisherige Dokument bleibt. Solange
    /// sie steht, wartet die Reihe der PDFs von außen, damit keine Meldung die andere
    /// verdrängt und keine Abfrage des Passworts neben ihr ansteht.
    var openError: String? {
        didSet { if openError == nil { resumeOpenQueue() } }
    }
    /// Meldung, wenn die Sitzung des Kerns nicht startet; dann lässt sich nichts öffnen.
    let sessionError: String?
    /// Erklärung zu einem Link aus dem Export, der nichts öffnet (#45).
    /// Solange sie steht, wartet die Reihe wie bei `openError`.
    var linkNotice: LinkNotice? {
        didSet { if linkNotice == nil { resumeOpenQueue() } }
    }

    @ObservationIgnored private let session: Result<any DocumentOpener, CoreError>
    @ObservationIgnored private let passwordStore: any PasswordStore
    /// Ablage der Lesestellen für die Modelle der Hälften; ohne (Tests) merkt sich keine.
    @ObservationIgnored private let readingStore: (any ReadingPlaceStore)?
    /// Bibliotheken für die Markierungen der Hälften; ohne gibt es keine.
    @ObservationIgnored private let markupLibraries: (any MarkupLibraries)?
    /// Werkzeugkasten der App; nil in Tests, dann hat jede Hälfte einen im Speicher.
    @ObservationIgnored private let toolBox: ToolBox?
    /// Das Fenster ist zu; ein Öffnen, das danach fertig wird, gibt sein Dokument frei.
    @ObservationIgnored private var closed = false
    /// Meldet jede Datei, die eine Hälfte auf Wunsch des Nutzers zeigt (nicht beim
    /// Wiederherstellen); die Bibliothek merkt sie in „Zuletzt“.
    @ObservationIgnored var onOpened: ((URL) -> Void)?
    /// Modelle, die gerade eine gemerkte Datei wiederherstellen.
    @ObservationIgnored private var restoring: Set<ObjectIdentifier> = []
    /// Ein neues Dokument, das noch auf sein Passwort wartet, bevor es einen Tab bekommt.
    private(set) var pendingOpen: DocumentModel?
    /// Ansicht der aktiven Hälfte beim letzten „Neuer Tab“, für das Öffnen im leeren Tab.
    @ObservationIgnored private var newTabSettings: ViewSettings?
    /// PDFs (Finder, Teilen, Dateien-App) und Links aus dem Export (#45) von außen, die noch
    /// nicht geöffnet sind, in der Reihenfolge ihrer Ankunft.
    @ObservationIgnored private var openQueue: [ExternalOpen] = []
    /// Die Reihe wird gerade abgearbeitet.
    @ObservationIgnored private var draining = false

    /// Der gespeicherte Zustand gilt vor `initialTab` (ein Tab, der aus einem anderen
    /// Fenster gelöst wurde); ohne beides ein leerer Tab.
    init(
        stored: Data?, initialTab: TabState?, session: Result<any DocumentOpener, CoreError>,
        passwordStore: any PasswordStore = KeychainPasswordStore(),
        readingStore: (any ReadingPlaceStore)? = nil,
        markupLibraries: (any MarkupLibraries)? = nil,
        toolBox: ToolBox? = nil
    ) {
        self.markupLibraries = markupLibraries
        self.toolBox = toolBox
        self.session = session
        self.passwordStore = passwordStore
        self.readingStore = readingStore
        if case .failure(let error) = session {
            sessionError = DocumentModel.message(for: error)
        } else {
            sessionError = nil
        }
        if stored != nil {
            state = WorkspaceState.decode(stored)
        } else if let initialTab {
            state = WorkspaceState(tab: initialTab)
        } else {
            state = WorkspaceState()
        }
        loadActiveTab()
    }

    var activeTab: TabState { state.active }

    /// Modell der aktiven Hälfte, nil in einem leeren Tab.
    var activeModel: DocumentModel? { models[activeTab.active.id] }

    /// Titel einer Hälfte: Dateiname, ohne Datei nil.
    func title(of pane: PaneState) -> String? {
        models[pane.id]?.fileName ?? pane.file?.name
    }

    /// Titel eines Tabs: die Namen seiner Hälften mit „ | “, leer „Neuer Tab“.
    func title(of tab: TabState) -> String {
        let names = tab.panes.compactMap(title(of:))
        return names.isEmpty ? String(localized: "Neuer Tab") : names.joined(separator: " | ")
    }

    // MARK: Tabs

    func select(_ tab: UUID) {
        state.select(tab)
        loadActiveTab()
    }

    func selectNext() {
        state.selectNext()
        loadActiveTab()
    }

    func selectPrevious() {
        state.selectPrevious()
        loadActiveTab()
    }

    func newTab() {
        newTabSettings = activeModel?.settings ?? newTabSettings
        state.newTab()
    }

    func closeTab(_ tab: UUID) -> WorkspaceState.CloseResult {
        let result = state.closeTab(tab)
        sync()
        return result
    }

    /// Ziehen in der Tableiste: `tab` nimmt den Platz von `target` ein.
    func moveTab(_ tab: UUID, onto target: UUID) {
        guard let source = state.tabs.firstIndex(where: { $0.id == tab }),
            let destination = state.tabs.firstIndex(where: { $0.id == target }), source != destination
        else { return }
        state.moveTab(from: source, to: destination)
    }

    /// Nimmt `tab` mit Seiten und Ansichten heraus, für ein neues Fenster.
    func detachTab(_ tab: UUID) -> TabState? {
        state = current
        let detached = state.detachTab(tab)
        sync(moving: true)
        return detached
    }

    // MARK: Öffnen

    /// „Öffnen…“: eine schon offene Datei kommt nach vorn, sonst öffnet sie im leeren
    /// aktiven Tab oder in einem neuen.
    func open(_ url: URL) async {
        let path = url.standardizedFileURL.path
        if let pane = state.allPanes.first(where: { $0.file?.path == path }) {
            await reopen(pane, with: url)
            return
        }
        guard case .success = session, !closed else { return }
        // Ein neuer Tab übernimmt die Ansicht der aktiven Hälfte (nach ⌘T die davor).
        let mode = activeModel?.settings ?? newTabSettings ?? ViewSettings()
        let model = newModel(settings: ViewSettings(mode: mode.mode, coverAlone: mode.coverAlone))
        // Bis das Dokument offen ist (`shown`), gehört das Modell zu keinem Tab.
        pendingOpen?.close()
        pendingOpen = model
        let opened = await model.open(url)
        guard !closed else {
            model.close()
            return
        }
        // Ein geschütztes PDF wartet auf das Passwort, danach meldet `shown` es.
        guard model.passwordPrompt == nil else { return }
        if pendingOpen === model { pendingOpen = nil }
        // Hat „Öffnen…“ die Reihe aufgehalten, geht sie danach weiter; erst nach einer
        // Meldung, damit die Reihe sie sieht und wartet.
        defer { resumeOpenQueue() }
        guard !opened else { return }
        if !closed { openError = model.openError }
        model.close()
    }

    /// PDF von außen: öffnet wie „Öffnen…“, mehrere der Reihe nach. Ein neues Dokument,
    /// das noch keinen Tab hat (etwa ein geschütztes vor und während der Prüfung seines
    /// Passworts), hält die Reihe an, sonst schlösse das nächste Öffnen es; ebenso eine
    /// Meldung, bis der Nutzer sie bestätigt.
    func openExternal(_ url: URL) {
        guard url.isFileURL, !closed else { return }
        openQueue.append(.file(url))
        resumeOpenQueue()
    }

    /// So lange wartet ein Link höchstens auf einen Tab, der seine Datei wiederherstellt.
    static let linkRestoreWait: Duration = .seconds(10)

    /// Ein Link aus dem Export (#45, docs/app.md, Abschnitt „Links aus dem Export“): öffnet
    /// das Dokument wie „Öffnen…“ (ein offener Tab kommt nach vorn) und springt an die
    /// Annotation; nil ist ein Link, den die App nicht lesen kann. Kommt in dieselbe Reihe
    /// wie PDFs von außen, damit ein Link weder eine wartende Abfrage des Passworts noch ein
    /// laufendes Öffnen oder eine Meldung verdrängt.
    func openLink(_ link: AnnotationLink?) {
        guard !closed else { return }
        openQueue.append(.link(link))
        resumeOpenQueue()
    }

    /// Folgt einem Link aus der Reihe. Fragt das Dokument nach einem Passwort, öffnet es nach
    /// der Eingabe an seiner Lesestelle, ohne Sprung zur Annotation.
    private func followLink(_ link: AnnotationLink?) async {
        guard !closed else { return }
        guard let link else {
            linkNotice = .invalid
            return
        }
        guard let markupLibraries else {
            linkNotice = .unknownLibrary
            return
        }
        switch await markupLibraries.resolve(link) {
        case .document(let url, let annot, let page):
            await open(url)
            let path = url.standardizedFileURL.path
            // Ein Tab, der die Datei gerade wiederherstellt (Kaltstart), wird erst noch fertig.
            // Eine Abfrage des Passworts, eine Meldung oder eine fehlende Datei beenden das
            // Warten sofort: dann gibt es keinen Sprung (docs/app.md, Grenzen).
            let deadline = ContinuousClock.now + Self.linkRestoreWait
            while !closed, activeModel?.filePath != path, activeModel?.document == nil,
                passwordModel == nil, openError == nil, activeModel?.missingFile == nil,
                ContinuousClock.now < deadline
            {
                try? await Task.sleep(for: .milliseconds(20))
            }
            guard !closed, passwordModel == nil, let model = activeModel, model.filePath == path else { return }
            await model.reveal(annotation: annot, fallbackPage: page.map { $0 - 1 })
        case .unknownLibrary: linkNotice = .unknownLibrary
        case .missingDocument(let name): linkNotice = .missingDocument(name)
        case .unreachable(let name): linkNotice = .unreachable(name)
        case .single: linkNotice = .single
        case .downloading(let name): linkNotice = .downloading(name)
        case .failed(let message): linkNotice = .failed(message)
        }
    }

    /// Setzt die Reihe fort, wenn sie nicht schon läuft.
    private func resumeOpenQueue() {
        guard !draining, !closed, !openQueue.isEmpty else { return }
        draining = true
        Task { await drainOpenQueue() }
    }

    /// Öffnet die Reihe nacheinander, bis sie leer ist, das Fenster schließt, ein neues
    /// Dokument noch keinen Tab hat oder eine Meldung steht.
    private func drainOpenQueue() async {
        while !closed, !openQueue.isEmpty, pendingOpen == nil, openError == nil, linkNotice == nil {
            switch openQueue.removeFirst() {
            case .file(let url): await open(url)
            case .link(let link): await followLink(link)
            }
        }
        draining = false
    }

    /// Hälfte oder neues Dokument mit Abfrage des Passworts, das die aktive Hälfte zeigt.
    var passwordModel: DocumentModel? {
        if let pendingOpen, pendingOpen.passwordPrompt != nil { return pendingOpen }
        if let activeModel, activeModel.passwordPrompt != nil { return activeModel }
        return nil
    }

    /// Abfrage abgebrochen: ein neues Dokument bekommt keinen Tab, eine Hälfte behält
    /// ihr bisheriges Dokument.
    func cancelPassword(_ model: DocumentModel) {
        model.cancelPassword()
        guard model === pendingOpen else {
            if model.document == nil, let pane = models.first(where: { $0.value === model })?.key,
                let name = state.allPanes.first(where: { $0.id == pane })?.file?.name
            {
                // Wiederherstellen ohne Passwort: die Hälfte zeigt die Datei als fehlend.
                model.markMissing(name)
            }
            return
        }
        pendingOpen = nil
        model.close()
        resumeOpenQueue()
    }

    /// Die gewählte Datei ist schon in `pane`: ihr Tab und ihre Hälfte kommen nach vorn.
    /// Ist die Hälfte noch nicht geladen oder fehlte ihre Datei, öffnet sie die gewählte
    /// Datei direkt an ihrer Seite, statt über das Lesezeichen.
    private func reopen(_ pane: PaneState, with url: URL) async {
        let existing = models[pane.id]
        guard existing == nil || existing?.missingFile != nil, !closed else {
            activate(pane.id)
            return
        }
        let model = existing ?? newModel(settings: pane.settings)
        let page = existing?.currentPage ?? pane.page
        let settings = existing?.settings ?? pane.settings
        models[pane.id] = model
        restoring.remove(ObjectIdentifier(model))
        activate(pane.id)
        await load(url, into: model, pane: pane.id, page: page, settings: settings)
    }

    /// Ordner-Knopf einer Hälfte, „PDF öffnen“ nach einer fehlenden Datei und Öffnen aus
    /// der Bibliothek: ersetzt deren Datei; mit `target` an einem Treffer der Suche.
    func replace(_ pane: UUID, with url: URL, target: SearchTarget? = nil) async {
        guard !closed, let model = models[pane] ?? makeModel(for: pane) else { return }
        // Gewählt, nicht wiederhergestellt: zählt für „Zuletzt“.
        restoring.remove(ObjectIdentifier(model))
        await load(url, into: model, pane: pane, page: target?.page ?? 0, settings: nil, target: target)
    }

    /// Öffnet `url` im Modell einer Hälfte; scheitert es ohne Dokument, zeigt die Hälfte
    /// die Datei als fehlend.
    private func load(
        _ url: URL, into model: DocumentModel, pane: UUID, page: Int, settings: ViewSettings?,
        target: SearchTarget? = nil
    ) async {
        let opened = await model.open(url, page: page, settings: settings, target: target)
        guard !closed else {
            model.close()
            return
        }
        guard opened else {
            // Ein geschütztes PDF wartet auf das Passwort, danach meldet `shown` es.
            guard model.passwordPrompt == nil else { return }
            if let error = model.openError {
                openError = error
                model.openError = nil
            }
            if model.document == nil { model.markMissing(url.lastPathComponent) }
            return
        }
        state.update(pane) { $0.file = model.file }
    }

    // MARK: Hälften

    func activate(_ pane: UUID) {
        state.activate(pane)
        loadActiveTab()
    }

    func split(_ axis: SplitAxis) {
        state = current
        state.split(axis)
        loadActiveTab()
    }

    func unsplit() {
        state.unsplit()
        sync()
    }

    func closePane(_ pane: UUID) {
        state.closePane(pane)
        sync()
    }

    func setFraction(_ fraction: Double) {
        state.setFraction(fraction)
    }

    // MARK: Speichern

    /// Zustand mit Seite, Ansicht und Datei aus den Modellen.
    var current: WorkspaceState {
        var current = state
        for (id, model) in models {
            current.update(id) { pane in
                pane.page = model.currentPage
                pane.settings = model.settings
                if let file = model.file { pane.file = file }
            }
        }
        return current
    }

    /// Für `SceneStorage`, ohne Hälften ohne Lesezeichen.
    var snapshot: Data { current.encoded() }

    // MARK: Modelle

    /// Legt die Modelle des aktiven Tabs an und stellt ihre Dateien wieder her; die
    /// übrigen Tabs folgen, wenn sie das erste Mal vorn sind.
    private func loadActiveTab() {
        for pane in activeTab.panes where models[pane.id] == nil && pane.file != nil {
            _ = makeModel(for: pane.id)
        }
    }

    /// Neues Modell für `pane`; hat die Hälfte eine Datei, wird sie wiederhergestellt.
    private func makeModel(for paneID: UUID) -> DocumentModel? {
        guard !closed, let pane = state.allPanes.first(where: { $0.id == paneID }) else { return nil }
        let model = newModel(settings: pane.settings)
        model.currentPage = pane.page
        models[paneID] = model
        if let file = pane.file {
            restoring.insert(ObjectIdentifier(model))
            Task {
                await model.restore(file, page: pane.page, settings: pane.settings)
                if closed { model.close() }
            }
        }
        return model
    }

    /// Neues Modell, dessen offenes Dokument `shown` meldet.
    private func newModel(settings: ViewSettings) -> DocumentModel {
        let model = DocumentModel(
            session: session, settings: settings, passwordStore: passwordStore, readingStore: readingStore,
            markupLibraries: markupLibraries, toolBox: toolBox)
        model.onShow = { [weak self, weak model] in
            guard let self, let model else { return }
            self.shown(model)
        }
        model.onPasswordOpenFailed = { [weak self, weak model] in
            guard let self, let model else { return }
            self.passwordOpenFailed(model)
        }
        return model
    }

    /// Ein neues Dokument ließ sich auch mit Passwort nicht öffnen (etwa weil die Datei
    /// inzwischen fehlt): kein Tab, die Meldung kommt, die Reihe geht weiter.
    private func passwordOpenFailed(_ model: DocumentModel) {
        guard !closed, model === pendingOpen else { return }
        pendingOpen = nil
        openError = model.openError
        model.close()
        resumeOpenQueue()
    }

    /// Ein Modell hat ein Dokument geöffnet, auch nach der Abfrage des Passworts: ein
    /// neues bekommt seinen Tab, eine Hälfte übernimmt Datei, Lesezeichen und Pfad.
    private func shown(_ model: DocumentModel) {
        guard !closed else { return }
        guard let file = model.file else { return }
        if restoring.remove(ObjectIdentifier(model)) == nil {
            onOpened?(URL(fileURLWithPath: file.path))
        }
        if model === pendingOpen {
            pendingOpen = nil
            let result = state.open(file, page: model.currentPage, settings: model.settings)
            if result.existing {
                model.close()
            } else {
                models[result.pane]?.close()
                models[result.pane] = model
            }
            loadActiveTab()
            resumeOpenQueue()
        } else if let pane = models.first(where: { $0.value === model })?.key {
            state.update(pane) { $0.file = file }
        }
    }

    /// Modelle von Hälften, die es nicht mehr gibt, schließen; den aktiven Tab laden. Mit
    /// `moving` ziehen sie in ein neues Fenster um.
    private func sync(moving: Bool = false) {
        let ids = Set(state.allPanes.map(\.id))
        for (id, model) in models where !ids.contains(id) {
            restoring.remove(ObjectIdentifier(model))
            model.close(moving: moving)
            models[id] = nil
        }
        loadActiveTab()
    }

    /// Fenster schließt: alle Dokumente und Dateizugriffe freigeben; Seiten und Ansichten
    /// bleiben im Zustand.
    /// Schreibt die Lesestellen aller Hälften sofort und wartet darauf (Hintergrund,
    /// Beenden der App).
    func flushReadingPlaces() {
        for model in models.values { model.flush(wait: true) }
    }

    func close() {
        closed = true
        openQueue = []
        pendingOpen?.close()
        pendingOpen = nil
        state = current
        for model in models.values { model.close() }
        models = [:]
    }
}

/// Warum ein Link aus dem Export nichts öffnet (#45); die App erklärt es, statt einen
/// Fehler zu melden.
enum LinkNotice: Equatable, Sendable {
    case invalid
    case unknownLibrary
    case missingDocument(String)
    case unreachable(String)
    case single
    case downloading(String)
    case failed(String)

    var message: String {
        switch self {
        case .invalid: String(localized: "Der Link ist unvollständig oder beschädigt.")
        case .unknownLibrary:
            String(
                localized: "Der Link führt in eine Bibliothek, die auf diesem Gerät nicht eingerichtet ist. Füge ihren Ordner mit „Bibliothek hinzufügen…“ hinzu, dann öffnet der Link das Dokument."
            )
        case .missingDocument(let name):
            String(localized: "Das Dokument des Links liegt nicht mehr in der Bibliothek „\(name)“.")
        case .unreachable(let name):
            String(localized: "Die Bibliothek „\(name)“ ist gerade nicht erreichbar. Versuche es wieder, wenn ihr Ordner da ist.")
        case .single:
            String(
                localized: "Der Link gehört zu einer Datei außerhalb jeder Bibliothek. Öffne die Datei selbst, dann sind ihre Markierungen da."
            )
        case .downloading(let name):
            String(localized: "Die Datei wird gerade aus iCloud in die Bibliothek „\(name)“ geladen. Öffne den Link gleich noch einmal.")
        case .failed(let message): String(localized: "Der Link ließ sich nicht öffnen: \(message)")
        }
    }
}

/// Etwas von außen, das das Fenster der Reihe nach öffnet.
private enum ExternalOpen {
    case file(URL)
    case link(AnnotationLink?)
}
