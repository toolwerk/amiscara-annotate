// Einzige Stelle der App mit den erzeugten Typen aus annotate_ffi.swift.
// Die übrige App sieht nur CoreSession, CoreDocument, CoreReadingStore, CoreError,
// CoreCatalog, CoreShelf, CoreSearchIndex, CoreAnnotator, CoreMarkupStore und die eigenen
// Typen aus Library/LibraryTypes.swift und Document/MarkupTypes.swift.
import CoreGraphics
import Foundation
import Synchronization
import os
#if os(macOS)
import AppKit
#endif

extension CoreError {
    /// Fehler eines Aufrufs des Kerns.
    init(_ error: any Error) {
        guard let error = error as? AnnotateError else {
            self = .other(String(describing: error))
            return
        }
        switch error {
        case .LibraryNotFound(let message): self = .engineUnavailable(message)
        case .FileNotFound: self = .fileNotReadable
        case .InvalidPdf: self = .notAPDF
        case .Password: self = .passwordProtected
        case .UnknownDocument(let message), .PageOutOfRange(let message),
            .InvalidTile(let message), .Engine(let message), .Storage(let message),
            .Index(let message), .Cancelled(let message):
            self = .other(message)
        }
    }
}

/// Die Sitzung des Kerns, eine für die ganze App: PDFium wird nur einmal geladen.
final class CoreSession: Sendable {
    /// Die Sitzung der App, beim ersten Zugriff angelegt.
    static let shared: Result<CoreSession, CoreError> = {
        do throws(CoreError) {
            return .success(try CoreSession())
        } catch {
            return .failure(error)
        }
    }()

    fileprivate let session: AnnotateSession

    /// PDFium liegt eingebettet in Frameworks/pdfium.framework (Mac und iPad).
    private init() throws(CoreError) {
        guard let frameworks = Bundle.main.privateFrameworksURL else {
            throw .engineUnavailable("Frameworks-Ordner der App fehlt")
        }
        let library = frameworks.appendingPathComponent("pdfium.framework/pdfium")
        do {
            session = try AnnotateSession(pdfiumLibrary: library.path)
        } catch {
            throw CoreError(error)
        }
    }

    /// Öffnet ein PDF außerhalb des Main Actors und liest die Größen aller Seiten.
    /// Ist es geschützt, wirft es ohne oder mit falschem `password` `.passwordProtected`.
    func open(url: URL, password: String? = nil) async throws(CoreError) -> CoreDocument {
        let session = session
        let result = await Task.detached(priority: .userInitiated) {
            () -> Result<CoreDocument, CoreError> in
            do {
                let document = try session.open(path: url.path, password: password)
                var sizes: [CGSize] = []
                sizes.reserveCapacity(Int(document.pageCount()))
                for page in 0..<document.pageCount() {
                    let size = try document.pageSize(page: page)
                    sizes.append(
                        CGSize(width: Self.usable(size.width), height: Self.usable(size.height)))
                }
                return .success(CoreDocument(document: document, pageSizes: sizes))
            } catch {
                return .failure(CoreError(error))
            }
        }.value
        return try result.get()
    }

    /// Rendert die erste Seite des PDFs unter `url` ganz, die längere Kante `maxEdge` Pixel
    /// lang, außerhalb des Main Actors; für das Raster der Bibliothek.
    func thumbnail(url: URL, maxEdge: Int) async throws(CoreError) -> CGImage {
        let session = session
        let edge = UInt32(clamping: maxEdge)
        let result = await Task.detached(priority: .utility) { () -> Result<CGImage, CoreError> in
            do {
                let tile = try session.thumbnail(path: url.path, maxEdgePx: edge)
                return CoreDocument.image(of: tile).map(Result.success)
                    ?? .failure(.other("Titelseite ergibt kein Bild"))
            } catch {
                return .failure(CoreError(error))
            }
        }.value
        return try result.get()
    }

    /// Rendert die Seite `page` des PDFs unter `url` ganz, die längere Kante `maxEdge` Pixel
    /// lang, mit den Rechtecken des Treffers `hit`, außerhalb des Main Actors; für die
    /// Vorschau der Suche.
    func pagePreview(url: URL, page: Int, maxEdge: Int, hit: SearchTarget?)
        async throws(CoreError) -> PagePreviewImage
    {
        let session = session
        let edge = UInt32(clamping: maxEdge)
        let range = hit.map {
            CharRange(start: UInt32(clamping: $0.charStart), count: UInt32(clamping: $0.charCount))
        }
        let result = await Task.detached(priority: .userInitiated) {
            () -> Result<PagePreviewImage, CoreError> in
            do {
                let preview = try session.pagePreview(
                    path: url.path, page: UInt32(clamping: page), maxEdgePx: edge, hit: range)
                guard let image = CoreDocument.image(of: preview.tile) else {
                    return .failure(.other("Seite ergibt kein Bild"))
                }
                return .success(
                    PagePreviewImage(
                        image: image,
                        pageSize: CGSize(width: CGFloat(preview.width), height: CGFloat(preview.height)),
                        rects: preview.rects.map(\.cgRect)))
            } catch {
                return .failure(CoreError(error))
            }
        }.value
        return try result.get()
    }

    /// Öffnet den Volltextindex der Bibliothek `id` mit dem Ordner `root` im Cache der App;
    /// er liest erst nach dem ersten `update`.
    func openIndex(id: String, root: URL) throws(CoreError) -> CoreSearchIndex {
        guard let caches = AppFolders.caches else { throw .other("Cache-Ordner der App fehlt") }
        let folder = caches.appending(path: "index", directoryHint: .isDirectory)
            .appending(path: id, directoryHint: .isDirectory)
        let files = CoreLibraryFiles(root: root)
        do {
            let index = try session.openIndex(files: files, dir: folder.path)
            return CoreSearchIndex(index: index, files: files, folder: folder)
        } catch {
            throw CoreError(error)
        }
    }

    /// Ein unbrauchbares Seitenmaß (nicht endlich, 0 oder negativ) wird 1 pt, damit
    /// es das Layout nicht vergiftet; die Seite bleibt dann weiß. Gültige Maße bleiben
    /// unverändert, weil der Kern mit dem echten Maß rendert.
    private static func usable(_ value: Float) -> CGFloat {
        value.isFinite && value > 0 ? CGFloat(value) : 1
    }
}

/// Ziel eines Links. Webadressen kommen nur mit `http`, `https` und `mailto` aus dem Kern.
enum CoreLink: Equatable, Sendable {
    /// Stelle im Dokument: Seite ab 0 und der Punkt der Seite oben links in der Ansicht,
    /// `nil` lässt diese Achse.
    case page(Int, left: CGFloat?, top: CGFloat?)
    /// Adresse außerhalb, wird erst nach Rückfrage geöffnet.
    case web(URL)
}

/// Ein offenes Dokument. Wird es freigegeben, schließt der Kern es.
final class CoreDocument: TileRenderer {
    fileprivate let document: AnnotateDocument
    /// Größe jeder Seite in Punkten, Index ab 0.
    let pageSizes: [CGSize]

    fileprivate init(document: AnnotateDocument, pageSizes: [CGSize]) {
        self.document = document
        self.pageSizes = pageSizes
    }

    /// Rendert eine Kachel außerhalb des Main Actors, eingefärbt in `style`. `rect` in
    /// Pixeln der mit `scale` (Pixel je Punkt) skalierten Seite.
    func renderTile(page: Int, rect: TilePixelRect, scale: Double, style: TileStyle, priority: TilePriority)
        async throws(CoreError) -> CGImage
    {
        try await render(
            page: page, rect: rect, scale: scale, style: Self.pageStyle(style),
            priority: priority == .visible ? .visible : .thumbnail)
    }

    /// Die Gliederung des PDFs, flach in Lesereihenfolge, außerhalb des Main Actors gelesen.
    func outline() async throws(CoreError) -> [OutlineItem] {
        let document = document
        let result = await Task.detached(priority: .userInitiated) {
            () -> Result<[OutlineItem], CoreError> in
            do {
                let entries = try document.outline()
                return .success(
                    entries.enumerated().map { index, entry in
                        OutlineItem(
                            id: index, title: entry.title, level: Int(entry.level),
                            page: entry.page.map(Int.init),
                            top: entry.top.flatMap { $0.isFinite ? CGFloat($0) : nil })
                    })
            } catch {
                return .failure(CoreError(error))
            }
        }.value
        return try result.get()
    }

    /// Wie oben in den Farben des PDFs; der Stift-Spike rendert mit seiner eigenen Kopie
    /// der Kachelansicht nur so.
    func renderTile(page: Int, rect: TilePixelRect, scale: Double) async throws(CoreError) -> CGImage {
        try await render(page: page, rect: rect, scale: scale, style: .normal, priority: .visible)
    }

