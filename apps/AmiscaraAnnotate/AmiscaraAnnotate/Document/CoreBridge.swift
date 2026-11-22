// Einzige Stelle der App mit den erzeugten Typen aus annotate_ffi.swift.
// Die übrige App sieht nur CoreSession, CoreDocument, CoreReadingStore und CoreError.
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
            .InvalidTile(let message), .Engine(let message), .Storage(let message):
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
    func open(url: URL) async throws(CoreError) -> CoreDocument {
        let session = session
        let result = await Task.detached(priority: .userInitiated) {
            () -> Result<CoreDocument, CoreError> in
            do {
                let document = try session.open(path: url.path, password: nil)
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

    /// Ein unbrauchbares Seitenmaß (nicht endlich, 0 oder negativ) wird 1 pt, damit
    /// es das Layout nicht vergiftet; die Seite bleibt dann weiß. Gültige Maße bleiben
    /// unverändert, weil der Kern mit dem echten Maß rendert.
    private static func usable(_ value: Float) -> CGFloat {
        value.isFinite && value > 0 ? CGFloat(value) : 1
    }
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

    /// Wie oben in den Farben des PDFs; der Stift-Spike rendert mit seiner eigenen Kopie
    /// der Kachelansicht nur so.
    func renderTile(page: Int, rect: TilePixelRect, scale: Double) async throws(CoreError) -> CGImage {
        try await render(page: page, rect: rect, scale: scale, style: .normal)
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
    private static func image(of tile: Tile) -> CGImage? {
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
final class CoreReadingStore: Sendable {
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
    func save(_ position: ReadingPlace, for path: String, wait: Bool = false) {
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
