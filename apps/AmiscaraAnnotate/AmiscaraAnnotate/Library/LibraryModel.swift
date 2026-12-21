// Zustand der Bibliotheken der App: Ordner, Zugriff, Beobachter, eingelesene PDFs, Laden
// aus iCloud, Favoriten, „Zuletzt“ und wie die Ansicht sortiert (docs/app.md, Abschnitt
// „Bibliothek“).
import Foundation
import Observation
import OSLog

#if os(iOS)
import UIKit
#endif

/// Was in der Seitenleiste gewählt ist.
enum LibrarySelection: Hashable {
    case recent
    case favorites
    case library(String)
    /// Ordner `path` der Bibliothek `id`; er zeigt alle PDFs darunter.
    case folder(id: String, path: String)
}

enum LibraryViewMode: String, CaseIterable {
    case grid
    case list
}

/// Ein Eintrag der Ansicht: ein Dokument einer Bibliothek, eine einzeln geöffnete Datei aus
/// „Zuletzt“ oder ein Favorit bzw. „Zuletzt“ ohne Treffer.
struct CatalogItem: Identifiable, Hashable {
    enum Source: Hashable {
        case document(library: String)
        case single(bookmark: Data)
        /// Favorit oder „Zuletzt“, dessen Datei es in der Bibliothek nicht mehr gibt.
        case missing
        /// Favorit oder „Zuletzt“ einer Bibliothek, die nicht erreichbar ist.
        case unavailable
        /// Favorit oder „Zuletzt“ einer Bibliothek, die gerade eingelesen wird.
        case loading
    }

    let id: String
    let source: Source
    let document: LibraryDocument
    let isFavorite: Bool
    /// Zuletzt auf diesem Gerät geöffnet, ms seit 1970; 0 heißt nie.
    let lastOpenedMs: UInt64
    /// Bibliothek, an der der Favorit hängt; auch bei „Fehlt“, damit er sich entfernen lässt.
    var favoriteLibrary: String? = nil

    var isMissing: Bool { source == .missing }
    /// Lässt sich nicht öffnen: fehlt oder die Bibliothek ist gerade nicht da.
    var isOpenable: Bool { source != .missing && source != .unavailable && source != .loading }
    var libraryID: String? {
        if case .document(let library) = source { return library }
        return nil
    }

    // Werte für die Spalten der Liste.
    var name: String { document.name }
    var size: UInt64 { document.size }
    var modifiedMs: UInt64 { document.modifiedMs }
}

/// Was einen Abgleich der Markierungen ausgelöst hat, für das Log (#35).
enum MarkupRefreshTrigger: String, Sendable {
    /// Der Beobachter hat eine Änderung im Begleitordner gemeldet.
    case report = "Meldung"
    /// Der Takt im Vordergrund (iPad).
    case tick = "Takt"
    /// Nachsehen nach Logs, die noch nicht geladen waren.
    case followUp = "Nachsehen"
    /// Die Bibliothek wurde eingelesen.
    case scan = "Einlesen"
}

/// Ein Abgleich, der wartet, bis der laufende fertig ist.
struct MarkupRefreshRequest {
    var always: Bool
    var trigger: MarkupRefreshTrigger
    var since: ContinuousClock.Instant
}

@MainActor
@Observable
final class LibraryModel: MarkupLibraries {
    /// Zustand einer Bibliothek.
    enum Status: Equatable {
        case loading
        case ready
        /// Ordner nicht aufzulösen, kein Zugriff oder nicht lesbar, mit Grund.
        case unreachable(String)
    }

    struct Entry: Identifiable {
        let id: String
        let name: String
        var url: URL?
        var status: Status
        /// Pfad des Ordners beim letzten Auflösen, laut Regal: Eine Datei darunter gehört zu
        /// dieser Bibliothek, auch solange sie nicht erreichbar ist (#164).
        var knownPath: String?
        var documents: [LibraryDocument] = []
        var folders: [LibraryFolder] = []
    }

    private(set) var libraries: [Entry] = []
    private(set) var favorites: [ShelfFavorite] = []
    private(set) var recent: [ShelfRecent] = []
    /// Zuletzt geöffnet je Bibliothek und Pfad, aus „Zuletzt“.
    private(set) var lastOpened: [String: [String: UInt64]] = [:]
    /// Pfade, deren Laden angestoßen ist und noch läuft, je Bibliothek.
    private(set) var pending: [String: Set<String>] = [:]
    /// Meldung, wenn sich das Regal nicht lesen lässt; dann gibt es keine Bibliotheken.
    private(set) var shelfError: String?
    /// Meldung zur letzten Aktion (Hinzufügen, Öffnen).
    var message: String?
    /// Zuletzt gewählte Auswahl einer Bibliotheksansicht; damit beginnt eine neue (je Hälfte
    /// eigene) Ansicht, auch nach einem Dokument.
    var selection: LibrarySelection?

    var viewMode: LibraryViewMode {
        didSet { defaults.set(viewMode.rawValue, forKey: Self.viewModeKey) }
    }
    var sortKey: LibrarySortKey {
        didSet { defaults.set(sortKey.rawValue, forKey: Self.sortKeyKey) }
    }
    var sortAscending: Bool {
        didSet { defaults.set(sortAscending, forKey: Self.sortAscendingKey) }
    }

    static let viewModeKey = "libraryViewMode"
    static let sortKeyKey = "librarySortKey"
    static let sortAscendingKey = "librarySortAscending"