    private static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "links")
    fileprivate static let searchLogger = Logger(subsystem: "net.staude.amiscara.annotate", category: "search")

    /// Rechtecke der Zeichen `start ..< start + count` des Textes der Seite `page`, eins je
    /// Zeile, in Punkten der Seite; leer bei einem Fehler des Kerns (steht im Log).
    func textRects(page: Int, start: Int, count: Int) async -> [CGRect] {
        guard page >= 0, page <= Int(UInt32.max), start >= 0, count > 0 else { return [] }
        let document = document
        return await Task.detached(priority: .userInitiated) { () -> [CGRect] in
            do {
                return try document.textRects(
                    page: UInt32(page), start: UInt32(clamping: start), count: UInt32(clamping: count)
                ).map(\.cgRect)
            } catch {
                Self.searchLogger.error("Treffer nicht lesbar: \(String(describing: error), privacy: .public)")
                return []
            }
        }.value
    }

    /// Link an `point` der Seite `page` (Punkte der Seite, oben links 0) oder höchstens
    /// `tolerance` Punkte daneben; nil ohne Link und bei einem Fehler des Kerns. Läuft
    /// außerhalb des Main Actors, weil der Kern auf den Render-Worker wartet.
    func link(page: Int, at point: CGPoint, tolerance: CGFloat) async -> CoreLink? {
        guard page >= 0, page <= Int(UInt32.max) else { return nil }
        let document = document
        return await Task.detached(priority: .userInitiated) { () -> CoreLink? in
            do {
                let target = try document.linkAt(
                    page: UInt32(page), x: Float(point.x), y: Float(point.y),
                    tolerance: Float(tolerance))
                return target.flatMap(Self.coreLink)
            } catch {
                Self.logger.error("Link nicht lesbar: \(String(describing: error), privacy: .public)")
                return nil
            }
        }.value
    }

    /// Links der Seite, die die App öffnet, je mit ihrem Text; leer bei einem Fehler.
    func links(page: Int) async -> [(text: String, link: CoreLink)] {
        guard page >= 0, page <= Int(UInt32.max) else { return [] }
        let document = document
        return await Task.detached(priority: .userInitiated) { () -> [(text: String, link: CoreLink)] in
            do {
                return try document.links(page: UInt32(page)).compactMap { entry in
                    Self.coreLink(entry.target).map { (entry.text, $0) }
                }
            } catch {
                Self.logger.error("Links nicht lesbar: \(String(describing: error), privacy: .public)")
                return []
            }
        }.value
    }

    private static func coreLink(_ target: LinkTarget) -> CoreLink? {
        switch target {
        case .page(let page, let left, let top):
            return .page(Int(page), left: left.map { CGFloat($0) }, top: top.map { CGFloat($0) })
        case .web(let uri):
            guard let url = URL(string: uri) else {
                logger.notice("Link mit ungültiger Adresse übergangen")
                return nil
            }
            return .web(url)
        }
    }

    private static func pageStyle(_ style: TileStyle) -> PageStyle {
        switch style {
        case .normal: .normal
        case .sepia: .sepia
        case .night: .night
        }
    }

    /// Gibt die Kachel an den Render-Worker des Kerns und wartet auf einem Thread von GCD
    /// auf sie: Ein blockierendes Warten im kooperativen Pool von Swift könnte bei mehreren
    /// Aufträgen je Fenster alle seine Threads belegen. Wird die Task abgebrochen, bricht
    /// der Kern die Kachel ab, solange sie noch wartet.
    private func render(
        page: Int, rect: TilePixelRect, scale: Double, style: PageStyle, priority: AnnotatePriority
    ) async throws(CoreError) -> CGImage {
        let job = document.requestTile(
            request: TileRequest(
                page: UInt32(page), x: UInt32(rect.x), y: UInt32(rect.y),
                width: UInt32(rect.width), height: UInt32(rect.height),
                scale: Float(scale)),
            style: style, priority: priority)
        let result = await withTaskCancellationHandler {
            await withCheckedContinuation { (continuation: CheckedContinuation<Result<CGImage, CoreError>, Never>) in
                DispatchQueue.global(qos: .userInitiated).async {
                    do {
                        let tile = try job.wait()
                        continuation.resume(
                            returning: Self.image(of: tile).map(Result.success)
                                ?? .failure(.other("Kachel ergibt kein Bild")))
                    } catch {
                        continuation.resume(returning: .failure(CoreError(error)))
                    }
                }
            }
        } onCancel: {
            job.cancel()
        }
        return try result.get()
    }

    /// RGBA8 des Kerns, Zeilen von oben nach unten, als CGImage.
    fileprivate static func image(of tile: Tile) -> CGImage? {
        guard let provider = CGDataProvider(data: tile.rgba as CFData),
            let space = CGColorSpace(name: CGColorSpace.sRGB)
        else { return nil }
        return CGImage(
            width: Int(tile.width), height: Int(tile.height),
            bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: Int(tile.width) * 4,
            space: space,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true,
            intent: .defaultIntent)
    }
}

/// Lesestellen dieses Geräts im Datenordner der App (docs/datenkonzept.md, Abschnitte 2
/// und 10), eine Ablage für die ganze App.
final class CoreReadingStore: ReadingPlaceStore {
    static let shared = CoreReadingStore()
    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "reading")

    private let store: AnnotateReadingStore
    /// Schreibt nacheinander, damit eine ältere Stelle nie eine neuere überschreibt.
    private let queue = DispatchQueue(label: "net.staude.amiscara.annotate.reading", qos: .utility)

    private init() {
        store = AnnotateReadingStore(dataFolder: Self.dataFolder.path)
        #if os(macOS)
        // Auch Fenster, die schon zu sind, haben vielleicht noch Speichern angestoßen:
        // beim Beenden wartet die App darauf.
        let queue = queue
        NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { _ in queue.sync {} }
        #endif
    }

    /// Wartet, bis alles angestoßene Speichern geschrieben ist.
    func waitForPendingSaves() {
        queue.sync {}
    }

    /// Mac: `Application Support/<Bundle-ID>`, iPad: `Application Support` im Container.
    static var dataFolder: URL {
        #if os(macOS)
        URL.applicationSupportDirectory.appending(
            path: Bundle.main.bundleIdentifier ?? "net.staude.amiscara.annotate", directoryHint: .isDirectory)
        #else
        URL.applicationSupportDirectory
        #endif
    }

    /// Gemerkte Stelle des Dokuments am Pfad `path`, aus dem Speicher des Kerns; wartet
    /// auf vorher angestoßenes Speichern, damit keine ältere Stelle kommt.
    func position(for path: String) -> ReadingPlace? {
        let store = store
        return queue.sync { store.position(path: path) }.map(Self.position)
    }

    /// Merkt die Stelle und schreibt die Datei außerhalb des Main Actors, mit `wait`
    /// bis sie geschrieben ist (beim Beenden der App); ein Fehler steht nur im Log.
    func save(_ position: ReadingPlace, for path: String, wait: Bool) {
        let store = store
        let record = Self.record(position)
        let work: @Sendable () -> Void = {
            do {
                try store.setPosition(path: path, position: record)
            } catch {
                Self.logger.error("Lesestelle nicht gespeichert: \(String(describing: error), privacy: .public)")
            }
        }
        if wait { queue.sync(execute: work) } else { queue.async(execute: work) }
    }

    /// Die Ansicht der App zu einer Ansicht des Kerns.
    static func mode(_ view: ReadingView) -> ViewMode {
        switch view {
        case .continuous: .continuous
        case .continuousHorizontal: .continuousHorizontal
        case .singlePage: .singlePage
        case .twoPages: .twoPages
        }
    }

    private static func position(_ record: ReadingPosition) -> ReadingPlace {
        let mode = Self.mode(record.view)
        let zoom: ZoomMode =
            switch record.zoom {
            case .fitWidth: .fitWidth
            case .fitPage: .fitPage
            case .free(let zoom): .free(CGFloat(zoom))
            }
        return ReadingPlace(
            page: Int(record.page), offset: CGFloat(record.offset),
            settings: ViewSettings(mode: mode, coverAlone: record.coverAlone, zoom: zoom))
    }

    static func record(_ position: ReadingPlace) -> ReadingPosition {
        let view: ReadingView =
            switch position.settings.mode {
            case .continuous: .continuous
            case .continuousHorizontal: .continuousHorizontal
            case .singlePage: .singlePage
            case .twoPages: .twoPages
            }
        let zoom: ReadingZoom =
            switch position.settings.zoom {
            case .fitWidth: .fitWidth
            case .fitPage: .fitPage
            case .free(let zoom): .free(zoom: Float(zoom))
            }
        return ReadingPosition(
            page: UInt32(clamping: max(position.page, 0)), offset: Float(position.offset), view: view,
            coverAlone: position.settings.coverAlone, zoom: zoom)
    }
}

// MARK: Bibliothek

/// Katalog einer Bibliothek: PDFs, Ordner und Sortierung aus dem Kern.
struct CoreCatalog: LibraryCatalog {
    /// Die PDFs der eingelesenen Dateien, ohne Begleitordner, Versteckte und Nicht-PDFs.
    func documents(_ files: [ScannedFile]) -> [LibraryDocument] {
        catalogDocuments(
            files: files.map {
                FileEntry(
                    path: $0.path, size: $0.size, modified: $0.modifiedMs,
                    state: Self.state($0.availability))
            }
        ).map(Self.document)
    }

    /// Die Ordner mit PDFs, sortiert wie ein Baum.
    func folders(_ documents: [LibraryDocument]) -> [LibraryFolder] {
        catalogFolders(documents: documents.map(Self.entry)).map {
            LibraryFolder(path: $0.path, name: $0.name, depth: Int($0.depth), count: Int($0.count))
        }
    }

    /// `documents` sortiert; `lastOpened` ordnet einem Pfad die Zeit des letzten Öffnens zu.
    func sort(
        _ documents: [LibraryDocument], by key: LibrarySortKey, ascending: Bool,
        lastOpened: [String: UInt64]
    ) -> [LibraryDocument] {
        catalogSort(
            documents: documents.map(Self.entry), key: Self.key(key), ascending: ascending,
            lastOpened: lastOpened
        ).map(Self.document)
    }

    private static func key(_ key: LibrarySortKey) -> SortKey {
        switch key {
        case .name: .name
        case .lastOpened: .lastOpened
        case .modified: .modified
        case .size: .size
        }
    }

    private static func document(_ document: CatalogDocument) -> LibraryDocument {
        LibraryDocument(
            path: document.path, name: document.name, folder: document.folder,
            size: document.size, modifiedMs: document.modifiedMs,
            availability: Self.availability(document.state))
    }

    private static func entry(_ document: LibraryDocument) -> CatalogDocument {
        CatalogDocument(
            path: document.path, name: document.name, folder: document.folder,
            size: document.size, modifiedMs: document.modifiedMs,
            state: Self.state(document.availability))
    }

    fileprivate static func state(_ availability: FileAvailability) -> FileState {
        switch availability {
        case .local: .local
        case .notDownloaded: .notDownloaded
        case .downloading: .downloading
        }
    }

    private static func availability(_ state: FileState) -> FileAvailability {
        switch state {
        case .local: .local
        case .notDownloaded: .notDownloaded
        case .downloading: .downloading
        }
    }
}

/// Bibliotheken, Favoriten und „Zuletzt“ dieses Geräts im Datenordner der App.
/// Jeder Aufruf liest oder schreibt kleine Dateien und läuft auf dem Main Actor.
@MainActor
final class CoreShelf: ShelfStore {
    private let shelf: AnnotateShelf

    /// Liest das Regal aus `folder`, dem Datenordner der App.
    init(folder: URL) throws(ShelfFailure) {
        do {
            shelf = try AnnotateShelf.open(dataFolder: folder.path)
        } catch {
            throw Self.failure(error)
        }
    }

    func libraries() throws(ShelfFailure) -> [ShelfLibrary] {
        try call {
            try shelf.libraries().map {
                ShelfLibrary(id: $0.id, name: $0.name, path: $0.path, bookmark: $0.bookmark)
            }
        }
    }

    func addLibrary(id: String, name: String, path: String, bookmark: Data) throws(ShelfFailure) {
        try call { try shelf.addLibrary(id: id, name: name, path: path, bookmark: bookmark) }
    }

    func updateLibrary(id: String, path: String, bookmark: Data) throws(ShelfFailure) {
        try call { try shelf.updateLibrary(id: id, path: path, bookmark: bookmark) }
    }

    func removeLibrary(id: String) throws(ShelfFailure) {
        try call { try shelf.removeLibrary(id: id) }
    }

    func setFavorite(library: String, path: String, _ favorite: Bool) throws(ShelfFailure) {
        try call { try shelf.setFavorite(library: library, path: path, favorite: favorite) }
    }

    func favorites() throws(ShelfFailure) -> [ShelfFavorite] {
        try call { try shelf.favorites().map { ShelfFavorite(library: $0.library, path: $0.path) } }
    }

    func noteOpened(_ recent: ShelfRecent) throws(ShelfFailure) {
        let target: RecentTarget =
            switch recent.target {
            case .library(let id, let path): .library(library: id, path: path)
            case .single(let name, let bookmark): .single(name: name, bookmark: bookmark)
            }
        try call {
            try shelf.noteOpened(
                recent: Recent(
                    target: target, size: recent.size, modifiedMs: recent.modifiedMs,
                    openedMs: recent.openedMs))
        }
    }

