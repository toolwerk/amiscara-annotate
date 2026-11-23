// Einzige Stelle der App mit den erzeugten Typen aus annotate_ffi.swift.
// Die übrige App sieht nur CoreSession, CoreDocument, CoreReadingStore, CoreError,
// CoreCatalog, CoreShelf und die eigenen Typen aus Library/LibraryTypes.swift.
import CoreGraphics
import Foundation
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
            .Index(let message):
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

    private let session: AnnotateSession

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
    private let document: AnnotateDocument
    /// Größe jeder Seite in Punkten, Index ab 0.
    let pageSizes: [CGSize]

    fileprivate init(document: AnnotateDocument, pageSizes: [CGSize]) {
        self.document = document
        self.pageSizes = pageSizes
    }

    /// Rendert eine Kachel außerhalb des Main Actors, eingefärbt in `style`. `rect` in
    /// Pixeln der mit `scale` (Pixel je Punkt) skalierten Seite.
    func renderTile(page: Int, rect: TilePixelRect, scale: Double, style: TileStyle)
        async throws(CoreError) -> CGImage
    {
        try await render(page: page, rect: rect, scale: scale, style: Self.pageStyle(style))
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
        try await render(page: page, rect: rect, scale: scale, style: .normal)
    }

    private static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "links")

    /// Link an `point` der Seite `page` (Punkte der Seite, oben links 0) oder höchstens
    /// `tolerance` Punkte daneben; nil ohne Link und bei einem Fehler des Kerns. Läuft
    /// außerhalb des Main Actors, weil der Kern die Engine während jeder Kachel sperrt.
    func link(page: Int, at point: CGPoint, tolerance: CGFloat) async -> CoreLink? {
        guard page >= 0, page <= Int(UInt32.max) else { return nil }
        let document = document
        return await Task.detached(priority: .userInitiated) { () -> CoreLink? in
            do {
                let target = try document.linkAt(
                    page: UInt32(page), x: Float(point.x), y: Float(point.y),
                    tolerance: Float(tolerance))
                switch target {
                case .none: return nil
                case .page(let page, let left, let top):
                    return .page(Int(page), left: left.map { CGFloat($0) }, top: top.map { CGFloat($0) })
                case .web(let uri):
                    guard let url = URL(string: uri) else {
                        Self.logger.notice("Link mit ungültiger Adresse übergangen")
                        return nil
                    }
                    return .web(url)
                }
            } catch {
                Self.logger.error("Link nicht lesbar: \(String(describing: error), privacy: .public)")
                return nil
            }
        }.value
    }

    private static func pageStyle(_ style: TileStyle) -> PageStyle {
        switch style {
        case .normal: .normal
        case .sepia: .sepia
        case .night: .night
        }
    }

    private func render(page: Int, rect: TilePixelRect, scale: Double, style: PageStyle)
        async throws(CoreError) -> CGImage
    {
        let document = document
        let result = await Task.detached(priority: .userInitiated) {
            () -> Result<CGImage, CoreError> in
            do {
                let tile = try document.renderTileStyled(
                    request: TileRequest(
                        page: UInt32(page), x: UInt32(rect.x), y: UInt32(rect.y),
                        width: UInt32(rect.width), height: UInt32(rect.height),
                        scale: Float(scale)),
                    style: style)
                return Self.image(of: tile).map(Result.success)
                    ?? .failure(.other("Kachel ergibt kein Bild"))
            } catch {
                return .failure(CoreError(error))
            }
        }.value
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
    private static var dataFolder: URL {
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

    private static func position(_ record: ReadingPosition) -> ReadingPlace {
        let mode: ViewMode =
            switch record.view {
            case .continuous: .continuous
            case .continuousHorizontal: .continuousHorizontal
            case .singlePage: .singlePage
            case .twoPages: .twoPages
            }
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

    private static func record(_ position: ReadingPlace) -> ReadingPosition {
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

    private static func state(_ availability: FileAvailability) -> FileState {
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
        return LibraryModel(shelf: shelf, catalog: CoreCatalog())
    }()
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
