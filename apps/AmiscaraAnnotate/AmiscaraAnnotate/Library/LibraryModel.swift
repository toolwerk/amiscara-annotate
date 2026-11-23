// Zustand der Bibliotheken der App: Ordner, Zugriff, eingelesene PDFs, Favoriten,
// „Zuletzt“ und wie die Ansicht sortiert (docs/app.md, Abschnitt „Bibliothek“).
import Foundation
import Observation
import OSLog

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

@MainActor
@Observable
final class LibraryModel {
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
        var documents: [LibraryDocument] = []
        var folders: [LibraryFolder] = []
    }

    private(set) var libraries: [Entry] = []
    private(set) var favorites: [ShelfFavorite] = []
    private(set) var recent: [ShelfRecent] = []
    /// Zuletzt geöffnet je Bibliothek und Pfad, aus „Zuletzt“.
    private(set) var lastOpened: [String: [String: UInt64]] = [:]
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
    private static let log = Logger(subsystem: "net.staude.amiscara.annotate", category: "library")

    /// `shelf` ist das Regal oder die Meldung, warum es sich nicht lesen lässt.
    init(
        shelf: Result<any ShelfStore, ShelfFailure>, catalog: any LibraryCatalog,
        defaults: UserDefaults = .standard
    ) {
        self.defaults = defaults
        self.catalog = catalog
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
            old[record.id] ?? Entry(id: record.id, name: record.name, url: nil, status: .loading)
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
        releaseAccess(id)
        let resolved: (url: URL, stale: Bool)
        do {
            resolved = try FolderBookmark.resolve(record.bookmark)
        } catch {
            setStatus(id, .unreachable(String(localized: "Ordner nicht gefunden")), url: nil)
            return
        }
        let url = resolved.url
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
            } catch {
                // Das alte Bookmark gilt noch; beim nächsten Start wird es erneut versucht.
                Self.log.error("Bookmark nicht erneuert: \(String(describing: error), privacy: .public)")
            }
        }
        setStatus(id, .loading, url: url)
        scan(id)
    }

    private func scan(_ id: String) {
        guard let url = entry(id)?.url else { return }
        let generation = (scans[id] ?? 0) + 1
        scans[id] = generation
        let catalog = catalog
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
            guard scans[id] == generation, let index = libraries.firstIndex(where: { $0.id == id })
            else { return }
            switch result {
            case .success(let (documents, folders)):
                libraries[index].documents = documents
                libraries[index].folders = folders
                libraries[index].status = .ready
            case .failure(let error):
                libraries[index].documents = []
                libraries[index].folders = []
                libraries[index].status = .unreachable(Self.reason(error))
            }
        }
    }

    private func setStatus(_ id: String, _ status: Status, url: URL?) {
        guard let index = libraries.firstIndex(where: { $0.id == id }) else { return }
        libraries[index].status = status
        libraries[index].url = url
        if url == nil {
            libraries[index].documents = []
            libraries[index].folders = []
        }
    }

    private func releaseAccess(_ id: String) {
        accessed.removeValue(forKey: id)?.stopAccessingSecurityScopedResource()
    }

    private static func reason(_ error: FolderScanError) -> String {
        switch error {
        case .unreadable(let detail): String(localized: "Nicht lesbar: \(detail)")
        case .unknownSize(let path): String(localized: "Größe unbekannt: \(path)")
        }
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

    /// Entfernt die Bibliothek nur aus der App; Ordner und Dateien bleiben.
    func removeLibrary(_ id: String) {
        guard let shelf else { return }
        do {
            try shelf.removeLibrary(id: id)
        } catch {
            message = error.message
            return
        }
        releaseAccess(id)
        libraries.removeAll { $0.id == id }
        loadLibraries()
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
        CatalogItem(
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
                    modifiedMs: document.modifiedMs, isLocal: document.isLocal))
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
                modifiedMs: recent.modifiedMs, isLocal: true)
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
            folder: parts.dropLast().joined(separator: "/"), size: 0, modifiedMs: 0, isLocal: false)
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