    func recent() throws(ShelfFailure) -> [ShelfRecent] {
        try call {
            try shelf.recent().map { recent in
                let target: ShelfRecentTarget =
                    switch recent.target {
                    case .library(let library, let path): .library(id: library, path: path)
                    case .single(let name, let bookmark): .single(name: name, bookmark: bookmark)
                    }
                return ShelfRecent(
                    target: target, size: recent.size, modifiedMs: recent.modifiedMs,
                    openedMs: recent.openedMs)
            }
        }
    }

    func lastOpened(library: String) throws(ShelfFailure) -> [String: UInt64] {
        try call { try shelf.lastOpened(library: library) }
    }

    private func call<T>(_ body: () throws -> T) throws(ShelfFailure) -> T {
        do {
            return try body()
        } catch {
            throw Self.failure(error)
        }
    }

    private static func failure(_ error: any Error) -> ShelfFailure {
        guard let error = error as? ShelfError else { return .io(String(describing: error)) }
        switch error {
        case .NewerFormat: return .newerFormat
        case .AlreadyKnown: return .alreadyKnown
        case .Nested(let name): return .nested(name)
        case .UnknownLibrary: return .unknownLibrary
        case .Io(let detail): return .io(detail)
        }
    }
}

extension PageRect {
    /// Das Rechteck in Punkten der Seite, oben links 0.
    fileprivate var cgRect: CGRect {
        CGRect(
            x: CGFloat(left), y: CGFloat(top), width: CGFloat(right - left), height: CGFloat(bottom - top))
    }
}

// MARK: Suche

/// Dateizugriff einer Bibliothek für den Index und die Markierungen (Datenkonzept 6.4): liest
/// koordiniert Dateien unter ihrem Ordner, ohne auf iCloud zu warten. Der Ordner lässt sich
/// ändern, wenn die Bibliothek ihm nach dem Umbenennen folgt.
final class CoreLibraryFiles: LibraryFiles, @unchecked Sendable {
    private let lock = NSLock()
    private var root: URL
    /// Ob angehängt und geladen werden darf: für die Markierungen ja, für den Index nein.
    private let writes: Bool

    init(root: URL, writes: Bool = false) {
        self.root = root
        self.writes = writes
    }

    func setRoot(_ root: URL) {
        lock.withLock { self.root = root }
    }

    private func url(of path: String) -> URL {
        let root = lock.withLock { self.root }
        return path.split(separator: "/").reduce(root) { $0.appendingPathComponent(String($1)) }
    }

    func list() throws -> [FileEntry] {
        let root = lock.withLock { self.root }
        return try Self.entries(of: root, prefix: "")
    }

