// Titelseiten für das Raster der Bibliothek: im Speicher die letzten 300, auf der Platte
// im Cache der App (docs/datenkonzept.md, Abschnitt 11), gerendert eine zur Zeit.
import CoreGraphics
import CryptoKit
import Foundation
import ImageIO
import OSLog
import UniformTypeIdentifiers

/// Welche Titelseite gebraucht wird.
struct ThumbnailRequest: Sendable {
    /// Bibliothek, zu der die Datei gehört.
    let library: String
    let document: LibraryDocument
    /// Ort der Datei auf dem Gerät.
    let url: URL

    /// Schlüssel im Speicher und Name auf der Platte: ändert sich die Datei, ändert er sich mit.
    var key: String {
        let text = "\(library)\n\(document.path)\n\(document.size)\n\(document.modifiedMs)"
        return SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
    }
}

@MainActor
final class ThumbnailCache {
    static let shared = ThumbnailCache()

    /// Längere Kante einer Titelseite in Pixeln.
    nonisolated static let edge = 320
    /// So viele Titelseiten bleiben im Speicher.
    nonisolated static let memoryLimit = 300

    private struct Waiter {
        let id: UUID
        let request: ThumbnailRequest
        let continuation: CheckedContinuation<CGImage?, Never>
    }

    private var memory: [String: CGImage] = [:]
    /// Schlüssel im Speicher, der zuletzt gebrauchte hinten.
    private var memoryOrder: [String] = []
    /// Gescheitert in diesem Lauf der App: kein neuer Versuch.
    private var failed: Set<String> = []
    /// Wartende Zellen, die zuletzt erschienene hinten; sie kommt zuerst dran.
    private var waiting: [Waiter] = []
    private var rendering = false

    private let folder: URL?
    private let render: @Sendable (URL) async throws -> CGImage
    private nonisolated static let log = Logger(subsystem: "net.staude.amiscara.annotate", category: "thumbnails")

    init(
        folder: URL? = AppFolders.caches?.appendingPathComponent("thumbnails", isDirectory: true),
        render: (@Sendable (URL) async throws -> CGImage)? = nil
    ) {
        self.folder = folder
        let edge = Self.edge
        self.render =
            render ?? { url in
                switch CoreSession.shared {
                case .success(let session): try await session.thumbnail(url: url, maxEdge: edge)
                case .failure(let error): throw error
                }
            }
    }

    /// Die Titelseite für `request`, sobald sie da ist; `nil`, wenn sie scheitert oder die
    /// Datei nicht geladen ist. Wird die aufrufende Aufgabe abgebrochen (die Zelle verschwindet),
    /// fällt der Wunsch aus der Warteschlange.
    func image(for request: ThumbnailRequest) async -> CGImage? {
        guard request.document.isLocal else { return nil }
        let key = request.key
        if let image = memory[key] {
            touch(key)
            return image
        }
        if failed.contains(key) { return nil }
        let id = UUID()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                waiting.append(Waiter(id: id, request: request, continuation: continuation))
                pump()
            }
        } onCancel: {
            Task { @MainActor in self.cancel(id) }
        }
    }

    /// Bild im Speicher ohne zu warten, für den ersten Aufbau einer Zelle.
    func cached(for request: ThumbnailRequest) -> CGImage? {
        memory[request.key]
    }

    private func cancel(_ id: UUID) {
        guard let index = waiting.firstIndex(where: { $0.id == id }) else { return }
        waiting.remove(at: index).continuation.resume(returning: nil)
    }

    private func pump() {
        guard !rendering, let next = waiting.last else { return }
        let key = next.request.key
        if let image = memory[key] {
            finish(key, image)
            return
        }
        if failed.contains(key) {
            finish(key, nil)
            return
        }
        rendering = true
        let request = next.request
        let file = folder?.appendingPathComponent("\(key).png")
        let render = render
        Task {
            let image = await Self.load(file: file, url: request.url, render: render)
            rendering = false
            if let image {
                store(key, image)
            } else {
                failed.insert(key)
            }
            finish(key, image)
        }
    }

    /// Bedient alle Wartenden auf `key` und nimmt den nächsten Wunsch.
    private func finish(_ key: String, _ image: CGImage?) {
        let done = waiting.filter { $0.request.key == key }
        waiting.removeAll { $0.request.key == key }
        for waiter in done { waiter.continuation.resume(returning: image) }
        pump()
    }

    private func store(_ key: String, _ image: CGImage) {
        memory[key] = image
        touch(key)
        while memoryOrder.count > Self.memoryLimit {
            memory[memoryOrder.removeFirst()] = nil
        }
    }

    private func touch(_ key: String) {
        memoryOrder.removeAll { $0 == key }
        memoryOrder.append(key)
    }

    /// Von der Platte, sonst gerendert und auf die Platte gelegt. Fehler der Platte stehen nur
    /// im Log, ein Fehler beim Rendern ergibt `nil`.
    private nonisolated static func load(
        file: URL?, url: URL, render: @Sendable (URL) async throws -> CGImage
    ) async -> CGImage? {
        if let file, let source = CGImageSourceCreateWithURL(file as CFURL, nil),
            let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        {
            return image
        }
        let image: CGImage
        do {
            image = try await render(url)
        } catch {
            log.error("Titelseite gescheitert: \(url.lastPathComponent, privacy: .public): \(String(describing: error), privacy: .public)")
            return nil
        }
        if let file { write(image, to: file) }
        return image
    }

    private nonisolated static func write(_ image: CGImage, to file: URL) {
        do {
            try FileManager.default.createDirectory(
                at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        } catch {
            log.error("Cache-Ordner fehlt: \(error.localizedDescription, privacy: .public)")
            return
        }
        guard
            let destination = CGImageDestinationCreateWithURL(
                file as CFURL, UTType.png.identifier as CFString, 1, nil)
        else {
            log.error("Titelseite lässt sich nicht speichern: \(file.lastPathComponent, privacy: .public)")
            return
        }
        CGImageDestinationAddImage(destination, image, nil)
        if !CGImageDestinationFinalize(destination) {
            log.error("Titelseite lässt sich nicht speichern: \(file.lastPathComponent, privacy: .public)")
        }
    }
}

/// Ordner der App außerhalb jeder Bibliothek (docs/datenkonzept.md, Abschnitt 2).
enum AppFolders {
    static let identifier = "net.staude.amiscara.annotate"

    /// Datenordner: Liste der Bibliotheken, Favoriten, „Zuletzt“. Mac: `Application
    /// Support/<Bundle-ID>`, iPad: `Application Support` im Container, wie die Lesestellen.
    static var data: URL? {
        #if os(macOS)
        URL.applicationSupportDirectory.appending(path: identifier, directoryHint: .isDirectory)
        #else
        URL.applicationSupportDirectory
        #endif
    }

    /// Cache: Titelseiten.
    static var caches: URL? {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent(identifier, isDirectory: true)
    }
}
