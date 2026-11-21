// Einzige Stelle der App mit den erzeugten Typen aus annotate_ffi.swift.
// Die übrige App sieht nur CoreSession, CoreDocument und CoreError.
import CoreGraphics
import Foundation

/// Fehler des Kerns, wie die App sie unterscheidet.
enum CoreError: Error, Equatable, Sendable {
    /// PDFium lässt sich nicht laden.
    case engineUnavailable(String)
    case fileNotReadable
    case notAPDF
    case passwordProtected
    /// Jeder andere Fehler, mit dem Text des Kerns.
    case other(String)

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
            .InvalidTile(let message), .Engine(let message):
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
                        CGSize(width: Self.sanitized(size.width), height: Self.sanitized(size.height)))
                }
                return .success(CoreDocument(document: document, pageSizes: sizes))
            } catch {
                return .failure(CoreError(error))
            }
        }.value
        return try result.get()
    }

    /// Seitenmaß auf 1 bis 14400 pt (Grenze des PDF-Formats) gebracht, damit ein
    /// kaputtes PDF die Kachelaufteilung nicht sprengt.
    private static func sanitized(_ value: Float) -> CGFloat {
        guard value.isFinite, value >= 1 else { return 1 }
        return CGFloat(min(value, 14_400))
    }
}

/// Ein offenes Dokument. Wird es freigegeben, schließt der Kern es.
final class CoreDocument: Sendable {
    private let document: AnnotateDocument
    /// Größe jeder Seite in Punkten, Index ab 0.
    let pageSizes: [CGSize]

    fileprivate init(document: AnnotateDocument, pageSizes: [CGSize]) {
        self.document = document
        self.pageSizes = pageSizes
    }

    /// Rendert eine Kachel außerhalb des Main Actors. `rect` in Pixeln der mit
    /// `scale` (Pixel je Punkt) skalierten Seite.
    func renderTile(page: Int, rect: TilePixelRect, scale: Double) async throws(CoreError) -> CGImage {
        let document = document
        let result = await Task.detached(priority: .userInitiated) {
            () -> Result<CGImage, CoreError> in
            do {
                let tile = try document.renderTile(
                    request: TileRequest(
                        page: UInt32(page), x: UInt32(rect.x), y: UInt32(rect.y),
                        width: UInt32(rect.width), height: UInt32(rect.height),
                        scale: Float(scale)))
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