    @ObservationIgnored private let shelf: (any ShelfStore)?
    @ObservationIgnored private let catalog: any LibraryCatalog
    @ObservationIgnored private let defaults: UserDefaults
    /// Ordner mit laufendem Security-Scoped-Zugriff, je Bibliothek, bis sie entfernt wird.
    @ObservationIgnored private var accessed: [String: URL] = [:]
    /// Zähler je Bibliothek: ein älteres Einlesen überschreibt kein neueres.
    @ObservationIgnored private var scans: [String: Int] = [:]
    /// Bibliotheken mit laufendem Einlesen; je Bibliothek läuft höchstens eins.
    @ObservationIgnored private var scanning: Set<String> = []
    /// Bibliotheken, die nach dem laufenden Einlesen noch einmal dran sind.
    @ObservationIgnored private var rescanQueued: Set<String> = []
    @ObservationIgnored private let watch: (URL, @escaping @Sendable (FolderChange) -> Void) -> any FolderWatching
    @ObservationIgnored private let downloads: any DownloadControl
    /// Laufender Beobachter je Bibliothek mit Ordner.
    @ObservationIgnored private var watchers: [String: any FolderWatching] = [:]
    /// Pfade aus `pending`, die laut Nachsehen da oder weg sind; sie warten weiter, bis das
    /// nächste Einlesen sie liefert, damit sie nicht kurz als nicht geladen erscheinen.
    @ObservationIgnored private var arrived: [String: Set<String>] = [:]
    /// Sieht jede Sekunde nach, solange `pending` nicht leer ist.
    @ObservationIgnored private var polling: Task<Void, Never>?
    @ObservationIgnored private var lifecycle: [any NSObjectProtocol] = []
    /// Öffnet den Index einer Bibliothek (Kennung, Ordner); nil, wenn es keinen gibt.
    @ObservationIgnored private let openIndex: (String, URL) -> (any LibrarySearchIndex)?
    /// Volltextindex je Bibliothek, geöffnet beim ersten Auflösen; ein zweiter würde im Kern
    /// scheitern, weil ein Index nur einen Schreiber hat.
    @ObservationIgnored private var indexes: [String: any LibrarySearchIndex] = [:]
    /// Im Hintergrund (iPad) startet kein Beobachter, auch nicht über eine verspätete Meldung,
    /// und weder Takt noch Nachsehen lesen.
    @ObservationIgnored private var suspended = false
    /// Abstand des Takts, der im Vordergrund die Logs liest, auch wenn kein Beobachter etwas
    /// meldet; nil ohne Takt (#35).
    @ObservationIgnored private let tick: Duration?
    /// Nach so langer Zeit sieht die App noch einmal nach, wenn Logs noch nicht geladen waren.
    @ObservationIgnored private let followUp: Duration
    @ObservationIgnored private var ticking: Task<Void, Never>?
    /// Wartendes Nachsehen je Bibliothek.
    @ObservationIgnored private var followUps: [String: Task<Void, Never>] = [:]
    /// Bibliotheken, deren Store sich nicht öffnen ließ, weil eine Datei noch in iCloud lag,
    /// mit der Zahl der Versuche in Folge: Das Nachsehen danach zeichnet immer neu, damit
    /// offene Dokumente es erneut versuchen, und wartet jedes Mal länger.
    @ObservationIgnored private(set) var openRetries: [String: Int] = [:]
    /// Bibliotheken mit laufendem Abgleich der Markierungen; je Bibliothek läuft höchstens einer.
    @ObservationIgnored private var markupRefreshing: Set<String> = []
    /// Was während eines laufenden Abgleichs gemeldet wurde; genau ein Abgleich holt es nach.
    @ObservationIgnored private var markupRefreshQueued: [String: MarkupRefreshRequest] = [:]
    /// Öffnet die Markierungen einer Bibliothek (Kennung, Ordner, Begleitordner anlegen);
    /// nil ohne Begleitordner. Läuft außerhalb des Main Actors.
    @ObservationIgnored private let openMarkups:
        @Sendable (String, URL, Bool) throws(MarkupFailure) -> (any MarkupStore)?
    /// Nach einem Abgleich, der etwas gelesen haben kann, nach einem Rückgängig, nach dem
    /// Einlesen und nach dem Öffnen der Markierungen einer Bibliothek, mit den betroffenen
    /// Bibliotheken: Der Live-Export schreibt dann nach (#43).
    @ObservationIgnored var onMarkupsUpdated: (([String]) -> Void)?
    /// Markierungen je Bibliothek, eine je Bibliothek und Prozess (docs/store.md).
    @ObservationIgnored private var markupStores: [String: any MarkupStore] = [:]
    /// Öffnet die Ablage für Einzeldateien (Begleitordner anlegen); nil ohne Begleitordner.
    /// Läuft außerhalb des Main Actors (#164).
    @ObservationIgnored private let openSingleMarkups: @Sendable (Bool) throws(MarkupFailure) -> (any MarkupStore)?
    /// Die Ablage für Einzeldateien, eine je Prozess; ihr Öffnen läuft unter `singleKey`.
    @ObservationIgnored private var singleStore: (any MarkupStore)?
    private static let singleKey = "single"
    /// Stores entfernter Bibliotheken nach ihrem Ordner: Offene Dokumente halten sie noch,
    /// und kommt derselbe Ordner wieder dazu, gilt derselbe Store statt eines zweiten.
    @ObservationIgnored private var retiredStores: [String: any MarkupStore] = [:]
    /// Laufendes Öffnen je Bibliothek (und unter `singleKey` der Ablage für Einzeldateien) mit
    /// dem Ordner, für den es läuft; ein zweites wartet darauf.
    @ObservationIgnored private var markupOpening:
        [String: (task: Task<Result<(any MarkupStore)?, MarkupFailure>, Never>, root: URL?)] = [:]
    /// Steigt nach jedem Einlesen einer Bibliothek und wenn ein Abgleich Änderungen anderer
    /// Geräte gelesen hat; offene Dokumente zeigen danach ihre Markierungen neu.
    private(set) var markupRevision = 0
    /// Stand des Abgleichs je Bibliothek für die Ansicht „Sync“ (#36), nach jedem Abgleich
    /// außer einem Takt ohne Änderung, beim Öffnen der Ansicht und nach dem Entfernen eines
    /// Geräts. Ohne Eintrag ist er noch nicht gelesen.
    private(set) var syncSnapshots: [String: SyncSnapshot] = [:]
    /// Bibliotheken ohne Begleitordner, wie die Ansicht „Sync“ zuletzt sah.
    private(set) var withoutCompanion: Set<String> = []
    /// Die täglichen Sicherungen je Bibliothek für die Ansicht „Sync“ (#255), gelesen mit
    /// ihrem Stand; ohne Eintrag noch nicht gelesen oder ohne Begleitordner.
    private(set) var backups: [String: [LibraryBackup]] = [:]
    /// Liest die Kennung aus `library.json` im Ordner einer Bibliothek, ohne sie zu öffnen
    /// (#255); läuft außerhalb des Main Actors.
    @ObservationIgnored private let libraryKey: @Sendable (URL) -> LibraryKeyRead
    /// Das Fehlerprotokoll im Datenordner (#36); nil ohne Kern.
    let errorLog: URL?
    /// Ob nach dem Einlesen einer Bibliothek ihr Sync-Stand gelesen wird, auch ohne offenes
    /// Dokument: Das öffnet ihre Markierungen und schreibt den Geräteeintrag (Datenkonzept
    /// 6.6). In der App an, in Tests, die das Öffnen zählen, aus.
    @ObservationIgnored private let syncOnScan: Bool
    /// Wann der Sync-Stand einer Bibliothek zuletzt gelesen wurde; ein Takt ohne Änderung
    /// liest ihn nach `syncAge` wieder, damit ein neuer Tag ein stilles Gerät zeigt.
    @ObservationIgnored private var syncRead: [String: ContinuousClock.Instant] = [:]
    /// Wartende Logs je Bibliothek im letzten Abgleich; ändert sich die Zahl, liest auch ein
    /// Takt den Stand.
    @ObservationIgnored private var lastWaiting: [String: Int] = [:]
    private static let syncAge: Duration = .seconds(15 * 60)
    private static let log = Logger(subsystem: "net.staude.amiscara.annotate", category: "library")

    /// Takt der Logs ab Werk: auf dem iPad alle 5 s, falls das System Änderungen aus iCloud
    /// nicht meldet; auf dem Mac meldet FSEvents jede Änderung, dort ohne Takt.
    static var defaultTick: Duration? {
        #if os(iOS)
        .seconds(5)
        #else
        nil
        #endif
    }

    /// `shelf` ist das Regal oder die Meldung, warum es sich nicht lesen lässt. `watch`
    /// beobachtet einen Ordner, `downloads` lädt ausgelagerte Dateien, `openIndex` öffnet den
    /// Volltextindex einer Bibliothek (ohne gibt es keine Suche). `tick` ist der Takt, in dem
    /// die Logs im Vordergrund gelesen werden (nil ohne), `followUp` die Wartezeit, bis nach
    /// noch nicht geladenen Logs gesehen wird.
    init(
        shelf: Result<any ShelfStore, ShelfFailure>, catalog: any LibraryCatalog,
        defaults: UserDefaults = .standard,
        watch: @escaping (URL, @escaping @Sendable (FolderChange) -> Void) -> any FolderWatching = {
            FolderWatcher(url: $0, onChange: $1)
        },
        downloads: any DownloadControl = SystemDownloads(),
        openMarkups: @escaping @Sendable (String, URL, Bool) throws(MarkupFailure) -> (any MarkupStore)? = {
            _, _, _ in nil
        },
        openSingleMarkups: @escaping @Sendable (Bool) throws(MarkupFailure) -> (any MarkupStore)? = { _ in nil },
        errorLog: URL? = nil, syncOnScan: Bool = false,
        openIndex: @escaping (String, URL) -> (any LibrarySearchIndex)? = { _, _ in nil },
        tick: Duration? = LibraryModel.defaultTick, followUp: Duration = .seconds(2),
        libraryKey: @escaping @Sendable (URL) -> LibraryKeyRead = { _ in .none }
    ) {
        self.libraryKey = libraryKey
        self.errorLog = errorLog
        self.syncOnScan = syncOnScan
        self.tick = tick
        self.followUp = followUp
        self.openIndex = openIndex
        self.openMarkups = openMarkups
        self.openSingleMarkups = openSingleMarkups
        self.defaults = defaults
        self.catalog = catalog
        self.watch = watch
        self.downloads = downloads
        viewMode = defaults.string(forKey: Self.viewModeKey).flatMap(LibraryViewMode.init) ?? .grid
        sortKey = defaults.string(forKey: Self.sortKeyKey).flatMap(LibrarySortKey.init) ?? .name
        sortAscending = defaults.object(forKey: Self.sortAscendingKey) as? Bool ?? true
        switch shelf {
        case .success(let shelf):
            self.shelf = shelf
            loadLibraries()
        case .failure(let error):
            self.shelf = nil
            shelfError = error.message
        }
        observeLifecycle()
        startTicking()
    }