    /// Nur der Ordner `folder` (relativ, endet auf `/`), etwa die Logs: So läuft der Abgleich
    /// nicht bei jeder Änderung über alle PDFs (#35). Ein fehlender Ordner ist leer.
    func listFolder(folder: String) throws -> [FileEntry] {
        let url = url(of: folder)
        var isFolder: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isFolder) else { return [] }
        guard isFolder.boolValue else { throw FileAccessError.Io(detail: "\(folder) ist kein Ordner") }
        return try Self.entries(of: url, prefix: folder.hasSuffix("/") ? folder : folder + "/")
    }

    /// Ob der Ordner `folder` (relativ, endet auf `/`) da ist, ohne ihn abzulaufen: Der Kern
    /// fragt das vor jedem Schreiben für den Begleitordner (#238). Fehlt die Wurzel, etwa auf
    /// einem ausgehängten Laufwerk, ist er nicht da; ausgelagerte Dateien darin ändern nichts.
    func folderExists(folder: String) throws -> Bool {
        LibraryFileReader.folderExists(url: url(of: folder))
    }

    private static func entries(of root: URL, prefix: String) throws -> [FileEntry] {
        do throws(FolderScanError) {
            return try FolderScanner.scan(root: root).map {
                FileEntry(
                    path: prefix + $0.path, size: $0.size, modified: $0.modifiedMs,
                    state: CoreCatalog.state($0.availability))
            }
        } catch {
            throw FileAccessError.Io(detail: String(describing: error))
        }
    }

    /// Liest koordiniert und wartet nie auf iCloud: Eine ausgelagerte Datei, auch die
    /// Kennungsdatei der Bibliothek, kommt als `NotDownloaded` zurück (`LibraryFileReader`).
    func readFrom(path: String, offset: UInt64) throws -> Data {
        do throws(LibraryReadError) {
            return try LibraryFileReader.read(url: url(of: path), from: offset)
        } catch {
            switch error {
            case .notFound: throw FileAccessError.NotFound
            case .notDownloaded: throw FileAccessError.NotDownloaded
            case .failed(let detail): throw FileAccessError.Io(detail: detail)
            }
        }
    }

    /// Hängt an (nur für die Markierungen, `writes`): koordiniert, mit `F_FULLFSYNC`
    /// (`LibraryFileWriter`). Der Index schreibt nicht in die Bibliothek.
    func append(path: String, data: Data) throws {
        guard writes else { throw FileAccessError.Io(detail: "Der Index schreibt nicht in die Bibliothek") }
        do throws(LibraryWriteError) {
            try LibraryFileWriter.append(url: url(of: path), data: data)
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    /// Legt eine Datei nur an, wenn dort noch nichts liegt (nur für die Markierungen,
    /// `writes`): so bekommt eine Bibliothek genau eine `library.json` (#157).
    func createNew(path: String, data: Data) throws -> Bool {
        guard writes else { throw FileAccessError.Io(detail: "Der Index schreibt nicht in die Bibliothek") }
        // Nie hinter einem Link (#58): Dateien `adopted-…` entstehen gerade dann, wenn ein
        // Geräteordner leer erscheint, wie hinter einem Link.
        do throws(LibraryWriteError) {
            let target = try LibraryFileWriter.removableURL(root: lock.withLock { self.root }, path: path)
            return try LibraryFileWriter.createNew(url: target, data: data)
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    /// Ersetzt den Geräteeintrag ganz (nur für die Markierungen, `writes`), koordiniert über
    /// eine temporäre Datei (#36); ebenso eine Datei des Live-Exports in seinem Zielordner (#43).
    func replace(path: String, data: Data) throws {
        guard writes else { throw FileAccessError.Io(detail: "Der Index schreibt nicht in die Bibliothek") }
        do throws(LibraryWriteError) {
            try LibraryFileWriter.replace(url: url(of: path), data: data)
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    /// Löscht eine Datei samt iCloud-Platzhalter, koordiniert (nur für die Markierungen,
    /// `writes`): eigene Konfliktkopien nach dem Übernehmen und den verdichteten Stand einer
    /// früheren Gerätekennung (#186).
    func remove(path: String) throws -> Bool {
        guard writes else { throw FileAccessError.Io(detail: "Der Index schreibt nicht in die Bibliothek") }
        // Nur innerhalb der Bibliothek und nie hinter einem Link (LibraryFileWriter.removableURL).
        do throws(LibraryWriteError) {
            let target = try LibraryFileWriter.removableURL(root: lock.withLock { self.root }, path: path)
            return try LibraryFileWriter.remove(url: target)
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    /// Stößt das Laden einer ausgelagerten Datei aus iCloud an (nur für die Markierungen);
    /// der Index lädt nichts.
    func startDownload(path: String) throws {
        guard writes else { throw FileAccessError.Io(detail: "Der Index lädt keine Dateien") }
        do {
            try FileManager.default.startDownloadingUbiquitousItem(at: url(of: path))
        } catch {
            throw FileAccessError.Io(detail: error.localizedDescription)
        }
    }
}

/// Volltextindex einer Bibliothek aus dem Kern (docs/index.md). Die Suche läuft im Thread
/// des Aufrufers, gelesen wird im Hintergrund.
final class CoreSearchIndex: LibrarySearchIndex, @unchecked Sendable {
    /// Aufrufe des Index laufen nebeneinander durch diese Warteschlange, `remove` als Sperre
    /// danach: So hält beim Freigeben niemand mehr den Index, und sein Thread steht, bevor
    /// der Ordner gelöscht wird.
    private let queue = DispatchQueue(
        label: "net.staude.amiscara.annotate.search-index", attributes: .concurrent)
    /// Nur in `queue` lesen und schreiben.
    private var index: AnnotateLibraryIndex?
    private let files: CoreLibraryFiles
    private let folder: URL

    fileprivate init(index: AnnotateLibraryIndex, files: CoreLibraryFiles, folder: URL) {
        self.index = index
        self.files = files
        self.folder = folder
    }

    func update(_ documents: [LibraryDocument]) {
        let entries = documents.map {
            FileEntry(
                path: $0.path, size: $0.size, modified: $0.modifiedMs,
                state: CoreCatalog.state($0.availability))
        }
        queue.sync { index?.update(files: entries) }
    }

    func setRoot(_ root: URL) {
        files.setRoot(root)
    }

    func search(_ query: String, maxDocuments: Int) throws(CoreError) -> SearchResult {
        let result = queue.sync { () -> Result<SearchResult, CoreError> in
            guard let index else { return .success(.empty) }
            do {
                let result = try index.search(
                    query: query, maxDocuments: UInt32(clamping: max(maxDocuments, 0)))
                return .success(
                    SearchResult(
                        documents: result.documents.map(Self.documentHits),
                        documentCount: Int(result.documentCount), pageCount: Int(result.pageCount),
                        notSearched: Int(result.notSearched)))
            } catch {
                return .failure(CoreError(error))
            }
        }
        return try result.get()
    }

    func searchDocument(_ query: String, path: String) throws(CoreError) -> [SearchPageHit] {
        let result = queue.sync { () -> Result<[SearchPageHit], CoreError> in
            guard let index else { return .success([]) }
            do {
                return .success(try index.searchDocument(query: query, path: path).map(Self.pageHit))
            } catch {
                return .failure(CoreError(error))
            }
        }
        return try result.get()
    }

    func status() -> IndexProgress {
        guard let status = queue.sync(execute: { index?.status() }) else { return IndexProgress() }
        return IndexProgress(
            indexed: Int(status.indexed), pending: Int(status.pending), failed: Int(status.failed),
            notDownloaded: Int(status.notDownloaded), busy: status.busy)
    }

    func remove() {
        // Wartet auf laufende Aufrufe; das Freigeben hält den Index an und wartet auf seinen
        // Thread.
        queue.sync(flags: .barrier) { index = nil }
        do {
            try FileManager.default.removeItem(at: folder)
        } catch {
            CoreDocument.searchLogger.notice(
                "Ordner des Index nicht gelöscht: \(String(describing: error), privacy: .public)")
        }
    }

    private static func documentHits(_ hits: DocumentHits) -> SearchDocumentHits {
        SearchDocumentHits(path: hits.path, pageCount: Int(hits.pageCount), pages: hits.pages.map(pageHit))
    }

    private static func pageHit(_ hit: PageHit) -> SearchPageHit {
        SearchPageHit(
            page: Int(hit.page), charStart: Int(hit.charStart), charCount: Int(hit.charCount),
            snippet: hit.snippet,
            highlights: hit.highlights.map { Int($0.start)..<Int($0.start + $0.count) })
    }
}

/// Ordner einer Bibliothek aus dem Kern, damit die Hülle keinen Namen selbst festlegt.
enum CoreLibraryLayout {
    /// Begleitordner relativ zur Wurzel, endet auf `/` (Datenkonzept, Abschnitt 3).
    static let dataFolder = libraryDataFolder()
}

extension LibraryModel {
    /// Die Bibliotheken der App, ein Modell für alle Fenster.
    static let shared: LibraryModel = {
        let shelf: Result<any ShelfStore, ShelfFailure>
        if let folder = AppFolders.data {
            do throws(ShelfFailure) {
                shelf = .success(try CoreShelf(folder: folder))
            } catch {
                shelf = .failure(error)
            }
        } else {
            shelf = .failure(.noDataFolder)
        }
        return LibraryModel(
            shelf: shelf, catalog: CoreCatalog(),
            watch: { FolderWatcher(url: $0, companionFolder: CoreLibraryLayout.dataFolder, onChange: $1) },
            openMarkups: { id, root, create throws(MarkupFailure) in
                switch CoreAnnotator.shared {
                case .success(let annotator): try annotator.openLibrary(id: id, root: root, create: create)
                case .failure(let error): throw error
                }
            },
            openSingleMarkups: { create throws(MarkupFailure) in
                switch CoreAnnotator.shared {
                case .success(let annotator): try annotator.openSingle(create: create)
                case .failure(let error): throw error
                }
            },
            errorLog: (try? CoreAnnotator.shared.get())?.errorLog, syncOnScan: true,
            openIndex: { id, root in
                switch CoreSession.shared {
                case .success(let session):
                    do throws(CoreError) {
                        return try session.openIndex(id: id, root: root)
                    } catch {
                        CoreDocument.searchLogger.error(
                            "Index nicht geöffnet, Suche ohne ihn: \(String(describing: error), privacy: .public)")
                        return nil
                    }
                case .failure(let error):
                    CoreDocument.searchLogger.error(
                        "Index ohne Sitzung des Kerns: \(String(describing: error), privacy: .public)")
                    return nil
                }
            },
            libraryKey: { root in CoreLibraryKey.read(root: root) })
    }()
}

/// Kennung einer Bibliothek aus ihrer `library.json`, ohne sie zu öffnen (#255).
enum CoreLibraryKey {
    /// Ohne lesbare `library.json` zählt nur eine Bibliothek mit Begleitordner als
    /// ungeprüft; eine ohne hat noch keine Kennung.
    static func read(root: URL) -> LibraryKeyRead {
        LibraryKeyRead.of(
            root: root, key: libraryKey(files: CoreLibraryFiles(root: root)),
            dataFolder: CoreLibraryLayout.dataFolder)
    }
}

extension CoreSession {
    /// Vorschau der Suche wie `pagePreview(url:page:maxEdge:hit:)`, mit der Sitzung der App.
    static func preview(url: URL, page: Int, maxEdge: Int, hit: SearchTarget?)
        async throws(CoreError) -> PagePreviewImage
    {
        switch shared {
        case .success(let session): try await session.pagePreview(url: url, page: page, maxEdge: maxEdge, hit: hit)
        case .failure(let error): throw error
        }
    }
}

extension ThumbnailCache {
    /// Titelseiten der App, gerendert vom Kern.
    static let shared = ThumbnailCache { url in
        switch CoreSession.shared {
        case .success(let session): try await session.thumbnail(url: url, maxEdge: ThumbnailCache.edge)
        case .failure(let error): throw error
        }
    }
}

// MARK: Markierungen

extension CoreDocument: TextSelecting {
    func textPosition(page: Int, at point: CGPoint, tolerance: CGFloat) async -> Int? {
        guard page >= 0, page <= Int(UInt32.max), point.x.isFinite, point.y.isFinite else { return nil }
        let document = document
        return await Task.detached(priority: .userInitiated) { () -> Int? in
            do {
                return try document.textPosition(
                    page: UInt32(page), x: Float(point.x), y: Float(point.y),
                    tolerance: Float(min(tolerance, CGFloat(Float.greatestFiniteMagnitude)))
                ).map(Int.init)
            } catch {
                CoreMarkupStore.logger.error("Text nicht lesbar: \(String(describing: error), privacy: .public)")
                return nil
            }
        }.value
    }

    func selectionText(page: Int, range: Range<Int>) async -> String {
        guard page >= 0, page <= Int(UInt32.max), range.lowerBound >= 0 else { return "" }
        let document = document
        return await Task.detached(priority: .userInitiated) { () -> String in
            do {
                return try document.selectionText(
                    page: UInt32(page), start: UInt32(clamping: range.lowerBound),
                    end: UInt32(clamping: range.upperBound))
            } catch {
                CoreMarkupStore.logger.error("Auswahl nicht lesbar: \(String(describing: error), privacy: .public)")
                return ""
            }
        }.value
    }

    /// Fragt den Kern außerhalb des Main Actors nach dem Text der Seite `page`; `fallback` für
    /// eine unmögliche Seite und bei einem Fehler (steht im Log).
    private func readText<Value: Sendable>(
        page: Int, fallback: Value, _ read: @escaping @Sendable (AnnotateDocument, UInt32) throws -> Value
    ) async -> Value {
        guard page >= 0, page <= Int(UInt32.max) else { return fallback }
        let document = document
        return await Task.detached(priority: .userInitiated) { () -> Value in
            do {
                return try read(document, UInt32(page))
            } catch {
                CoreMarkupStore.logger.error("Text nicht lesbar: \(String(describing: error), privacy: .public)")
                return fallback
            }
        }.value
    }

    func pageLines(page: Int) async -> [PageTextLine] {
        await readText(page: page, fallback: []) { document, page in
            try document.pageLines(page: page).map { line in
                PageTextLine(
                    range: Int(line.start)..<Int(line.end), rect: line.rect.cgRect, text: line.text,
                    edges: line.edges.map { CGFloat($0) })
            }
        }
    }

    func charBoundary(page: Int, index: Int, forward: Bool) async -> Int {
        await readText(page: page, fallback: index) { document, page in
            Int(try document.charBoundary(page: page, index: UInt32(clamping: index), forward: forward))
        }
    }

    func wordBoundary(page: Int, index: Int, forward: Bool) async -> Int {
        await readText(page: page, fallback: index) { document, page in
            Int(try document.wordBoundary(page: page, index: UInt32(clamping: index), forward: forward))
        }
    }

    func lineNeighbor(page: Int, index: Int, down: Bool, x: CGFloat?) async -> (index: Int, x: CGFloat)? {
        await readText(page: page, fallback: nil) { document, page in
            try document.lineNeighbor(
                page: page, index: UInt32(clamping: index), down: down, x: x.map { Float($0) }
            ).map { (index: Int($0.index), x: CGFloat($0.x)) }
        }
    }

    func copyAllowed() async -> Bool {
        let document = document
        return await Task.detached(priority: .userInitiated) { document.copyAllowed() }.value
    }
}

extension MarkupFailure {
    /// Fehler eines Aufrufs der Markierungen im Kern.
    init(_ error: any Error) {
        guard let error = error as? MarkupError else {
            self = .failed(String(describing: error))
            return
        }
        switch error {
        case .NotDownloaded: self = .notDownloaded
        case .NotMarkable: self = .notMarkable
        case .UnknownMarkup: self = .unknownMarkup
        case .EmptySelection: self = .emptySelection
        case .ReadOnly: self = .readOnly
        case .NoLibraryId: self = .noLibraryId
        case .Unreachable: self = .unreachable
        case .LibraryChanged: self = .libraryChanged
        case .Signed: self = .signed
        case .NotEmbedDevice: self = .notEmbedDevice
        case .FileChanged: self = .fileChanged
        case .Failed(let message): self = .failed(message)
        }
    }
}

/// Die Kennung dieses Geräts für die Markierungen, eine für die App. Schließt `device.json`
/// von Sicherungen aus, nach dem Öffnen und nach jedem Wechsel der Kennung, und den lokalen
/// Zwischenstand im Cache (docs/app.md, Abschnitt „Markierungen“).
final class CoreAnnotator: Sendable {
    static let shared: Result<CoreAnnotator, MarkupFailure> = {
        guard let data = AppFolders.data, let caches = AppFolders.caches else {
            return .failure(.failed(String(localized: "Datenordner der App fehlt")))
        }
        do throws(MarkupFailure) {
            return .success(try CoreAnnotator(data: data, state: caches.appending(path: "state", directoryHint: .isDirectory)))
        } catch {
            return .failure(error)
        }
    }()

    private let annotator: AnnotateAnnotator
    /// Ordner der lokalen Zwischenstände, je Bibliothek ein Unterordner.
    let stateFolder: URL
    /// Datenordner der App; darin `single/`, die Ablage für Einzeldateien (#164).
    let dataFolder: URL
    /// Kennung, deren `device.json` zuletzt ausgeschlossen wurde.
    private let excluded = Mutex("")

    private init(data: URL, state: URL) throws(MarkupFailure) {
        do {
            try FileManager.default.createDirectory(at: data, withIntermediateDirectories: true)
            annotator = try AnnotateAnnotator(dataFolder: data.path)
        } catch {
            throw MarkupFailure(error)
        }
        stateFolder = state
        dataFolder = data
        checkDevice()
        do {
            try FileManager.default.createDirectory(at: state, withIntermediateDirectories: true)
            try BackupExclusion.exclude(state)
        } catch {
            CoreMarkupStore.logger.error(
                "Zwischenstand nicht von Sicherungen ausgeschlossen: \(String(describing: error), privacy: .public)")
        }
    }

    /// Schließt `device.json` von Sicherungen aus, wenn die Kennung neu ist: Eine neue
    /// Kennung ersetzt die Datei, und der Ausschluss geht mit der alten. Gewechselt wird
    /// sie beim Schreiben, aber auch beim Öffnen und Einlesen einer Bibliothek, deshalb
    /// nach jedem Aufruf des Kerns.
    func checkDevice() {
        let id = annotator.deviceId()
        guard excluded.withLock({ $0 }) != id else { return }
        do {
            try BackupExclusion.exclude(URL(fileURLWithPath: annotator.deviceFile()))
            excluded.withLock { $0 = id }
        } catch {
            CoreMarkupStore.logger.error(
                "Gerätekennung nicht von Sicherungen ausgeschlossen: \(String(describing: error), privacy: .public)")
        }
    }

    /// Das Fehlerprotokoll `errors.jsonl` im Datenordner (#36); es gibt es erst mit dem ersten
    /// Eintrag.
    var errorLog: URL { URL(fileURLWithPath: annotator.errorLog()) }

    /// Öffnet die Markierungen der Bibliothek `id` im Ordner `root`; ohne Begleitordner nil,
    /// außer mit `create`. Liest die Logs, also nicht auf dem Main Actor aufrufen. Fehlt
    /// `library.json`, obwohl Geräte im Begleitordner geschrieben haben, wartet die Bibliothek
    /// auf sie (#193); in einem Ordner, in den allein dieses Gerät schreibt (`alone`), legt der
    /// Kern sie dann gleich neu an, weil dort keine zweite Kennung entstehen kann.
    func openLibrary(id: String, root: URL, create: Bool, alone: Bool = false) throws(MarkupFailure)
        -> CoreMarkupStore?
    {
        let files = CoreLibraryFiles(root: root, writes: true)
        let cache = stateFolder.appending(path: id, directoryHint: .isDirectory)
        let colors = MarkupColor.defaults.map { ColorMeaning(color: $0.hex, meaning: $0.meaning) }
        defer { checkDevice() }
        do {
            let opened =
                alone
                ? try annotator.openLibraryAlone(files: files, cacheDir: cache.path, create: create, colors: colors)
                : try annotator.openLibrary(files: files, cacheDir: cache.path, create: create, colors: colors)
            guard let markups = opened else { return nil }
            return CoreMarkupStore(markups: markups, annotator: self, files: files)
        } catch {
            throw MarkupFailure(error)
        }
    }

    /// Öffnet die Ablage für Einzeldateien: `single/` im Datenordner, aufgebaut wie der Ordner
    /// einer Bibliothek ohne PDFs, also mit `single/Amiscara Annotate/` (Datenkonzept 10, #164).
    /// Sie synchronisiert nicht; ihr Zwischenstand liegt unter `single` im Cache. Ohne
    /// Begleitordner nil, außer mit `create`.
    func openSingle(create: Bool) throws(MarkupFailure) -> CoreMarkupStore? {
        try openLibrary(
            id: "single", root: dataFolder.appending(path: "single", directoryHint: .isDirectory), create: create,
            alone: true)
    }
}

/// Eine offene Datei, wie die Markierungen sie kennen.
final class CoreMarkupDocument: MarkupDocumentRef {
    fileprivate let handle: AnnotateDocumentHandle

    fileprivate init(handle: AnnotateDocumentHandle) {
        self.handle = handle
    }

    var state: MarkupDocumentState {
        switch handle.status() {
        case .document: .document
        case .unknown: .unknown
        case .copy: .copy
        case .ambiguous: .ambiguous
        }
    }
}

/// Breiten und Favoriten der Werkzeuge in `settings.toml` im Datenordner (docs/datenkonzept.md,
/// Abschnitt 10), eine Ablage für die ganze App. Schreibt nacheinander außerhalb des Main
/// Actors wie `CoreReadingStore`; ein Fehler steht nur im Log.
final class CoreToolStore: ToolSettingsStore {
    static let shared = CoreToolStore()
    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "tools")

    private let store: AnnotateToolStore
    private let queue = DispatchQueue(label: "net.staude.amiscara.annotate.tools", qos: .utility)

    private init() {
        store = AnnotateToolStore(dataFolder: CoreReadingStore.dataFolder.path)
        #if os(macOS)
        let queue = queue
        NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { _ in queue.sync {} }
        #endif
    }

    func load() -> (weights: [ToolChoice: LineWeight], presets: [ToolPreset]) {
        let store = store
        let settings = queue.sync { store.settings() }
        var weights: [ToolChoice: LineWeight] = [:]
        for entry in settings.widths { weights[Self.choice(entry.tool)] = Self.weight(entry.width) }
        let presets = settings.favorites.map {
            ToolPreset(tool: Self.choice($0.tool), color: $0.color, weight: Self.weight($0.width))
        }
        return (weights, presets)
    }

    func setWeight(_ weight: LineWeight, for tool: ToolChoice) {
        let store = store
        let kind = Self.kind(tool)
        let width = Self.width(weight)
        queue.async {
            do {
                try store.setWidth(tool: kind, width: width)
            } catch {
                Self.logger.error("Breite nicht gespeichert: \(String(describing: error), privacy: .public)")
            }
        }
    }

    func setPresets(_ presets: [ToolPreset]) {
        let store = store
        let favorites = presets.map {
            ToolFavorite(tool: Self.kind($0.tool), color: $0.color, width: Self.width($0.weight))
        }
        queue.async {
            do {
                try store.setFavorites(favorites: favorites)
            } catch {
                Self.logger.error("Favoriten nicht gespeichert: \(String(describing: error), privacy: .public)")
            }
        }
    }

    private static func kind(_ tool: ToolChoice) -> ToolKind {
        switch tool {
        case .pen: .pen
        case .marker: .marker
        case .fountain: .fountain
        case .highlight: .highlight
        case .underline: .underline
        case .strikeout: .strikeout
        case .squiggly: .squiggly
        case .rect: .rect
        case .ellipse: .ellipse
        case .line: .line
        case .arrow: .arrow
        case .note: .note
        case .textbox: .textbox
        }
    }

    private static func choice(_ kind: ToolKind) -> ToolChoice {
        switch kind {
        case .pen: .pen
        case .marker: .marker
        case .fountain: .fountain
        case .highlight: .highlight
        case .underline: .underline
        case .strikeout: .strikeout
        case .squiggly: .squiggly
        case .rect: .rect
        case .ellipse: .ellipse
        case .line: .line
        case .arrow: .arrow
        case .note: .note
        case .textbox: .textbox
        }
    }

    private static func width(_ weight: LineWeight) -> ToolWidth {
        switch weight {
        case .thin: .thin
        case .medium: .medium
        case .thick: .thick
        }
    }

    private static func weight(_ width: ToolWidth) -> LineWeight {
        switch width {
        case .thin: .thin
        case .medium: .medium
        case .thick: .thick
        }
    }
}

extension ToolBox {
    /// Der Werkzeugkasten der App, mit `settings.toml` im Datenordner.
    static let shared = ToolBox(store: CoreToolStore.shared)
}

/// Autorname und Erscheinungsbild in `settings.toml` im Datenordner (#50, docs/datenkonzept.md,
/// Abschnitt 10). Die Datei ist klein, Lesen und Schreiben laufen im Thread des Aufrufers: Eine
/// Annotation direkt nach dem Eintragen trägt so schon den Namen.
final class CoreAppSettings: AppSettingsStore {
    static let shared = CoreAppSettings()
    private static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "settings")

    private let settings = AnnotateSettings(dataFolder: CoreReadingStore.dataFolder.path)

    private init() {}

    func author() -> String? { settings.author() }

    func setAuthor(_ name: String) -> Bool {
        saved { try settings.setAuthor(name: name) }
    }

    func pageTheme() -> String? { settings.pageTheme() }

    func setPageTheme(_ theme: String) -> Bool {
        saved { try settings.setPageTheme(theme: theme) }
    }

    private func saved(_ write: () throws -> Void) -> Bool {
        do {
            try write()
            return true
        } catch {
            Self.logger.error("Einstellung nicht gespeichert: \(String(describing: error), privacy: .public)")
            return false
        }
    }
}

extension ThemeStore {
    /// Das Erscheinungsbild der App.
    static let shared = ThemeStore(settings: CoreAppSettings.shared)
}

extension AuthorName {
    /// Der Autorname der App.
    static let shared = AuthorName(store: CoreAppSettings.shared)
}

/// Ein Schritt zum Zurücknehmen aus dem Kern.
final class CoreUndoStep: MarkupUndoStep {
    fileprivate let step: AnnotateUndoStep

    fileprivate init(_ step: AnnotateUndoStep) {
        self.step = step
    }

    fileprivate static func wrap(_ step: AnnotateUndoStep?) -> CoreUndoStep? {
        step.map(CoreUndoStep.init)
    }
}

/// Die Markierungen einer Bibliothek aus dem Kern. Jeder Aufruf läuft außerhalb des Main
/// Actors; der Kern sperrt selbst.
final class CoreMarkupStore: MarkupStore {
    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "markups")

    private let markups: AnnotateLibraryMarkups
    private let annotator: CoreAnnotator
    private let files: CoreLibraryFiles

    fileprivate init(markups: AnnotateLibraryMarkups, annotator: CoreAnnotator, files: CoreLibraryFiles) {
        self.markups = markups
        self.annotator = annotator
        self.files = files
    }

    func setRoot(_ root: URL) {
        files.setRoot(root)
    }

    /// Führt `body` außerhalb des Main Actors aus; hat die Gerätekennung dabei gewechselt,
    /// wird die neue von Sicherungen ausgeschlossen.
    private func run<T: Sendable>(_ body: @escaping @Sendable (AnnotateLibraryMarkups) throws -> T)
        async throws(MarkupFailure) -> T
    {
        let markups = markups
        let annotator = annotator
        let result = await Task.detached(priority: .userInitiated) { () -> Result<T, MarkupFailure> in
            defer { annotator.checkDevice() }
            do {
                return .success(try body(markups))
            } catch {
                return .failure(MarkupFailure(error))
            }
        }.value
        return try result.get()
    }

    func identify(path: String) async throws(MarkupFailure) -> any MarkupDocumentRef {
        guard case .success(let session) = CoreSession.shared else {
            throw .failed(String(localized: "Die PDF-Engine läuft nicht."))
        }
        let core = session.session
        let handle = try await run { try $0.identify(session: core, path: path) }
        return CoreMarkupDocument(handle: handle)
    }

    /// Für die Ablage für Einzeldateien: liest nur die Datei, über ihren Ordner, und erkennt sie
    /// an ihrem Namen samt Inhalt (#164).
    func identify(file: URL) async throws(MarkupFailure) -> any MarkupDocumentRef {
        guard case .success(let session) = CoreSession.shared else {
            throw .failed(String(localized: "Die PDF-Engine läuft nicht."))
        }
        let core = session.session
        let folder = CoreLibraryFiles(root: file.deletingLastPathComponent())
        let name = file.lastPathComponent
        let handle = try await run { try $0.identifySingle(session: core, files: folder, name: name) }
        return CoreMarkupDocument(handle: handle)
    }

    func candidates(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> [MarkupCandidate] {
        guard let ref = ref as? CoreMarkupDocument else { return [] }
        let handle = ref.handle
        return try await run { try $0.candidates(handle: handle) }.map {
            MarkupCandidate(
                id: $0.id, path: $0.path, pages: $0.pages.map { Int($0) }, annotations: Int($0.annotations),
                present: $0.present)
        }
    }

    func choose(_ candidate: String?, in ref: any MarkupDocumentRef) async throws(MarkupFailure) {
        guard let ref = ref as? CoreMarkupDocument else { throw .notMarkable }
        let handle = ref.handle
        _ = try await run { try $0.choose(handle: handle, doc: candidate) }
    }

    func markups(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> [MarkupItem]
    {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else { return [] }
        let handle = ref.handle
        let opened = document.document
        return try await run { try $0.markups(handle: handle, document: opened) }.map(Self.item)
    }

    func create(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, range: Range<Int>,
        type: MarkupType, color: String
    ) async throws(MarkupFailure) -> NewMarkup {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument, page >= 0,
            range.lowerBound >= 0
        else { throw .notMarkable }
        let handle = ref.handle
        let opened = document.document
        let kind = Self.kind(type)
        let created = try await run {
            try $0.create(
                handle: handle, document: opened, page: UInt32(clamping: page),
                start: UInt32(clamping: range.lowerBound), end: UInt32(clamping: range.upperBound), kind: kind,
                color: color)
        }
        return Self.new(created)
    }

    private static func new(_ created: CreatedMarkup) -> NewMarkup {
        NewMarkup(item: item(created.markup), undo: CoreUndoStep.wrap(created.undo))
    }

    func setStyle(_ id: String, type: MarkupType, color: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        let kind = Self.kind(type)
        return CoreUndoStep.wrap(try await run { try $0.setStyle(id: id, kind: kind, color: color) }.undo)
    }

    func setNote(_ id: String, text: String?, dropping: [String]) async throws(MarkupFailure) {
        _ = try await run { try $0.setNote(id: id, text: text, dropped: dropping) }
    }

    func setNoteNow(_ id: String, text: String?) {
        do {
            _ = try markups.setNote(id: id, text: text, dropped: [])
        } catch {
            Self.logger.error("Notiz beim Beenden nicht geschrieben: \(String(describing: error), privacy: .public)")
        }
        annotator.checkDevice()
    }

    func delete(_ id: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        CoreUndoStep.wrap(try await run { try $0.delete(id: id) }.undo)
    }

    func deleteAll(_ ids: [String]) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        CoreUndoStep.wrap(try await run { try $0.deleteMany(ids: ids) }.undo)
    }

    func apply(_ step: any MarkupUndoStep) async throws(MarkupFailure) -> MarkupUndoResult {
        guard let core = (step as? CoreUndoStep)?.step else { return .outdated(here: true) }
        let applied = try await run { try $0.applyUndo(step: core) }
        return applied.outdated
            ? .outdated(here: applied.changedHere) : .done(redo: CoreUndoStep.wrap(applied.redo))
    }

    func setWidth(_ id: String, width: CGFloat) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        let points = Double(width)
        return CoreUndoStep.wrap(try await run { try $0.setWidth(id: id, width: points) }.undo)
    }

    func createShape(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, type: MarkupType,
        geometry: ShapeGeometry, color: String, text: String?, width: CGFloat?
    ) async throws(MarkupFailure) -> NewMarkup {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument, page >= 0 else {
            throw .notMarkable
        }
        let handle = ref.handle
        let opened = document.document
        let kind = Self.kind(type)
        let shape = Self.core(geometry)
        let points = width.map { Double($0) }
        let created = try await run {
            try $0.createShape(
                handle: handle, document: opened, page: UInt32(clamping: page), kind: kind, geometry: shape,
                color: color, text: text, width: points)
        }
        return Self.new(created)
    }

    func setGeometry(_ id: String, document: any OpenedDocument, geometry: ShapeGeometry) async throws(MarkupFailure)
        -> (any MarkupUndoStep)?
    {
        guard let document = document as? CoreDocument else { throw .notMarkable }
        let opened = document.document
        let shape = Self.core(geometry)
        return CoreUndoStep.wrap(try await run { try $0.setGeometry(id: id, document: opened, geometry: shape) }.undo)
    }

    func setText(_ id: String, document: any OpenedDocument, text: String, geometry: ShapeGeometry?)
        async throws(MarkupFailure)
    {
        guard let document = document as? CoreDocument else { throw .notMarkable }
        let opened = document.document
        let shape = geometry.map(Self.core)
        _ = try await run { try $0.setText(id: id, document: opened, text: text, geometry: shape) }
    }

    func setTextNow(_ id: String, document: any OpenedDocument, text: String, geometry: ShapeGeometry?) {
        guard let document = document as? CoreDocument else { return }
        do {
            _ = try markups.setText(id: id, document: document.document, text: text, geometry: geometry.map(Self.core))
        } catch {
            Self.logger.error("Textfeld beim Beenden nicht geschrieben: \(String(describing: error), privacy: .public)")
        }
        annotator.checkDevice()
    }

    func createInk(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, tool: InkTool, color: String,
        strokes: [InkStroke]
    ) async throws(MarkupFailure) -> NewMarkup {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument, page >= 0 else {
            throw .notMarkable
        }
        let handle = ref.handle
        let opened = document.document
        let core = Self.core(tool)
        let lines = strokes.map(Self.core)
        let created = try await run {
            try $0.createInk(
                handle: handle, document: opened, page: UInt32(clamping: page), tool: core, color: color, strokes: lines)
        }
        return Self.new(created)
    }

    func moveInk(_ id: String, document: any OpenedDocument, by delta: CGSize) async throws(MarkupFailure)
        -> (any MarkupUndoStep)?
    {
        guard let document = document as? CoreDocument else { throw .notMarkable }
        let opened = document.document
        let dx = Float(delta.width)
        let dy = Float(delta.height)
        return CoreUndoStep.wrap(try await run { try $0.moveInk(id: id, document: opened, dx: dx, dy: dy) }.undo)
    }

    func setInkTool(_ id: String, tool: InkTool) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        let core = Self.core(tool)
        return CoreUndoStep.wrap(try await run { try $0.setInkTool(id: id, tool: core) }.undo)
    }

    func libraryUUID() async -> String? {
        let markups = markups
        return await Task.detached(priority: .userInitiated) { markups.libraryUuid() }.value
    }

    func documentPath(_ doc: String) async throws(MarkupFailure) -> String? {
        try await run { try $0.documentPath(doc: doc) }
    }

    func colors() async -> [MarkupColor] {
        do throws(MarkupFailure) {
            return try await storedColors()
        } catch {
            Self.logger.error("Farben nicht lesbar: \(String(describing: error), privacy: .public)")
            return MarkupColor.defaults
        }
    }

    func storedColors() async throws(MarkupFailure) -> [MarkupColor] {
        try await run { try $0.colors() }.map { MarkupColor(hex: $0.color, meaning: $0.meaning) }
    }

    func setColors(_ colors: [MarkupColor]) async throws(MarkupFailure) {
        let meanings = colors.map { ColorMeaning(color: $0.hex, meaning: $0.meaning) }
        _ = try await run { try $0.setColors(colors: meanings) }
    }

    func adoptCopy(_ ref: any MarkupDocumentRef) async throws(MarkupFailure) {
        guard let ref = ref as? CoreMarkupDocument else { throw .notMarkable }
        let handle = ref.handle
        _ = try await run { try $0.adoptCopy(handle: handle) }
    }

    func reanchor(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> ReanchorSummary
    {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else {
            return ReanchorSummary(total: 0, found: 0, anchored: 0, orphans: [], newVersion: false, pagesNow: 0)
        }
        let handle = ref.handle
        let opened = document.document
        let result = try await run { try $0.reanchor(handle: handle, document: opened) }
        if result.anchored > 0 || !result.orphans.isEmpty {
            Self.logger.info(
                "Neu verankert: \(result.anchored), wiedergefunden \(result.found) von \(result.total), verwaist \(result.orphans.count)"
            )
        }
        return ReanchorSummary(
            total: Int(result.total), found: Int(result.found), anchored: Int(result.anchored),
            orphans: result.orphans.map(Self.orphan), newVersion: result.newVersion,
            pagesBefore: result.pagesBefore.map { Int($0) }, pagesNow: Int(result.pagesNow))
    }

    func placeOrphan(
        _ id: String, of ref: any MarkupDocumentRef, in document: any OpenedDocument, page: Int, range: Range<Int>
    ) async throws(MarkupFailure) {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument, page >= 0,
            range.lowerBound >= 0
        else { throw .notMarkable }
        let handle = ref.handle
        let opened = document.document
        _ = try await run {
            try $0.placeOrphan(
                handle: handle, document: opened, id: id, page: UInt32(clamping: page),
                start: UInt32(clamping: range.lowerBound), end: UInt32(clamping: range.upperBound))
        }
    }

    func keepOrphanAsNote(_ id: String, of ref: any MarkupDocumentRef, in document: any OpenedDocument)
        async throws(MarkupFailure) -> (any MarkupUndoStep)?
    {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else {
            throw .notMarkable
        }
        let handle = ref.handle
        let opened = document.document
        return CoreUndoStep.wrap(
            try await run { try $0.keepOrphanAsNote(handle: handle, document: opened, id: id) }.undo)
    }

    func importPDF(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> Int
    {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else { return 0 }
        let handle = ref.handle
        let opened = document.document
        let result = try await run { try $0.importPdf(handle: handle, document: opened) }
        if result.added > 0 {
            Self.logger.info(
                "Aus dem PDF übernommen: \(result.added) neu, \(result.known) bekannt, \(result.skipped) bleiben im PDF")
        }
        return Int(result.hidden)
    }

    /// Liest neue Zeilen aller Geräte; nil bei einem Fehler, der nur im Log steht.
    func refresh() async -> MarkupRefreshResult? {
        do throws(MarkupFailure) {
            let refreshed = try await run { try $0.refresh() }
            return MarkupRefreshResult(
                changed: Int(clamping: refreshed.changed), evicted: Int(clamping: refreshed.evicted),
                waiting: Int(clamping: refreshed.waiting), quarantined: Int(clamping: refreshed.quarantined))
        } catch {
            Self.logger.notice("Markierungen nicht neu eingelesen: \(String(describing: error), privacy: .public)")
            return nil
        }
    }

    func syncStatus() async throws(MarkupFailure) -> SyncSnapshot {
        let status = try await run { try $0.syncStatus() }
        return SyncSnapshot(
            devices: status.devices.map { device in
                SyncDevice(
                    id: device.device, isThisDevice: device.isThisDevice, entry: Self.entry(device.entry),
                    platform: device.platform, active: device.active, inactiveDays: device.inactiveDays.map(Int.init),
                    latestMs: device.latestMs, bytes: device.bytes, evicted: Int(device.evicted),
                    waiting: Int(device.waiting), gaps: device.gaps.map { SyncGap(after: $0.after, before: $0.before) },
                    silent: device.silent)
            },
            quarantine: status.quarantine.map { line in
                SyncQuarantineLine(
                    path: line.path, device: line.device, offset: line.offset, reason: Self.reason(line.reason),
                    sinceMs: line.sinceMs)
            },
            newerFormat: status.newerFormat, libraryMissing: status.libraryMissing,
            libraryCopies: status.libraryCopies, backupError: status.backupError)
    }

    func backups() async throws(MarkupFailure) -> [LibraryBackup] {
        try await run { try $0.backups() }.map { backup in
            LibraryBackup(
                date: backup.date, library: backup.library, path: backup.path, size: backup.size,
                earlier: backup.earlier)
        }
    }

    func restoreBackup(path: String) async throws(MarkupFailure) -> RestoredBackup {
        let restored = try await run { try $0.restoreBackup(path: path) }
        return RestoredBackup(
            written: Int(restored.written), skipped: Int(restored.skipped), waiting: restored.waiting.count,
            colors: restored.colors, lines: Int(restored.lines))
    }

    func removeDevice(_ device: String) async throws(MarkupFailure) {
        try await run { try $0.removeDevice(device: device) }
    }

    func createLibrary() async throws(MarkupFailure) -> Bool {
        try await run { try $0.createLibrary() }
    }

    private static func entry(_ state: AnnotateEntryState) -> SyncEntryState {
        switch state {
        case .ok: .ok
        case .missing: .missing
        case .evicted: .evicted
        case .unreadable: .unreadable
        }
    }

    private static func reason(_ reason: AnnotateQuarantineReason) -> SyncQuarantineReason {
        switch reason {
        case .rest: .rest
        case .damaged: .damaged
        case .format: .format
        case .newer: .newer
        case .future: .future
        }
    }

    private static func kind(_ type: MarkupType) -> MarkupKind {
        switch type {
        case .highlight: .highlight
        case .underline: .underline
        case .strikeout: .strikeout
        case .squiggly: .squiggly
        case .note: .note
        case .textbox: .textbox
        case .rect: .rect
        case .ellipse: .ellipse
        case .line: .line
        case .arrow: .arrow
        case .ink: .ink
        case .other(let name): .other(name: name)
        }
    }

    private static func core(_ tool: InkTool) -> MarkupInkTool {
        switch tool {
        case .pen: .pen
        case .marker: .marker
        case .fountainPen: .fountain
        case .other(let name): .other(name: name)
        }
    }

    private static func tool(_ core: MarkupInkTool) -> InkTool {
        switch core {
        case .pen: .pen
        case .marker: .marker
        case .fountain: .fountainPen
        case .other(let name): .other(name)
        }
    }

    private static func core(_ stroke: InkStroke) -> MarkupInkStroke {
        MarkupInkStroke(
            points: stroke.points.map {
                MarkupInkPoint(
                    x: Float($0.location.x), y: Float($0.location.y), pressure: Float($0.pressure), timeMs: $0.time,
                    azimuth: Float($0.azimuth), altitude: Float($0.altitude))
            },
            width: Float(stroke.width), height: Float(stroke.height))
    }

    private static func stroke(_ core: MarkupInkStroke) -> InkStroke {
        InkStroke(
            points: core.points.map {
                InkPoint(
                    location: CGPoint(x: CGFloat($0.x), y: CGFloat($0.y)), pressure: CGFloat($0.pressure),
                    time: $0.timeMs, azimuth: CGFloat($0.azimuth), altitude: CGFloat($0.altitude))
            },
            width: CGFloat(core.width), height: CGFloat(core.height))
    }

    private static func type(_ kind: MarkupKind) -> MarkupType {
        switch kind {
        case .highlight: .highlight
        case .underline: .underline
        case .strikeout: .strikeout
        case .squiggly: .squiggly
        case .note: .note
        case .textbox: .textbox
        case .rect: .rect
        case .ellipse: .ellipse
        case .line: .line
        case .arrow: .arrow
        case .ink: .ink
        case .other(let name): .other(name)
        }
    }

    private static func core(_ geometry: ShapeGeometry) -> MarkupGeometry {
        switch geometry {
        case .point(let point): .point(x: Float(point.x), y: Float(point.y))
        case .rect(let rect):
            .rect(left: Float(rect.minX), top: Float(rect.minY), right: Float(rect.maxX), bottom: Float(rect.maxY))
        case .line(let from, let to): .line(x1: Float(from.x), y1: Float(from.y), x2: Float(to.x), y2: Float(to.y))
        }
    }

    private static func geometry(_ core: MarkupGeometry) -> ShapeGeometry {
        switch core {
        case .point(let x, let y): .point(CGPoint(x: CGFloat(x), y: CGFloat(y)))
        case .rect(let left, let top, let right, let bottom):
            .rect(CGRect(x: CGFloat(left), y: CGFloat(top), width: CGFloat(right - left), height: CGFloat(bottom - top)))
        case .line(let x1, let y1, let x2, let y2):
            .line(from: CGPoint(x: CGFloat(x1), y: CGFloat(y1)), to: CGPoint(x: CGFloat(x2), y: CGFloat(y2)))
        }
    }

    private static func corners(_ quad: MarkupQuad) -> MarkupCorners {
        MarkupCorners(
            topLeft: CGPoint(x: CGFloat(quad.x1), y: CGFloat(quad.y1)),
            topRight: CGPoint(x: CGFloat(quad.x2), y: CGFloat(quad.y2)),
            bottomLeft: CGPoint(x: CGFloat(quad.x3), y: CGFloat(quad.y3)),
            bottomRight: CGPoint(x: CGFloat(quad.x4), y: CGFloat(quad.y4)))
    }

    private static func orphan(_ orphan: Orphan) -> OrphanItem {
        OrphanItem(
            id: orphan.id, type: type(orphan.kind), color: orphan.color, quote: orphan.quote,
            page: Int(orphan.page), note: orphan.note,
            reason: orphan.reason == .pageMissing ? .pageMissing : .notFound,
            suggestion: orphan.suggestion.map {
                OrphanItem.Suggestion(
                    page: Int($0.page), chars: Int($0.charStart)..<Int(max($0.charStart, $0.charEnd)),
                    corners: $0.quads.map(Self.corners), text: $0.text, similarity: $0.similarity)
            })
    }

    private static func item(_ markup: Markup) -> MarkupItem {
        MarkupItem(
            id: markup.id, type: type(markup.kind), color: markup.color, opacity: markup.opacity,
            page: Int(markup.page),
            corners: markup.quads.map(Self.corners),
            chars: Int(markup.charStart)..<Int(max(markup.charStart, markup.charEnd)), quote: markup.quote,
            note: markup.note,
            otherNotes: markup.otherNotes.map { NoteVersion(version: $0.version, text: $0.text) },
            time: try? Date(markup.time, strategy: .iso8601), author: markup.author, own: markup.own,
            fromPDF: markup.fromPdf,
            geometry: markup.geometry.map(Self.geometry), lineWidth: markup.lineWidth.map { CGFloat($0) },
            fontSize: markup.fontSize.map { CGFloat($0) }, ink: markup.ink?.map(Self.stroke),
            inkTool: markup.inkTool.map(Self.tool), tags: markup.tags)
    }

    private static func bookmark(_ bookmark: DocumentBookmark) -> BookmarkItem {
        BookmarkItem(
            id: bookmark.id, page: Int(bookmark.page), name: bookmark.name,
            time: try? Date(bookmark.time, strategy: .iso8601), author: bookmark.author, own: bookmark.own,
            tags: bookmark.tags, created: try? Date(bookmark.created, strategy: .iso8601))
    }

    // MARK: Liste, Tags und Lesezeichen

    func setReading(in ref: any MarkupDocumentRef, place: ReadingPlace, final: Bool, moved: Bool)
        async throws(MarkupFailure) -> Bool
    {
        guard let ref = ref as? CoreMarkupDocument else { return false }
        let handle = ref.handle
        let record = CoreReadingStore.record(place)
        return try await run {
            try $0.setReading(
                handle: handle, page: record.page, offset: record.offset, view: record.view, finalSave: final,
                moved: moved)
        }
    }

    func setReadingNow(in ref: any MarkupDocumentRef, place: ReadingPlace, moved: Bool) {
        guard let ref = ref as? CoreMarkupDocument else { return }
        let record = CoreReadingStore.record(place)
        do {
            _ = try markups.setReading(
                handle: ref.handle, page: record.page, offset: record.offset, view: record.view, finalSave: true,
                moved: moved)
        } catch {
            CoreReadingStore.logger.error(
                "Lesestelle beim Beenden nicht im Log: \(String(describing: error), privacy: .public)")
        }
        annotator.checkDevice()
    }

    func readingNews(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> SyncedReadingPlace? {
        guard let ref = ref as? CoreMarkupDocument else { return nil }
        let handle = ref.handle
        guard let news = try await run({ try $0.readingNews(handle: handle) }) else { return nil }
        return SyncedReadingPlace(
            page: Int(news.page), offset: CGFloat(news.offset), mode: news.view.map(CoreReadingStore.mode),
            device: news.device, own: news.own, deviceName: SyncSnapshot.systemName(news.platform),
            timeMs: news.timeMs)
    }

    func bookmarks(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> [BookmarkItem] {
        guard let ref = ref as? CoreMarkupDocument else { return [] }
        let handle = ref.handle
        return try await run { try $0.bookmarks(handle: handle) }.map(Self.bookmark)
    }

    func createBookmark(in ref: any MarkupDocumentRef, page: Int, name: String) async throws(MarkupFailure)
        -> NewBookmark
    {
        guard let ref = ref as? CoreMarkupDocument, page >= 0 else { throw .notMarkable }
        let handle = ref.handle
        let created = try await run {
            try $0.createBookmark(handle: handle, page: UInt32(clamping: page), name: name)
        }
        return NewBookmark(item: Self.bookmark(created.bookmark), undo: CoreUndoStep.wrap(created.undo))
    }

    func renameBookmark(_ id: String, name: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        CoreUndoStep.wrap(try await run { try $0.renameBookmark(id: id, name: name) }.undo)
    }

    func addTag(_ id: String, tag: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        CoreUndoStep.wrap(try await run { try $0.addTag(id: id, tag: tag) }.undo)
    }

    func removeTag(_ id: String, tag: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        CoreUndoStep.wrap(try await run { try $0.removeTag(id: id, tag: tag) }.undo)
    }

    func normalizeTag(_ input: String, known: [String]) -> String? {
        AmiscaraAnnotate.normalizeTag(input: input, known: known)
    }

    func filterList(_ entries: [AnnotationEntry], filter: AnnotationFilter, palette: [String])
        -> AnnotationListResult
    {
        let items = entries.map { entry in
            MarkupListItem(
                id: entry.id, kind: Self.core(entry.kind), color: entry.color, tags: entry.tags,
                author: Self.core(entry.author))
        }
        let chosen = MarkupListFilter(
            kinds: filter.kinds.map(Self.core), colors: Array(filter.colors), tags: Array(filter.tags),
            authors: filter.authors.map(Self.core))
        do {
            let result = try filterMarkupList(items: items, filter: chosen, palette: palette)
            return AnnotationListResult(
                visible: result.visible,
                kinds: result.kinds.map { AnnotationCount(value: Self.kind($0.kind), count: Int($0.count)) },
                colors: result.colors.map { AnnotationCount(value: $0.value, count: Int($0.count)) },
                tags: result.tags.map { AnnotationCount(value: $0.value, count: Int($0.count)) },
                authors: result.authors.map { AnnotationCount(value: Self.author($0.author), count: Int($0.count)) })
        } catch {
            Self.logger.error("Liste nicht gefiltert: \(String(describing: error), privacy: .public)")
            return AnnotationListResult(visible: entries.map(\.id))
        }
    }

    private static func core(_ kind: AnnotationKind) -> MarkupListKind {
        switch kind {
        case .highlight: .highlight
        case .underline: .underline
        case .strikeout: .strikeout
        case .squiggly: .squiggly
        case .note: .note
        case .textbox: .textbox
        case .shape: .shape
        case .ink: .ink
        case .bookmark: .bookmark
        case .other: .other
        }
    }

    private static func kind(_ core: MarkupListKind) -> AnnotationKind {
        switch core {
        case .highlight: .highlight
        case .underline: .underline
        case .strikeout: .strikeout
        case .squiggly: .squiggly
        case .note: .note
        case .textbox: .textbox
        case .shape: .shape
        case .ink: .ink
        case .bookmark: .bookmark
        case .other: .other
        }
    }

    private static func core(_ author: AnnotationAuthor) -> MarkupListAuthor {
        switch author {
        case .own: .own
        case .named(let name): .named(name: name)
        case .unnamed: .unnamed
        }
    }

    private static func author(_ core: MarkupListAuthor) -> AnnotationAuthor {
        switch core {
        case .own: .own
        case .named(let name): .named(name)
        case .unnamed: .unnamed
        }
    }
}

// MARK: Links aus dem Export (#45)

/// Liest Links `amiscara-annotate://open?...` über den Kern.
enum CoreLinks {
    /// Der Link in `url`; nil, wenn er keiner ist, den die App öffnet.
    static func parse(_ url: URL) -> AnnotationLink? {
        guard let link = try? parseOpenLink(text: url.absoluteString) else { return nil }
        return AnnotationLink(lib: link.lib, doc: link.doc, page: link.page.map(Int.init), annot: link.annot)
    }
}

// MARK: Einbetten (#48)

extension CoreMarkupStore: PDFEmbedder {
    func embedInfo(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, source: String, inLibrary: Bool
    ) async throws(MarkupFailure) -> EmbedInfo {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else {
            throw .notMarkable
        }
        let handle = ref.handle
        let opened = document.document
        return try await run { markups in
            let summary = try markups.embedSummary(handle: handle, document: opened)
            let check = try markups.embedCheck(handle: handle, source: source)
            let device = try markups.embedDevice()
            return EmbedInfo(
                markups: Int(summary.markups), notes: Int(summary.notes), drawings: Int(summary.drawings),
                skipped: Int(summary.skipped), signed: check.signed, encrypted: check.encrypted,
                writable: check.writable, undoable: check.undoable, thisDevice: device.thisDevice,
                hasEmbedDevice: device.device != nil, inLibrary: inLibrary, autoEmbed: try markups.autoEmbed())
        }
    }

    func embedCopy(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, source: String, target: String,
        allowSigned: Bool
    ) async throws(MarkupFailure) -> Int {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else {
            throw .notMarkable
        }
        let handle = ref.handle
        let opened = document.document
        let embedded = try await run {
            try $0.embedCopy(
                handle: handle, document: opened, source: source, target: target, allowSigned: allowSigned)
        }
        return Int(embedded.written) + Int(embedded.removed)
    }

    func embedOriginal(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> Int
    {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else {
            throw .notMarkable
        }
        let handle = ref.handle
        let opened = document.document
        let embedded = try await run { try $0.embedOriginal(handle: handle, document: opened) }
        return Int(embedded.written) + Int(embedded.removed)
    }

    func undoEmbedding(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> EmbedUndone {
        guard let ref = ref as? CoreMarkupDocument else { throw .notMarkable }
        let handle = ref.handle
        switch try await run({ try $0.undoEmbedding(handle: handle) }) {
        case .cut: return .cut
        case .removed(let count): return .removed(Int(count))
        case .nothing: return .nothing
        }
    }

    func canUndoEmbedding(of ref: any MarkupDocumentRef) async -> Bool {
        guard let ref = ref as? CoreMarkupDocument else { return false }
        let handle = ref.handle
        return (try? await run { try $0.canUndoEmbedding(handle: handle) }) ?? false
    }

    func becomeEmbedDevice() async throws(MarkupFailure) {
        _ = try await run { try $0.setEmbedDevice() }
    }

    func setAutoEmbed(_ on: Bool) async throws(MarkupFailure) {
        _ = try await run { try $0.setAutoEmbed(on: on) }
    }

    func autoEmbed(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async -> Bool {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else { return false }
        let handle = ref.handle
        let opened = document.document
        guard case .written = try? await run({ $0.autoEmbedOriginal(handle: handle, document: opened) }) else {
            return false
        }
        return true
    }
}

extension CoreMarkupStore: LibraryEmbeddingStore {
    func embedding() async throws(MarkupFailure) -> LibraryEmbedding {
        try await run { markups in
            let device = try markups.embedDevice()
            return LibraryEmbedding(
                thisDevice: device.thisDevice, hasEmbedDevice: device.device != nil,
                autoEmbed: try markups.autoEmbed())
        }
    }
}

// MARK: Export (#42, #44)

extension CoreMarkupStore: MarkdownExporter {
    func markdownSource(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, file: String, today: String, now: String
    ) async throws(MarkupFailure) -> any MarkdownSource {
        guard let ref = ref as? CoreMarkupDocument, let document = document as? CoreDocument else {
            throw .notMarkable
        }
        let handle = ref.handle
        let opened = document.document
        let source = try await run {
            try $0.markdownSource(handle: handle, document: opened, file: file, today: today, now: now)
        }
        return CoreMarkdownSource(source)
    }
}

/// Was der Export eines Dokuments zeigt, aus dem Kern (`AnnotateMarkdownSource`).
final class CoreMarkdownSource: MarkdownSource {
    private let source: AnnotateMarkdownSource
    let fileName: String
    let count: Int
    let json: String?
    let quotesWithheld: Bool

    init(_ source: AnnotateMarkdownSource) {
        self.source = source
        fileName = source.fileName()
        count = Int(source.count())
        json = source.json()
        quotesWithheld = source.quotesWithheld()
    }

    func render(template: String) -> Result<String, TemplateIssue> {
        do {
            return .success(try source.render(template: template))
        } catch {
            return .failure(TemplateIssue(error))
        }
    }
}

/// Die eigenen Vorlagen im Datenordner der App, aus dem Kern (`AnnotateExportTemplates`).
final class CoreExportTemplates: ExportTemplateStore, Sendable {
    static let shared = CoreExportTemplates()

    private let store: AnnotateExportTemplates?

    private init() {
        store = AppFolders.data.map { AnnotateExportTemplates(dataFolder: $0.path) }
    }

    var standardText: String { standardTemplate() }
    var placeholders: [String] { templateNames() }

    func check(_ text: String) -> TemplateIssue? {
        do {
            try checkTemplate(template: text)
            return nil
        } catch {
            return TemplateIssue(error)
        }
    }

    private func call<T>(_ body: (AnnotateExportTemplates) throws -> T) throws(TemplateIssue) -> T {
        guard let store else { throw .failed(String(localized: "Datenordner der App fehlt")) }
        do {
            return try body(store)
        } catch {
            throw TemplateIssue(error)
        }
    }

    func list() throws(TemplateIssue) -> [String] { try call { try $0.list() } }
    func text(_ name: String) throws(TemplateIssue) -> String { try call { try $0.text(name: name) } }
    func save(_ name: String, text: String) throws(TemplateIssue) { try call { try $0.save(name: name, text: text) } }
    func rename(_ old: String, to new: String) throws(TemplateIssue) { try call { try $0.rename(old: old, new: new) } }
    func delete(_ name: String) throws(TemplateIssue) { try call { try $0.delete(name: name) } }
}

extension TemplateIssue {
    /// Aus einem Fehler des Kerns.
    init(_ error: any Error) {
        guard let failure = error as? TemplateFailure else {
            self = .failed(String(describing: error))
            return
        }
        switch failure {
        case .InvalidName: self = .invalidName
        case .Exists: self = .exists
        case .Template(let line, let problem, let name):
            let mapped: Problem =
                switch problem {
                case .unknownName: .unknownName
                case .unclosed: .unclosed
                case .unexpectedClose: .unexpectedClose
                case .unterminated: .unterminated
                case .tooLarge: .tooLarge(maxBytes: Int(maxTemplateBytes()))
                }
            self = .template(line: Int(line), problem: mapped, name: name)
        case .Io(let detail): self = .failed(detail)
        }
    }
}

// MARK: Live-Export (#43)

/// Die Live-Exporte dieses Geräts in `exports.json` im Datenordner, aus dem Kern.
final class CoreLiveExports: LiveExportSettingsStore, Sendable {
    private let exports: AnnotateLiveExports

    init(dataFolder: URL) throws(LiveExportIssue) {
        do {
            exports = try AnnotateLiveExports(dataFolder: dataFolder.path)
        } catch {
            throw LiveExportIssue(error)
        }
    }

    func settings(_ library: String) -> LiveExportSettings? {
        exports.target(library: library).map {
            LiveExportSettings(
                bookmark: $0.bookmark, path: $0.path, template: $0.template, enabled: $0.enabled, files: Int($0.files))
        }
    }

    func save(_ library: String, settings: LiveExportSettings) throws(LiveExportIssue) {
        do {
            try exports.setTarget(
                library: library, bookmark: settings.bookmark, path: settings.path, template: settings.template,
                enabled: settings.enabled)
        } catch {
            throw LiveExportIssue(error)
        }
    }

    /// Die Einstellungen der App, einmal geöffnet.
    static let shared: Result<any LiveExportSettingsStore, LiveExportIssue> = {
        guard let data = AppFolders.data else { return .failure(.failed(String(localized: "Datenordner der App fehlt"))) }
        do throws(LiveExportIssue) {
            return .success(try CoreLiveExports(dataFolder: data))
        } catch {
            return .failure(error)
        }
    }()

    /// Für den Lauf im Kern.
    fileprivate var core: AnnotateLiveExports { exports }
}

extension LiveExportIssue {
    /// Aus einem Fehler des Kerns.
    init(_ error: any Error) {
        guard let failure = error as? LiveExportFailure else {
            self = .failed(String(describing: error))
            return
        }
        switch failure {
        case .Template(let line, let problem, let name):
            self = .template(TemplateIssue(TemplateFailure.Template(line: line, problem: problem, name: name)))
        case .Newer: self = .newer
        case .Failed(let detail): self = .failed(detail)
        }
    }
}

extension CoreMarkupStore: LiveExporter {
    func liveExport(target: URL, library: String, template: String, today: String, force: Bool)
        async throws(LiveExportIssue) -> LiveExportSummary
    {
        guard case .success(let session) = CoreSession.shared else {
            throw .failed(String(localized: "Die PDF-Engine läuft nicht."))
        }
        guard case .success(let store) = CoreLiveExports.shared, let exports = (store as? CoreLiveExports)?.core
        else {
            throw .failed(String(localized: "Die Einstellungen des Live-Exports fehlen."))
        }
        let core = session.session
        let markups = self.markups
        let result = await Task.detached(priority: .utility) { () -> Result<LiveExportSummary, LiveExportIssue> in
            let accessing = target.startAccessingSecurityScopedResource()
            defer { if accessing { target.stopAccessingSecurityScopedResource() } }
            do {
                let report = try markups.liveExport(
                    session: core, target: CoreLibraryFiles(root: target, writes: true), exports: exports,
                    library: library, template: template, today: today, force: force)
                return .success(Self.report(report))
            } catch {
                return .failure(LiveExportIssue(error))
            }
        }.value
        return try result.get()
    }

    private static func report(_ report: LiveExportReport) -> LiveExportSummary {
        LiveExportSummary(
            written: report.written, unchanged: Int(report.unchanged),
            problems: report.problems.map { problem in
                let kind: LiveExportHintKind =
                    switch problem.kind {
                    case .otherDevice(let device): .otherDevice(device)
                    case .broken: .broken
                    case .notDownloaded: .notDownloaded
                    case .protected: .protected
                    case .io(let detail): .failed(detail)
                    }
                return LiveExportHint(document: problem.document, file: problem.file, kind: kind)
            },
            files: Int(report.files))
    }
}

extension LiveExportModel {
    /// Der Live-Export der App, eingehängt in die Bibliotheken.
    static let shared: LiveExportModel = {
        let library = LibraryModel.shared
        let model = LiveExportModel(
            store: CoreLiveExports.shared, templates: CoreExportTemplates.shared,
            exporter: { id in
                (try? await library.markupStore(library: id, create: false)) as? any LiveExporter
            })
        library.onMarkupsUpdated = { [weak model] ids in model?.markupsChanged(in: ids) }
        return model
    }()
}
