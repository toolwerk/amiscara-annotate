import CoreGraphics
import Foundation
import XCTest

/// Rendern als Attrappe: merkt die Aufrufe und hält jeden an, bis der Test ihn freigibt.
private actor CoverRenderer {
    private(set) var calls: [String] = []
    private var waiting: [String: CheckedContinuation<Void, Never>] = [:]
    private var released: Set<String> = []
    var failing: Set<String> = []

    struct Failure: Error {}

    func render(_ url: URL) async throws -> CGImage {
        let name = url.lastPathComponent
        calls.append(name)
        if !released.contains(name) {
            await withCheckedContinuation { waiting[name] = $0 }
        }
        if failing.contains(name) { throw Failure() }
        return try XCTUnwrap(Self.image())
    }

    func release(_ name: String) {
        released.insert(name)
        waiting.removeValue(forKey: name)?.resume()
    }

    func fail(_ name: String) { failing.insert(name) }

    static func image() -> CGImage? {
        let context = CGContext(
            data: nil, width: 4, height: 6, bitsPerComponent: 8, bytesPerRow: 16,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        context?.setFillColor(CGColor(red: 1, green: 0, blue: 0, alpha: 1))
        context?.fill(CGRect(x: 0, y: 0, width: 4, height: 6))
        return context?.makeImage()
    }
}

@MainActor
final class ThumbnailCacheTests: XCTestCase {
    private var folder = URL(fileURLWithPath: "/")

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("ThumbnailCacheTests-\(UUID().uuidString)")
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func request(_ name: String, local: Bool = true) -> ThumbnailRequest {
        ThumbnailRequest(
            library: "lib",
            document: LibraryDocument(
                path: name, name: name, folder: "", size: 1, modifiedMs: 1, availability: local ? .local : .notDownloaded),
            url: URL(fileURLWithPath: "/tmp/\(name)"))
    }

    private func cache(_ renderer: CoverRenderer) -> ThumbnailCache {
        ThumbnailCache(folder: folder) { try await renderer.render($0) }
    }

    private func until(_ condition: () async -> Bool) async {
        for _ in 0..<300 {
            if await condition() { return }
            try? await Task.sleep(for: .milliseconds(5))
        }
        XCTFail("Bedingung nicht erreicht")
    }

    /// Eine zur Zeit, die zuletzt erschienene Zelle zuerst.
    func testRendersOneAtATimeLastAppearedFirst() async {
        let renderer = CoverRenderer()
        let cache = cache(renderer)
        let a = Task { await cache.image(for: request("a.pdf")) }
        await until { await renderer.calls == ["a.pdf"] }
        let b = Task { await cache.image(for: request("b.pdf")) }
        await Task.yield()
        let c = Task { await cache.image(for: request("c.pdf")) }
        await Task.yield()
        // Solange a läuft, kommt kein zweiter Aufruf.
        let during = await renderer.calls
        XCTAssertEqual(during, ["a.pdf"])
        await renderer.release("a.pdf")
        await until { await renderer.calls.count == 2 }
        let second = await renderer.calls
        XCTAssertEqual(second, ["a.pdf", "c.pdf"])
        await renderer.release("c.pdf")
        await renderer.release("b.pdf")
        let images = [await a.value, await b.value, await c.value]
        XCTAssertTrue(images.allSatisfy { $0 != nil })
        let calls = await renderer.calls
        XCTAssertEqual(calls, ["a.pdf", "c.pdf", "b.pdf"])
    }

    /// Verschwindet eine Zelle, fällt ihr Wunsch aus der Warteschlange.
    func testCancelledRequestIsNotRendered() async {
        let renderer = CoverRenderer()
        let cache = cache(renderer)
        let a = Task { await cache.image(for: request("a.pdf")) }
        await until { await renderer.calls == ["a.pdf"] }
        let b = Task { await cache.image(for: request("b.pdf")) }
        await Task.yield()
        b.cancel()
        let cancelled = await b.value
        XCTAssertNil(cancelled)
        await renderer.release("a.pdf")
        _ = await a.value
        try? await Task.sleep(for: .milliseconds(50))
        let calls = await renderer.calls
        XCTAssertEqual(calls, ["a.pdf"])
    }

    /// Eine gescheiterte Titelseite wird in diesem Lauf nicht erneut versucht; eine nicht
    /// geladene Datei rendert nie.
    func testFailureIsNotRetriedAndEvictedFilesNeverRender() async {
        let renderer = CoverRenderer()
        await renderer.fail("kaputt.pdf")
        await renderer.release("kaputt.pdf")
        let cache = cache(renderer)
        let first = await cache.image(for: request("kaputt.pdf"))
        XCTAssertNil(first)
        let second = await cache.image(for: request("kaputt.pdf"))
        XCTAssertNil(second)
        let evicted = await cache.image(for: request("wolke.pdf", local: false))
        XCTAssertNil(evicted)
        let calls = await renderer.calls
        XCTAssertEqual(calls, ["kaputt.pdf"])
    }

    /// Eine gerenderte Titelseite liegt auf der Platte; ein neuer Cache (Neustart) liest sie
    /// von dort, ohne zu rendern.
    func testRenderedThumbnailComesFromDiskAfterRestart() async throws {
        let renderer = CoverRenderer()
        await renderer.release("a.pdf")
        let image = await cache(renderer).image(for: request("a.pdf"))
        XCTAssertNotNil(image)
        let files = try FileManager.default.contentsOfDirectory(atPath: folder.path)
        XCTAssertEqual(files, ["\(request("a.pdf").key).png"])

        let restarted = CoverRenderer()
        await restarted.fail("a.pdf")
        await restarted.release("a.pdf")
        let fromDisk = await cache(restarted).image(for: request("a.pdf"))
        XCTAssertEqual(fromDisk?.width, 4)
        let calls = await restarted.calls
        XCTAssertTrue(calls.isEmpty)
    }

    /// Ändern sich Größe oder Datum der Datei, ändert sich der Schlüssel.
    func testKeyFollowsSizeAndDate() {
        let base = request("a.pdf")
        let changed = ThumbnailRequest(
            library: "lib",
            document: LibraryDocument(path: "a.pdf", name: "a", folder: "", size: 2, modifiedMs: 1, availability: .local),
            url: base.url)
        XCTAssertNotEqual(base.key, changed.key)
        XCTAssertEqual(base.key, request("a.pdf").key)
    }
}