    /// Nur iPad: Im Hintergrund ruht jeder Beobachter, denn ein Presenter einer angehaltenen
    /// App kann die Dateikoordination anderer Programme aufhalten; Takt und Nachsehen ruhen
    /// mit. Eine Aufgabe im Hintergrund braucht es nicht: Jede Zeile steht auf der Platte,
    /// bevor das Schreiben zurückkommt (Datenkonzept 6.7). Bei der Rückkehr liest
    /// `refreshAll` alles neu ein.
    private func observeLifecycle() {
        #if os(iOS)
        let center = NotificationCenter.default
        lifecycle = [
            center.addObserver(
                forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.suspend() }
            },
            center.addObserver(
                forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.resume() }
            },
        ]
        #endif
    }

    var hasLibraries: Bool { !libraries.isEmpty }

    func entry(_ id: String) -> Entry? {
        libraries.first { $0.id == id }
    }

    // MARK: Einlesen

    /// Liest alle Bibliotheken neu ein; eine nicht erreichbare wird erneut aufgelöst.
    func refreshAll() {
        for entry in libraries {
            if case .unreachable = entry.status {
                resolve(entry.id)
            } else {
                scan(entry.id)
            }
        }
        reloadShelf()
    }

    /// Liest die Bibliothek `id` neu ein.
    func refresh(_ id: String) {
        guard let entry = entry(id) else { return }
        if case .unreachable = entry.status {
            resolve(id)
        } else {
            scan(id)
        }
    }

    private func loadLibraries() {
        guard let shelf else { return }
        let records: [ShelfLibrary]
        do {
            records = try shelf.libraries()
        } catch {
            message = error.message
            return
        }
        let old = Dictionary(uniqueKeysWithValues: libraries.map { ($0.id, $0) })
        libraries = records.map { record in
            var entry = old[record.id] ?? Entry(id: record.id, name: record.name, url: nil, status: .loading)
            entry.knownPath = record.path
            return entry
        }
        for id in accessed.keys where old[id] != nil && !records.contains(where: { $0.id == id }) {
            releaseAccess(id)
        }
        for record in records where old[record.id] == nil {
            resolve(record.id, record: record)
        }
        reloadShelf()
    }

    private func reloadShelf() {
        guard let shelf else { return }
        do {
            favorites = try shelf.favorites()
            recent = try shelf.recent()
            var opened: [String: [String: UInt64]] = [:]
            for entry in libraries {
                opened[entry.id] = try shelf.lastOpened(library: entry.id)
            }
            lastOpened = opened
        } catch {
            message = error.message
        }
    }

    /// Löst das Bookmark der Bibliothek auf, hält den Zugriff und liest sie ein.
    private func resolve(_ id: String, record: ShelfLibrary? = nil) {
        guard let shelf,
            let record = record ?? (try? shelf.libraries())?.first(where: { $0.id == id })
        else { return }
        releaseAccess(id, keepDownloads: true)
        let resolved: (url: URL, stale: Bool)
        do {
            resolved = try FolderBookmark.resolve(record.bookmark)
        } catch {
            setStatus(id, .unreachable(String(localized: "Ordner nicht gefunden")), url: nil)
            return
        }
        let url = resolved.url
        // Ein Bookmark folgt dem Ordner auch in den Papierkorb (`.Trash`, auf externen Volumes
        // `.Trashes`); dort gilt er als weg.
        if !Set(url.standardizedFileURL.pathComponents).isDisjoint(with: [".Trash", ".Trashes"]) {
            setStatus(id, .unreachable(String(localized: "Ordner im Papierkorb")), url: nil)
            return
        }
        let accessing = url.startAccessingSecurityScopedResource()
        // Ohne Sandbox gibt der Mac den Zugriff auch ohne Freigabe; dann zählt, ob der
        // Ordner da ist.
        guard accessing || (try? url.checkResourceIsReachable()) == true else {
            setStatus(id, .unreachable(String(localized: "Kein Zugriff")), url: nil)
            return
        }
        if accessing { accessed[id] = url }
        if resolved.stale || Self.canonicalPath(url) != record.path {
            do {
                let bookmark = try FolderBookmark.make(url)
                try shelf.updateLibrary(id: id, path: Self.canonicalPath(url), bookmark: bookmark)
                if let index = libraries.firstIndex(where: { $0.id == id }) {
                    libraries[index].knownPath = Self.canonicalPath(url)
                }
            } catch {
                // Das alte Bookmark gilt noch; beim nächsten Start wird es erneut versucht.
                Self.log.error("Bookmark nicht erneuert: \(String(describing: error), privacy: .public)")
            }
        }
        setStatus(id, .loading, url: url)
        startWatching(id, url: url)
        if let index = indexes[id] {
            index.setRoot(url)
        } else if let index = openIndex(id, url) {
            indexes[id] = index
        }
        markupStores[id]?.setRoot(url)
        scan(id)
    }

    // MARK: Beobachten

    private func startWatching(_ id: String, url: URL) {
        watchers.removeValue(forKey: id)?.stop()
        guard !suspended else { return }
        watchers[id] = watch(url) { [weak self] change in
            // Ab hier zählt die Dauer bis zum Neuzeichnen, im Log des Abgleichs.
            let since = ContinuousClock.now
            Task { @MainActor in self?.folderChanged(id, change, since: since) }
        }
    }

    /// Meldung des Beobachters. Nur im Begleitordner: die Markierungen neu lesen, die PDFs
    /// nicht (#35). Sonst neu einlesen; ist der Ordner selbst weg (umbenannt oder verschoben),
    /// wird das Bookmark neu aufgelöst, das ihm folgt, samt neuem Beobachter.
    private func folderChanged(_ id: String, _ change: FolderChange, since: ContinuousClock.Instant) {
        guard let url = entry(id)?.url else { return refresh(id) }
        if (try? url.checkResourceIsReachable()) == true {
            if change.companionOnly, entry(id)?.status == .ready {
                refreshMarkups(id, always: false, trigger: .report, since: since)
            } else {
                refresh(id)
            }
        } else {
            resolve(id)
        }
    }

    /// Im Hintergrund: Beobachter, Takt und Nachsehen ruhen.
    func suspend() {
        suspended = true
        for watcher in watchers.values { watcher.stop() }
        watchers = [:]
        ticking?.cancel()
        ticking = nil
        for task in followUps.values { task.cancel() }
        followUps = [:]
        // Bei der Rückkehr liest `refreshAll` ein und zeichnet neu; dann versuchen offene
        // Dokumente das Öffnen ohnehin erneut.
        openRetries = [:]
    }

    /// Zurück im Vordergrund: Beobachter jeder Bibliothek mit Ordner und Takt starten wieder.
    func resume() {
        suspended = false
        for entry in libraries {
            if let url = entry.url, watchers[entry.id] == nil { startWatching(entry.id, url: url) }
        }
        startTicking()
    }

    /// Liest im Takt die Logs jeder Bibliothek mit Markierungen, solange nicht ausgesetzt.
    private func startTicking() {
        guard let tick, ticking == nil, !suspended else { return }
        ticking = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: tick)
                guard !Task.isCancelled, let self else { return }
                for id in markupStores.keys where entry(id)?.status == .ready {
                    refreshMarkups(id, always: false, trigger: .tick)
                }
            }
        }
    }

    /// Sieht nach `delay` (sonst `followUp`) noch einmal nach, wenn Logs beim Abgleich nicht
    /// geladen waren oder sich der Store deshalb nicht öffnen ließ.
    private func scheduleFollowUp(_ id: String, after delay: Duration? = nil) {
        guard !suspended, followUps[id] == nil, entry(id) != nil else { return }
        let delay = delay ?? followUp
        followUps[id] = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self else { return }
            followUps[id] = nil
            guard !suspended else { return }
            // Nach einem gescheiterten Öffnen immer neu zeichnen, auch wenn ein anderes
            // Dokument den Store inzwischen geöffnet hat; mit Store ist das Warten vorbei.
            let retry = openRetries[id] != nil
            if markupStores[id] != nil { openRetries[id] = nil }
            refreshMarkups(id, always: retry, trigger: .followUp)
        }
    }

    /// Liest die Bibliothek ein. Läuft schon ein Einlesen, gilt dessen Ergebnis nicht mehr und
    /// danach kommt genau ein weiteres, egal wie viele Meldungen inzwischen kamen.
    private func scan(_ id: String) {
        guard entry(id)?.url != nil else { return }
        scans[id, default: 0] += 1
        if scanning.contains(id) {
            rescanQueued.insert(id)
            return
        }
        runScan(id)
    }

    private func runScan(_ id: String) {
        guard let url = entry(id)?.url, let generation = scans[id] else { return }
        scanning.insert(id)
        let catalog = catalog
        let started = ContinuousClock.now
        Task {
            let result = await Task.detached(priority: .userInitiated) {
                () -> Result<([LibraryDocument], [LibraryFolder]), FolderScanError> in
                let files: [ScannedFile]
                do throws(FolderScanError) {
                    files = try FolderScanner.scan(root: url)
                } catch {
                    return .failure(error)
                }
                let documents = catalog.documents(files)
                return .success((documents, catalog.folders(documents)))
            }.value
            scanning.remove(id)
            if rescanQueued.remove(id) != nil { runScan(id) }
            guard scans[id] == generation, let index = libraries.firstIndex(where: { $0.id == id })
            else { return }
            switch result {
            case .success(let (documents, folders)):
                libraries[index].documents = documents
                libraries[index].folders = folders
                libraries[index].status = .ready
                indexes[id]?.update(documents)
                refreshMarkups(id, always: true, trigger: .scan, since: started)
                if syncOnScan, markupStores[id] == nil { Task { await loadSync(id) } }
                // Was jetzt lokal ist, wartet nicht mehr; was nach dem Nachsehen da sein
                // sollte, aber fehlt oder nicht lokal ist, auch nicht.
                if let waiting = pending[id] {
                    let local = Set(documents.lazy.filter(\.isLocal).map(\.path))
                    let present = Set(documents.lazy.map(\.path))
                    // Laut Nachsehen da, aber nicht eingelesen: weg. Eingelesen, aber nicht
                    // lokal (wieder ausgelagert): weiter warten und nachsehen.
                    let gone = (arrived.removeValue(forKey: id) ?? []).subtracting(present)
                    setPending(id, waiting.subtracting(local).subtracting(gone))
                    if pending[id] != nil { startPolling() }
                }
            case .failure(let error):
                libraries[index].documents = []
                libraries[index].folders = []
                libraries[index].status = .unreachable(Self.reason(error))
                pending[id] = nil
                arrived[id] = nil
                markupRevision += 1
            }
        }
    }

    private func setStatus(_ id: String, _ status: Status, url: URL?) {
        guard let index = libraries.firstIndex(where: { $0.id == id }) else { return }
        libraries[index].status = status
        libraries[index].url = url
        // Offene Dokumente dieser Bibliothek wechseln in den Hinweis (#238).
        if case .unreachable = status { markupRevision += 1 }
        if url == nil {
            libraries[index].documents = []
            libraries[index].folders = []
            pending[id] = nil
            arrived[id] = nil
        }
    }

    /// Gibt Zugriff und Beobachter frei. Wartende Ladevorgänge vergisst sie nur, wenn die
    /// Bibliothek geht; beim erneuten Auflösen gelten die relativen Pfade weiter.
    private func releaseAccess(_ id: String, keepDownloads: Bool = false) {
        watchers.removeValue(forKey: id)?.stop()
        if !keepDownloads { pending[id] = nil }
        arrived[id] = nil
        accessed.removeValue(forKey: id)?.stopAccessingSecurityScopedResource()
    }

    private static func reason(_ error: FolderScanError) -> String {
        switch error {
        case .unreadable(let detail): String(localized: "Nicht lesbar: \(detail)")
        case .unknownSize(let path): String(localized: "Größe unbekannt: \(path)")
        }
    }

    // MARK: Laden aus iCloud

    /// Stößt das Laden eines nicht lokalen Dokuments an und sieht danach jede Sekunde nach,
    /// bis es da ist. `true`, wenn es geladen wird (auch schon vorher); sonst `false` mit
    /// Meldung in `message`.
    func download(_ item: CatalogItem) -> Bool {
        guard let library = item.libraryID, !item.document.isLocal else { return false }
        let path = item.document.path
        if pending[library]?.contains(path) == true { return true }
        guard let url = url(of: item) else {
            message = String(localized: "Die Bibliothek ist nicht erreichbar.")
            return false
        }
        do {
            try downloads.start(url)
        } catch {
            message = Self.downloadFailed(error.localizedDescription)
            return false
        }
        pending[library, default: []].insert(path)
        startPolling()
        return true
    }

    private static func downloadFailed(_ reason: String) -> String {
        String(localized: "Die Datei lässt sich nicht laden: \(reason)")
    }

    private func setPending(_ library: String, _ paths: Set<String>) {
        pending[library] = paths.isEmpty ? nil : paths
    }

    private func startPolling() {
        guard polling == nil else { return }
        let downloads = downloads
        polling = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let targets = self?.pendingTargets(), !targets.isEmpty else { break }
                let states = await Task.detached(priority: .utility) {
                    targets.map { ($0.library, $0.path, downloads.state($0.url)) }
                }.value
                self?.apply(states)
            }
            self?.polling = nil
        }
    }

    private func pendingTargets() -> [(library: String, path: String, url: URL)] {
        pending.flatMap { library, paths in
            paths.subtracting(arrived[library] ?? []).compactMap { path -> (library: String, path: String, url: URL)? in
                guard let root = entry(library)?.url else { return nil }
                let url = path.split(separator: "/").reduce(root) { $0.appendingPathComponent(String($1)) }
                return (library, path, url)
            }
        }
    }

    /// Übernimmt den Stand: Für fertige und verschwundene wird die Bibliothek einmal neu
    /// eingelesen, erst das beendet ihr Warten; gescheiterte hören auf zu warten und melden
    /// sich.
    private func apply(_ states: [(String, String, DownloadState)]) {
        var rescan: Set<String> = []
        for (library, path, state) in states {
            guard var waiting = pending[library], waiting.contains(path) else { continue }
            switch state {
            case .pending:
                continue
            case .local, .gone:
                arrived[library, default: []].insert(path)
                rescan.insert(library)
            case .failed(let reason):
                message = Self.downloadFailed(reason)
                waiting.remove(path)
                setPending(library, waiting)
            }
        }
        for library in rescan { scan(library) }
    }

    // MARK: Bibliotheken verwalten

    /// Fügt den gewählten Ordner als Bibliothek hinzu; ihr Name ist der des Ordners.
    /// Gibt die Kennung zurück, `nil` bei einem Fehler (dann steht er in `message`).
    @discardableResult
    func addLibrary(_ url: URL) -> String? {
        guard let shelf else { return nil }
        let bookmark: Data
        do {
            bookmark = try FolderBookmark.make(url)
        } catch {
            message = String(localized: "Der Ordner lässt sich nicht merken.")
            return nil
        }
        let id = UUID().uuidString
        do {
            try shelf.addLibrary(
                id: id, name: url.lastPathComponent, path: Self.canonicalPath(url), bookmark: bookmark)
        } catch {
            message = error.message
            return nil
        }
        loadLibraries()
        return id
    }

    /// Wählt den Ordner der Bibliothek `id` neu, etwa wenn sie nicht erreichbar ist.
    func rechoose(_ id: String, folder url: URL) {
        guard let shelf else { return }
        let bookmark: Data
        do {
            bookmark = try FolderBookmark.make(url)
        } catch {
            message = String(localized: "Der Ordner lässt sich nicht merken.")
            return
        }
        do {
            try shelf.updateLibrary(id: id, path: Self.canonicalPath(url), bookmark: bookmark)
        } catch {
            message = error.message
            return
        }
        resolve(id)
    }

    /// Entfernt die Bibliothek nur aus der App; Ordner und Dateien bleiben. False,
    /// wenn das Regal sich nicht ändern ließ.
    @discardableResult
    func removeLibrary(_ id: String) -> Bool {
        guard let shelf else { return false }
        do {
            try shelf.removeLibrary(id: id)
        } catch {
            message = error.message
            return false
        }
        // Auch eine nicht erreichbare Bibliothek gibt ihren Store an ihren gemerkten Ordner.
        let path = entry(id)?.url.map(Self.canonicalPath) ?? (try? shelf.libraries())?.first { $0.id == id }?.path
        if let store = markupStores.removeValue(forKey: id), let path { retiredStores[path] = store }
        syncSnapshots[id] = nil
        backups[id] = nil
        syncRead[id] = nil
        lastWaiting[id] = nil
        withoutCompanion.remove(id)
        followUps.removeValue(forKey: id)?.cancel()
        markupRefreshQueued[id] = nil
        openRetries[id] = nil
        releaseAccess(id)
        if let index = indexes.removeValue(forKey: id) {
            // Freigeben wartet auf den Thread des Index, also nicht auf dem Main Actor.
            Task.detached(priority: .utility) { index.remove() }
        }
        libraries.removeAll { $0.id == id }
        loadLibraries()
        return true
    }

    // MARK: Suche

    /// Volltextindex der Bibliothek `id`, nil ohne.
    func searchIndex(_ id: String) -> (any LibrarySearchIndex)? {
        indexes[id]
    }

    /// Eintrag des Dokuments am Pfad `path` der Bibliothek `library`, nil ohne.
    func item(library: String, path: String) -> CatalogItem? {
        entry(library)?.documents.first { $0.path == path }.map { documentItem($0, library: library) }
    }

    /// Dokumente der Bibliotheken `libraries`, die nicht auf dem Gerät liegen und nicht
    /// schon geladen werden.
    func notDownloaded(in libraries: [String]) -> [CatalogItem] {
        libraries.flatMap { id in
            (entry(id)?.documents ?? []).lazy.filter { !$0.isLocal }.map { self.documentItem($0, library: id) }
                .filter { $0.document.availability == .notDownloaded }
        }
    }

    /// Stößt das Laden aller nicht geladenen Dokumente der Bibliotheken `libraries` an; die
    /// Zahl der angestoßenen. Scheitert eines, steht der Grund in `message`.
    @discardableResult
    func downloadAll(in libraries: [String]) -> Int {
        notDownloaded(in: libraries).reduce(0) { count, item in download(item) ? count + 1 : count }
    }

    // MARK: Links aus dem Export (#45)

    /// So lange wartet ein Link höchstens darauf, dass die Bibliotheken eingelesen sind.
    static let linkWait: Duration = .seconds(10)

    /// Wartet, bis keine Bibliothek mehr eingelesen wird (beim Kaltstart über einen Link),
    /// höchstens `linkWait`.
    func whenLoaded() async {
        let deadline = ContinuousClock.now + Self.linkWait
        while libraries.contains(where: { $0.status == .loading }), ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
    }

    /// Wohin `link` führt (docs/app.md, Abschnitt „Links aus dem Export“): zuerst die
    /// erreichbare Bibliothek mit der Kennung aus dem Link, sonst jede erreichbare, die das
    /// Dokument kennt; eine nicht erreichbare, deren Store die Kennung schon kannte, meldet
    /// sich als solche; die Kennung der Ablage für Einzeldateien führt zu `.single`. Öffnet
    /// keinen Begleitordner neu.
    func resolve(_ link: AnnotationLink) async -> AnnotationLinkTarget {
        await whenLoaded()
        let lib = link.lib?.lowercased()
        var reachable: [(entry: Entry, root: URL, store: any MarkupStore)] = []
        // Ein Fehler beim Öffnen oder Lesen einer Bibliothek: ohne Treffer gilt er statt
        // „nicht eingerichtet“, denn der Link kann in genau diese Bibliothek führen.
        var failure: MarkupFailure?
        for entry in libraries {
            guard let root = entry.url else { continue }
            if case .unreachable = entry.status { continue }
            do {
                guard let store = try await markupStore(library: entry.id, create: false) else { continue }
                reachable.append((entry, root, store))
            } catch {
                Self.log.error("Link: Bibliothek nicht lesbar: \(error.message, privacy: .public)")
                failure = failure ?? error
            }
        }
        if let lib {
            for candidate in reachable {
                guard await candidate.store.libraryUUID()?.lowercased() == lib else { continue }
                return await target(of: link, in: candidate.entry, root: candidate.root, store: candidate.store)
            }
        }
        for candidate in reachable {
            do {
                guard try await candidate.store.documentPath(link.doc) != nil else { continue }
            } catch {
                failure = failure ?? error
                continue
            }
            return await target(of: link, in: candidate.entry, root: candidate.root, store: candidate.store)
        }
        if let lib {
            for entry in libraries {
                guard case .unreachable = entry.status, let store = markupStores[entry.id] else { continue }
                if await store.libraryUUID()?.lowercased() == lib { return .unreachable(entry.name) }
            }
            if let single = try? await singleMarkupStore(create: false),
                await single.libraryUUID()?.lowercased() == lib
            {
                return .single
            }
        }
        if let failure { return .failed(failure.message) }
        return .unknownLibrary
    }

    /// So lange wartet ein Link höchstens darauf, dass seine Datei aus iCloud geladen ist.
    static let linkDownloadWait: Duration = .seconds(30)

    /// Das Dokument des Links in der Bibliothek `entry`: seine Datei, wenn sie da ist. Liegt
    /// nur ihr Platzhalter aus iCloud da, wird sie erst geladen (wie beim Öffnen aus der
    /// Bibliothek), höchstens `linkDownloadWait` lang. Ein Fehler des Stores ist kein
    /// fehlendes Dokument, sondern wird gemeldet.
    private func target(
        of link: AnnotationLink, in entry: Entry, root: URL, store: any MarkupStore
    ) async -> AnnotationLinkTarget {
        let found: String?
        do {
            found = try await store.documentPath(link.doc)
        } catch .unreachable {
            return .unreachable(entry.name)
        } catch {
            Self.log.error("Link: Pfad des Dokuments nicht lesbar: \(error.message, privacy: .public)")
            return .failed(error.message)
        }
        guard let path = found else { return .missingDocument(entry.name) }
        let url = root.appending(path: path, directoryHint: .notDirectory)
        let placeholder = url.deletingLastPathComponent().appending(path: ".\(url.lastPathComponent).icloud")
        let manager = FileManager.default
        if manager.fileExists(atPath: url.path) {
            return .document(url, annot: link.annot, page: link.page)
        }
        guard manager.fileExists(atPath: placeholder.path) else { return .missingDocument(entry.name) }
        do {
            try downloads.start(url)
        } catch {
            return .failed(Self.downloadFailed(error.localizedDescription))
        }
        let downloads = downloads
        let deadline = ContinuousClock.now + Self.linkDownloadWait
        while ContinuousClock.now < deadline {
            let state = await Task.detached(priority: .userInitiated) { downloads.state(url) }.value
            switch state {
            case .local: return .document(url, annot: link.annot, page: link.page)
            case .failed(let reason): return .failed(Self.downloadFailed(reason))
            case .gone: return .missingDocument(entry.name)
            case .pending: try? await Task.sleep(for: .milliseconds(250))
            }
        }
        return .downloading(entry.name)
    }

    // MARK: Markierungen

    /// Nach dem Einlesen: die Markierungen lesen neue Zeilen aller Geräte, dann zeigen die
    /// offenen Dokumente sie neu.
    func markupsChanged() {
        markupRevision += 1
        onMarkupsUpdated?(libraries.map(\.id))
    }

    /// Liest neue Zeilen aller Geräte. Offene Dokumente zeichnen neu, wenn sich etwas
    /// geändert hat, nach einem Einlesen (`always`) immer, ohne Store auch immer (dann gibt
    /// es vielleicht jetzt einen Begleitordner). Je Bibliothek läuft ein Abgleich; was
    /// währenddessen kommt, holt genau einer nach. Waren Logs nicht geladen, sieht die App
    /// nach `followUp` noch einmal nach. Das Log nennt Auslöser und Dauer ab dem Auslöser.
    private func refreshMarkups(
        _ id: String, always: Bool, trigger: MarkupRefreshTrigger, since: ContinuousClock.Instant = .now
    ) {
        guard let store = markupStores[id] else {
            markupRevision += 1
            return
        }
        if markupRefreshing.contains(id) {
            // Ein Takt wartet nur, solange nichts anderes kommt: Das Log soll „Meldung“ nennen,
            // wenn das System gemeldet hat, sonst führte es bei der Prüfung in die Irre.
            markupRefreshQueued[id] = markupRefreshQueued[id].map {
                $0.trigger == .tick && trigger != .tick
                    ? MarkupRefreshRequest(always: $0.always || always, trigger: trigger, since: since)
                    : MarkupRefreshRequest(always: $0.always || always, trigger: $0.trigger, since: $0.since)
            } ?? MarkupRefreshRequest(always: always, trigger: trigger, since: since)
            return
        }
        markupRefreshing.insert(id)
        Task {
            let result = await store.refresh()
            markupRefreshing.remove(id)
            if always || (result?.changed ?? 0) > 0 { markupRevision += 1 }
            // Eigene Zeilen meldet der Beobachter wie fremde; ein Takt ohne Änderung nicht.
            if trigger != .tick || (result?.changed ?? 0) > 0 { onMarkupsUpdated?([id]) }
            if let result {
                let ms = Self.milliseconds(ContinuousClock.now - since)
                // Der Takt läuft auf dem iPad alle 5 s; er steht nur im Log, wenn er etwas fand.
                if result.changed > 0 || trigger != .tick {
                    Self.log.info(
                        "Abgleich \(id, privacy: .public): \(result.changed) Änderungen, \(ms) ms nach \(trigger.rawValue, privacy: .public)")
                }
                if result.evicted > 0 { scheduleFollowUp(id) }
                let outdated = syncOutdated(id, after: result)
                if result.changed > 0 || trigger != .tick || outdated {
                    await updateSync(id, store: store)
                }
            }
            if let next = markupRefreshQueued.removeValue(forKey: id) {
                refreshMarkups(id, always: next.always, trigger: next.trigger, since: next.since)
            }
        }
    }

    // MARK: Sync

    /// Zustand der Wolke am Knopf der Bibliothek `id`; bis der Stand gelesen ist, „lädt“.
    func syncState(_ id: String) -> SyncState {
        switch entry(id)?.status {
        case .unreachable?, nil: return .unreachable
        case .loading?: return .loading
        case .ready?: break
        }
        if withoutCompanion.contains(id) { return .noData }
        return syncSnapshots[id]?.state ?? .loading
    }

    /// Ob ein Takt ohne Änderung den Stand trotzdem lesen soll: noch keiner gelesen, eine
    /// Zeile kam in Quarantäne, die Zahl wartender Logs ist eine andere als im Abgleich
    /// davor, oder er ist älter als `syncAge`.
    private func syncOutdated(_ id: String, after result: MarkupRefreshResult) -> Bool {
        let waitingChanged = lastWaiting.updateValue(result.waiting, forKey: id).map { $0 != result.waiting } ?? true
        guard syncSnapshots[id] != nil, let read = syncRead[id] else { return true }
        return result.quarantined > 0 || waitingChanged || ContinuousClock.now - read > Self.syncAge
    }

    /// Liest den Stand für die Ansicht „Sync“; öffnet dafür die Markierungen, ohne einen
    /// Begleitordner anzulegen.
    func loadSync(_ id: String) async {
        guard entry(id)?.status == .ready else { return }
        let store: (any MarkupStore)?
        do throws(MarkupFailure) {
            store = try await markupStore(library: id, create: false)
        } catch {
            Self.log.notice("Sync-Stand nicht gelesen: \(String(describing: error), privacy: .public)")
            return
        }
        guard let store else {
            withoutCompanion.insert(id)
            syncSnapshots[id] = nil
            backups[id] = nil
            return
        }
        withoutCompanion.remove(id)
        onMarkupsUpdated?([id])
        await updateSync(id, store: store)
        await loadBackups(id, store: store)
    }

    /// Liest die Sicherungen der Bibliothek `id` für die Ansicht „Sync“ (#255).
    private func loadBackups(_ id: String, store: any MarkupStore) async {
        do throws(MarkupFailure) {
            let list = try await store.backups()
            guard markupStores[id] === store else { return }
            if backups[id] != list { backups[id] = list }
        } catch {
            Self.log.notice("Sicherungen nicht gelesen: \(String(describing: error), privacy: .public)")
        }
    }

    /// Die anderen Bibliotheken der Liste, deren `library.json` die Kennung `key` trägt
    /// (#255): Eine kopierte Bibliothek teilt sich mit ihrem Original die Sicherungen. Dazu
    /// die, deren Kennung sich nicht lesen lässt (nicht erreichbar, oder ein Begleitordner
    /// ohne lesbare `library.json`), damit die Rückfrage auch sie nennt; eine Bibliothek
    /// ohne Begleitordner hat keine Kennung und zählt nicht.
    func sharing(library id: String, key: String) async -> BackupSharing {
        let others = libraries.filter { $0.id != id }.map { entry in
            (entry.name, entry.status == .ready ? entry.url : nil)
        }
        guard !others.isEmpty else { return BackupSharing() }
        let read = libraryKey
        return await Task.detached(priority: .userInitiated) {
            var sharing = BackupSharing()
            for (name, url) in others {
                switch url.map(read) ?? .unknown {
                case .key(key): sharing.shared.append(name)
                case .unknown: sharing.unchecked.append(name)
                case .key, .none: break
                }
            }
            return sharing
        }.value
    }

    /// Spielt die Sicherung `backup` in die Bibliothek `id` zurück (#255) und liest danach
    /// Stand und Sicherungen neu; gibt die Meldung für den Nutzer zurück.
    func restoreBackup(library id: String, backup: LibraryBackup) async -> String {
        let restored: RestoredBackup
        let store: (any MarkupStore)?
        do throws(MarkupFailure) {
            store = try await markupStore(library: id, create: false)
            guard let store else {
                return String(localized: "Die Bibliothek hat keinen Begleitordner. Stelle sie zuerst wieder her.")
            }
            restored = try await store.restoreBackup(path: backup.path)
        } catch {
            // Der Stand sagt, ob `library.json` fehlt; danach richtet sich der Rat.
            if case .libraryChanged = error, let store = markupStores[id] { await updateSync(id, store: store) }
            return restoreFailure(id, error)
        }
        if let store {
            await updateSync(id, store: store)
            await loadBackups(id, store: store)
        }
        markupRevision += 1
        return Self.restoredText(restored)
    }

    /// Meldung, warum das Zurückspielen in die Bibliothek `id` scheiterte, mit dem nächsten
    /// Schritt (#255).
    private func restoreFailure(_ id: String, _ error: MarkupFailure) -> String {
        switch error {
        case .libraryChanged where syncSnapshots[id]?.libraryMissing == true:
            String(
                localized:
                    "Der Bibliothek fehlt ihre Kennung. Lege sie mit „Kennung neu anlegen …“ neu an, starte die App neu und spiele die Sicherung dann zurück."
            )
        case .unreachable where entry(id)?.status == .ready:
            String(
                localized:
                    "Der Begleitordner der Bibliothek fehlt. Starte die App neu, dann bietet „Sync“ „Aus Sicherung wiederherstellen …“ an."
            )
        case .failed(let detail):
            String(localized: "Die Sicherung ließ sich nicht zurückspielen: \(detail)")
        default:
            error.message
        }
    }

    /// Meldung nach dem Zurückspielen einer Sicherung.
    static func restoredText(_ restored: RestoredBackup) -> String {
        // Zuerst die Zeilen aus den Protokollen (#58), sie kommen auch, wenn Logs warten.
        let lines =
            restored.lines > 0
            ? String(localized: "\(restored.lines) Änderungen aus den Protokollen zurückgeholt.") + " " : ""
        if restored.waiting > 0 {
            return lines
                + String(
                    localized:
                        "Noch nicht alle Änderungsdateien sind geladen, deshalb ist nichts zurückgespielt. Versuche es später noch einmal."
                )
        }
        var text =
            lines + String(localized: "\(restored.written) Objekte zurückgespielt.") + " "
            + String(localized: "\(restored.skipped) schon vorhanden oder übergangen.")
        if restored.colors {
            text += " " + String(localized: "Die Farbbedeutungen der Sicherung gelten wieder.")
        }
        return text
    }

    /// Legt den Begleitordner der Bibliothek `id` neu an, damit sich eine Sicherung
    /// zurückspielen lässt (#255, nach Rückfrage in der Ansicht „Sync“), und liest Stand und
    /// Sicherungen. Gibt eine Fehlermeldung zurück, nil bei Erfolg.
    func restoreCompanion(library id: String) async -> String? {
        do throws(MarkupFailure) {
            _ = try await markupStore(library: id, create: true)
        } catch {
            return error.message
        }
        await loadSync(id)
        return nil
    }

    /// Blendet das Gerät `device` der Bibliothek `id` aus, bis es wieder etwas liefert.
    func removeDevice(library id: String, device: String) async {
        guard let store = markupStores[id] else { return }
        do throws(MarkupFailure) {
            try await store.removeDevice(device)
        } catch {
            message = error.message
            return
        }
        await updateSync(id, store: store)
    }

    /// Legt die Kennung der Bibliothek `id` neu an, wenn `library.json` nicht angekommen oder
    /// verloren ist (#193, nach Rückfrage in der Ansicht „Sync“), und liest den Stand neu.
    func createLibraryID(library id: String) async {
        guard let store = markupStores[id] else { return }
        do throws(MarkupFailure) {
            _ = try await store.createLibrary()
        } catch {
            message = error.message
            return
        }
        await updateSync(id, store: store)
    }

    private func updateSync(_ id: String, store: any MarkupStore) async {
        do throws(MarkupFailure) {
            let snapshot = try await store.syncStatus()
            // Die Bibliothek ist inzwischen vielleicht entfernt.
            guard markupStores[id] === store else { return }
            syncRead[id] = .now
            withoutCompanion.remove(id)
            if syncSnapshots[id] != snapshot { syncSnapshots[id] = snapshot }
        } catch {
            Self.log.notice("Sync-Stand nicht gelesen: \(String(describing: error), privacy: .public)")
        }
    }

    private static func milliseconds(_ duration: Duration) -> Int64 {
        duration.components.seconds * 1000 + duration.components.attoseconds / 1_000_000_000_000_000
    }

    // MARK: Favoriten und Zuletzt

    func isFavorite(library: String, path: String) -> Bool {
        favorites.contains { $0.library == library && $0.path == path }
    }

    func setFavorite(_ item: CatalogItem, _ favorite: Bool) {
        guard let shelf, let library = item.libraryID ?? item.favoriteLibrary else { return }
        do {
            try shelf.setFavorite(library: library, path: item.document.path, favorite)
        } catch {
            message = error.message
        }
        reloadShelf()
    }

    /// Merkt ein aus der Bibliothek geöffnetes Dokument in „Zuletzt“.
    func noteOpened(library: String, document: LibraryDocument) {
        note(
            ShelfRecent(
                target: .library(id: library, path: document.path), size: document.size,
                modifiedMs: document.modifiedMs, openedMs: Self.now()))
    }

    /// Merkt eine einzeln geöffnete Datei (⌘O oder aus „Zuletzt“). Liegt sie in einer
    /// Bibliothek, zählt sie als deren Dokument, sonst mit ihrem Bookmark.
    func noteOpened(file url: URL, bookmark known: Data? = nil) {
        let values = try? url.resourceValues(forKeys: [.fileSizeKey, .contentModificationDateKey])
        let size = UInt64(max(values?.fileSize ?? 0, 0))
        let modifiedMs = values?.contentModificationDate.map(FolderScanner.milliseconds) ?? 0
        if let (library, path) = place(of: url) {
            note(
                ShelfRecent(
                    target: .library(id: library, path: path), size: size, modifiedMs: modifiedMs,
                    openedMs: Self.now()))
            return
        }
        let bookmark: Data
        if let known {
            bookmark = known
        } else {
            do {
                bookmark = try FolderBookmark.make(url)
            } catch {
                Self.log.error("Datei nicht gemerkt: \(String(describing: error), privacy: .public)")
                return
            }
        }
        note(
            ShelfRecent(
                target: .single(name: url.lastPathComponent, bookmark: bookmark), size: size,
                modifiedMs: modifiedMs, openedMs: Self.now()))
    }

    private func note(_ recent: ShelfRecent) {
        guard let shelf else { return }
        do {
            try shelf.noteOpened(recent)
        } catch {
            Self.log.error("Zuletzt nicht gemerkt: \(error.message, privacy: .public)")
        }
        reloadShelf()
    }

    /// Bibliothek und Pfad darin, wenn `url` in einer erreichbaren Bibliothek liegt.
    private func place(of url: URL) -> (String, String)? {
        // Wie im Scanner: nur der Ordner wird aufgelöst, ein Symlink behält seinen Pfad.
        let file = url.deletingLastPathComponent().standardizedFileURL.resolvingSymlinksInPath()
            .appendingPathComponent(url.lastPathComponent).pathComponents
        for entry in libraries {
            guard let root = entry.url?.standardizedFileURL.resolvingSymlinksInPath().pathComponents,
                file.count > root.count, Array(file.prefix(root.count)) == root
            else { continue }
            return (entry.id, file.dropFirst(root.count).joined(separator: "/"))
        }
        return nil
    }

    /// Wo `url` seine Markierungen hat (#164): in der erreichbaren Bibliothek, die sie enthält;
    /// `.unreachable` unter dem Ordner einer Bibliothek, die gerade keinen erreichbaren hat, und
    /// ohne lesbares Regal (dann ist unbekannt, ob sie zu einer gehört); sonst in der Ablage
    /// für Einzeldateien.
    func markupPlace(of url: URL) -> MarkupPlace {
        if let (library, path) = place(of: url) {
            // Ein gescheitertes Einlesen lässt den Ordner stehen. Gesperrt wird nur, wenn der Ordner
            // selbst fehlt oder nicht erreichbar ist, nicht bei einem unlesbaren Unterordner (#238).
            if case .unreachable = entry(library)?.status, let root = entry(library)?.url,
                (try? root.checkResourceIsReachable()) != true
            {
                return .unreachable
            }
            return .library(id: library, path: path)
        }
        guard shelf != nil else { return .unreachable }
        let file = Self.existingCanonical(url).pathComponents
        for entry in libraries {
            // Erreichbar ist eine Bibliothek mit Ordner, deren Einlesen nicht scheiterte.
            if case .unreachable = entry.status {} else if entry.url != nil { continue }
            let roots = [entry.knownPath, entry.url.map { Self.existingCanonical($0).path }].compactMap { $0 }
            for known in roots {
                let root = URL(fileURLWithPath: known).standardizedFileURL.pathComponents
                if file.count > root.count, Array(file.prefix(root.count)) == root { return .unreachable }
            }
        }
        return .single(url)
    }

    /// `url` ohne Symlinks wie `canonicalPath`, auch wenn der Ordner gerade fehlt: aufgelöst wird
    /// der tiefste vorhandene Ordner darüber, der Rest bleibt, wie er ist.
    private static func existingCanonical(_ url: URL) -> URL {
        var folder = url.deletingLastPathComponent().standardizedFileURL
        var rest = [url.lastPathComponent]
        while folder.pathComponents.count > 1, (try? folder.checkResourceIsReachable()) != true {
            rest.insert(folder.lastPathComponent, at: 0)
            folder = folder.deletingLastPathComponent()
        }
        return rest.reduce(folder.resolvingSymlinksInPath()) { $0.appendingPathComponent($1) }
    }

    /// Die Markierungen des Orts `place`: die der Bibliothek oder die Ablage für Einzeldateien.
    func markupStore(for place: MarkupPlace, create: Bool) async throws(MarkupFailure) -> (any MarkupStore)? {
        switch place {
        case .library(let id, _): return try await markupStore(library: id, create: create)
        case .single: return try await singleMarkupStore(create: create)
        case .unreachable: throw .failed(String(localized: "Die Bibliothek dieser Datei ist nicht erreichbar."))
        }
    }

    /// Die Ablage für Einzeldateien, geöffnet beim ersten Bedarf; ohne Begleitordner nil, außer
    /// mit `create`. Wie bei einer Bibliothek öffnet nie zweimal zugleich (#164).
    private func singleMarkupStore(create: Bool) async throws(MarkupFailure) -> (any MarkupStore)? {
        try await openOnce(
            Self.singleKey, create: create, stored: { singleStore },
            start: { () throws(MarkupFailure) in
                let open = openSingleMarkups
                return (nil, { () throws(MarkupFailure) in try open(create) })
            },
            keep: { result, _ in
                if case .success(let store?) = result, singleStore == nil { singleStore = store }
            })
    }

    /// Die Markierungen der Bibliothek `id`, geöffnet beim ersten Bedarf; ohne Begleitordner
    /// nil, außer mit `create`. Ein Store je Bibliothek: Öffnet gerade einer, wartet dieser
    /// Aufruf darauf. Ein gescheitertes Öffnen (etwa eine noch nicht geladene Datei) bleibt
    /// nicht gemerkt, der nächste Aufruf versucht es erneut.
    func markupStore(library id: String, create: Bool) async throws(MarkupFailure) -> (any MarkupStore)? {
        try await openOnce(
            id, create: create, stored: { markupStores[id] },
            start: { () throws(MarkupFailure) in
                guard let root = entry(id)?.url else {
                    throw .failed(String(localized: "Die Bibliothek ist nicht erreichbar."))
                }
                if let store = retiredStores.removeValue(forKey: Self.canonicalPath(root)) {
                    store.setRoot(root)
                    markupStores[id] = store
                    return nil
                }
                let open = openMarkups
                return (root, { () throws(MarkupFailure) in try open(id, root, create) })
            },
            keep: { result, root in
                if let root { keep(result, for: id, root: root) }
            },
            opened: { result in
                // Nur wer geöffnet hat, zählt den Fehlschlag, nicht jeder, der darauf wartete.
                if case .failure(.notDownloaded) = result { retryOpening(id) }
            })
    }

    /// Öffnet Markierungen unter `key` höchstens einmal zugleich. Läuft schon ein Öffnen,
    /// wartet dieser Aufruf darauf; wer zuerst weiterläuft, räumt es ab, damit keiner auf ein
    /// fertiges wartet und keine zwei zugleich laufen. `stored` ist der gemerkte Store, `start`
    /// liefert Ordner und Öffner (nil, wenn es selbst einen Store gemerkt hat), `keep` merkt ein
    /// Ergebnis, `opened` sieht nur das eigene Öffnen. Das Öffnen läuft außerhalb des Main Actors.
    private func openOnce(
        _ key: String, create: Bool, stored: () -> (any MarkupStore)?,
        start: () throws(MarkupFailure) -> (
            root: URL?, open: @Sendable () throws(MarkupFailure) -> (any MarkupStore)?
        )?,
        keep: (Result<(any MarkupStore)?, MarkupFailure>, URL?) -> Void,
        opened: (Result<(any MarkupStore)?, MarkupFailure>) -> Void = { _ in }
    ) async throws(MarkupFailure) -> (any MarkupStore)? {
        while let running = markupOpening[key] {
            let result = await running.task.value
            if markupOpening[key]?.task == running.task { markupOpening[key] = nil }
            keep(result, running.root)
            if let store = stored() { return store }
            if !create { return try result.get() }
        }
        if let store = stored() { return store }
        guard let (root, open) = try start() else { return stored() }
        let task = Task.detached(priority: .userInitiated) { () -> Result<(any MarkupStore)?, MarkupFailure> in
            do throws(MarkupFailure) {
                return .success(try open())
            } catch {
                return .failure(error)
            }
        }
        markupOpening[key] = (task, root)
        let result = await task.value
        if markupOpening[key]?.task == task { markupOpening[key] = nil }
        opened(result)
        keep(result, root)
        if let store = stored() { return store }
        return try result.get()
    }

    /// Lag `library.json` oder das eigene Log nicht auf dem Gerät, ist ihr Laden angestoßen.
    /// Das Nachsehen hebt dann die Revision, und offene Dokumente versuchen es erneut, auch
    /// wenn das System die Ankunft nicht meldet (#35). Die Wartezeit verdoppelt sich bis 30 s,
    /// damit eine Datei, die offline nicht kommt, nicht alle 2 s jedes offene Dokument neu
    /// laden lässt.
    private func retryOpening(_ id: String) {
        let tries = openRetries[id, default: 0]
        openRetries[id] = tries + 1
        scheduleFollowUp(id, after: min(followUp * (1 << min(tries, 5)), .seconds(30)))
    }

    /// Merkt einen geöffneten Store, solange es die Bibliothek gibt; ein umgezogener Ordner
    /// nimmt ihn mit. Ist die Bibliothek inzwischen entfernt, wartet er unter seinem Ordner
    /// (`root`), damit derselbe Ordner keinen zweiten bekommt.
    private func keep(_ result: Result<(any MarkupStore)?, MarkupFailure>, for id: String, root: URL) {
        guard case .success(let store?) = result else { return }
        guard let url = entry(id)?.url else {
            let path = Self.canonicalPath(root)
            if retiredStores[path] == nil { retiredStores[path] = store }
            return
        }
        guard markupStores[id] == nil else { return }
        markupStores[id] = store
        store.setRoot(url)
    }

    /// Pfad ohne Symlinks (`/var` wird `/private/var`), damit derselbe Ordner beim
    /// Hinzufügen und nach dem Auflösen des Bookmarks gleich heißt.
    static func canonicalPath(_ url: URL) -> String {
        url.standardizedFileURL.resolvingSymlinksInPath().path
    }

    private static func now() -> UInt64 {
        FolderScanner.milliseconds(Date())
    }

    // MARK: Ansicht

    /// Ort der Datei eines Eintrags auf dem Gerät, `nil` ohne erreichbare Bibliothek.
    func url(of item: CatalogItem) -> URL? {
        guard let library = item.libraryID, let root = entry(library)?.url else { return nil }
        return item.document.path.split(separator: "/").reduce(root) {
            $0.appendingPathComponent(String($1))
        }
    }

    /// Ort der Datei eines Eintrags zum Öffnen; sonst `nil` mit Meldung in `message`
    /// (fehlt, Bibliothek lädt oder ist nicht erreichbar, Datei nicht geladen).
    func openableURL(of item: CatalogItem) -> URL? {
        switch item.source {
        case .missing:
            message = String(localized: "Die Datei gibt es nicht mehr.")
        case .unavailable:
            message = String(localized: "Die Bibliothek ist nicht erreichbar.")
        case .loading:
            message = String(localized: "Die Bibliothek wird noch eingelesen.")
        case .document:
            guard item.document.isLocal else {
                message = String(localized: "Die Datei liegt noch nicht auf diesem Gerät.")
                return nil
            }
            guard let url = url(of: item) else {
                message = String(localized: "Die Bibliothek ist nicht erreichbar.")
                return nil
            }
            return url
        case .single(let bookmark):
            guard let url = try? FolderBookmark.resolve(bookmark).url else {
                message = String(localized: "Die Datei gibt es nicht mehr.")
                return nil
            }
            return url
        }
        return nil
    }

    /// Titel der Auswahl.
    func title(of selection: LibrarySelection) -> String {
        switch selection {
        case .recent: String(localized: "Zuletzt")
        case .favorites: String(localized: "Favoriten")
        case .library(let id): entry(id)?.name ?? ""
        case .folder(let id, let path):
            entry(id)?.folders.first { $0.path == path }?.name
                ?? String(path.split(separator: "/").last ?? "")
        }
    }

    /// Die Einträge der Auswahl, sortiert wie eingestellt; „Zuletzt“ immer neueste zuerst.
    func items(for selection: LibrarySelection) -> [CatalogItem] {
        switch selection {
        case .recent:
            return recent.map(item(for:))
        case .favorites:
            return favoriteItems()
        case .library(let id):
            guard let entry = entry(id) else { return [] }
            return sorted(entry.documents, library: id)
        case .folder(let id, let path):
            guard let entry = entry(id) else { return [] }
            let prefix = path + "/"
            let documents = entry.documents.filter { $0.folder == path || $0.folder.hasPrefix(prefix) }
            return sorted(documents, library: id)
        }
    }

    private func sorted(_ documents: [LibraryDocument], library: String) -> [CatalogItem] {
        let opened = lastOpened[library] ?? [:]
        return catalog.sort(documents, by: sortKey, ascending: sortAscending, lastOpened: opened)
            .map { documentItem($0, library: library) }
    }

    private func documentItem(_ document: LibraryDocument, library: String) -> CatalogItem {
        // Was die App gerade lädt, zeigt sie als ladend, auch wenn das System es (noch) nicht
        // meldet.
        var document = document
        if !document.isLocal, pending[library]?.contains(document.path) == true {
            document = document.with(.downloading)
        }
        return CatalogItem(
            id: "\(library)/\(document.path)", source: .document(library: library),
            document: document, isFavorite: isFavorite(library: library, path: document.path),
            lastOpenedMs: lastOpened[library]?[document.path] ?? 0)
    }

    /// Favoriten aller Bibliotheken, sortiert wie eingestellt; ohne Treffer hinten als „Fehlt“.
    private func favoriteItems() -> [CatalogItem] {
        var found: [String: CatalogItem] = [:]
        var keyed: [LibraryDocument] = []
        var opened: [String: UInt64] = [:]
        var missing: [CatalogItem] = []
        for favorite in favorites {
            let document = entry(favorite.library)?.documents.first { $0.path == favorite.path }
            guard let document else {
                missing.append(missingItem(library: favorite.library, path: favorite.path))
                continue
            }
            // Die Kennung der Bibliothek vorn hält gleiche Pfade zweier Bibliotheken auseinander.
            let key = "\(favorite.library)/\(document.path)"
            found[key] = documentItem(document, library: favorite.library)
            keyed.append(
                LibraryDocument(
                    path: key, name: document.name, folder: document.folder, size: document.size,
                    modifiedMs: document.modifiedMs, availability: document.availability))
            opened[key] = lastOpened[favorite.library]?[document.path]
        }
        let order = catalog.sort(keyed, by: sortKey, ascending: sortAscending, lastOpened: opened)
        return order.compactMap { found[$0.path] } + missing
    }

    private func item(for recent: ShelfRecent) -> CatalogItem {
        switch recent.target {
        case .library(let id, let path):
            if let document = entry(id)?.documents.first(where: { $0.path == path }) {
                return documentItem(document, library: id)
            }
            return missingItem(library: id, path: path)
        case .single(let name, let bookmark):
            let document = LibraryDocument(
                path: name, name: Self.displayName(name), folder: "", size: recent.size,
                modifiedMs: recent.modifiedMs, availability: .local)
            return CatalogItem(
                id: "single/\(bookmark.base64EncodedString())", source: .single(bookmark: bookmark),
                document: document, isFavorite: false, lastOpenedMs: recent.openedMs)
        }
    }

    /// „Fehlt“ nur bei eingelesener Bibliothek; lädt sie noch oder ist sie nicht erreichbar,
    /// ist die Datei womöglich da.
    private func missingItem(library: String, path: String) -> CatalogItem {
        let status = entry(library)?.status
        let parts = path.split(separator: "/")
        let document = LibraryDocument(
            path: path, name: Self.displayName(String(parts.last ?? "")),
            folder: parts.dropLast().joined(separator: "/"), size: 0, modifiedMs: 0,
            availability: .notDownloaded)
        return CatalogItem(
            id: "missing/\(library)/\(path)", source: status == .ready ? .missing : status == .loading ? .loading : .unavailable,
            document: document,
            isFavorite: isFavorite(library: library, path: path), lastOpenedMs: 0,
            favoriteLibrary: library)
    }

    /// Dateiname ohne `.pdf`.
    private static func displayName(_ file: String) -> String {
        file.lowercased().hasSuffix(".pdf") ? String(file.dropLast(4)) : file
    }
}

extension LibraryDocument {
    /// Dasselbe Dokument mit anderem Zustand.
    func with(_ availability: FileAvailability) -> LibraryDocument {
        LibraryDocument(
            path: path, name: name, folder: folder, size: size, modifiedMs: modifiedMs,
            availability: availability)
    }
}

/// Lädt über `FileManager` aus iCloud.
struct SystemDownloads: DownloadControl {
    func start(_ url: URL) throws {
        try FileManager.default.startDownloadingUbiquitousItem(at: url)
    }

    func state(_ url: URL) -> DownloadState {
        // Frische URL, damit keine zwischengespeicherten Werte gelten.
        let url = URL(fileURLWithPath: url.path)
        // Auch für eine ausgelagerte Datei, von der nur der Platzhalter da ist, liefert das
        // System die Werte unter ihrem echten Namen, wenn es sie kennt.
        let values = try? url.resourceValues(forKeys: [
            .ubiquitousItemDownloadingStatusKey, .ubiquitousItemDownloadingErrorKey,
        ])
        if let error = values?.ubiquitousItemDownloadingError {
            return .failed(error.localizedDescription)
        }
        if FileManager.default.fileExists(atPath: url.path) {
            // Ohne Werte lieber weiter warten als raten; ohne Status liegt die Datei nicht
            // in iCloud und ist lokal.
            guard let values else { return .pending }
            return values.ubiquitousItemDownloadingStatus == .notDownloaded ? .pending : .local
        }
        let placeholder = url.deletingLastPathComponent()
            .appendingPathComponent(".\(url.lastPathComponent).icloud")
        return FileManager.default.fileExists(atPath: placeholder.path) ? .pending : .gone
    }
}
