import CoreGraphics
import XCTest

/// Attrappe des Kerns: zeichnet Aufrufe auf, kann Aufrufe anhalten und Kacheln scheitern lassen.
actor FakeRenderer: TileRenderer {
    struct Call: Equatable {
        var page: Int
        var rect: TilePixelRect
        var scale: Double
    }

    nonisolated let pageSizes: [CGSize]
    private(set) var calls: [Call] = []
    private(set) var maxConcurrent = 0
    private var running = 0
    private var held = false
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var failing: [Call] = []

    init(pages: Int, size: CGSize = CGSize(width: 612, height: 792)) {
        pageSizes = Array(repeating: size, count: pages)
    }

    func hold() { held = true }

    func release() {
        held = false
        let continuations = waiting
        waiting = []
        for continuation in continuations { continuation.resume() }
    }

    /// Lässt den nächsten gleichen Aufruf einmal scheitern.
    func fail(_ call: Call) { failing.append(call) }

    var waitingCount: Int { waiting.count }

    func renderTile(page: Int, rect: TilePixelRect, scale: Double) async throws(CoreError) -> CGImage {
        calls.append(Call(page: page, rect: rect, scale: scale))
        running += 1
        maxConcurrent = max(maxConcurrent, running)
        // Suspension-Punkt, damit ein zweiter paralleler Aufruf sichtbar würde.
        await Task.yield()
        if held {
            await withCheckedContinuation { waiting.append($0) }
        }
        running -= 1
        let call = Call(page: page, rect: rect, scale: scale)
        if let index = failing.firstIndex(of: call) {
            failing.remove(at: index)
            throw .other("Testfehler")
        }
        return Self.pixel
    }

    private static let pixel: CGImage = {
        let context = CGContext(
            data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        return context!.makeImage()!
    }()
}

@MainActor
final class TiledDocumentLayerTests: XCTestCase {
    /// 644 pt bei Skala 1: Seiten 612 x 792, je 2 x 2 Kacheln, Seite i ab 16 + i * 808.
    private let width: CGFloat = 644
    private let visible = CGRect(x: 0, y: 16 + 3 * 808, width: 644, height: 400)

    private func waitUntilIdle(_ layer: TiledDocumentLayer, file: StaticString = #filePath, line: UInt = #line) async {
        for _ in 0..<2000 {
            await Task.yield()
            if !layer.isRendering { return }
            try? await Task.sleep(for: .milliseconds(1))
        }
        XCTFail("Warteschlange wird nicht fertig", file: file, line: line)
    }

    private func waitFor(_ condition: () async -> Bool, file: StaticString = #filePath, line: UInt = #line) async {
        for _ in 0..<2000 {
            if await condition() { return }
            try? await Task.sleep(for: .milliseconds(1))
        }
        XCTFail("Bedingung tritt nicht ein", file: file, line: line)
    }

    private func wantedKeys(_ layer: TiledDocumentLayer, _ visible: CGRect) -> Set<TileKey> {
        Set(layer.layout?.wantedTiles(visible: visible).map(\.key) ?? [])
    }

    /// Alle gewünschten Kacheln kommen, die nächste zur Mitte zuerst, nie zwei gleichzeitig.
    func testRendersWantedTilesCenterFirstOneAtATime() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer()
        layer.setDocument(renderer)
        let layout = layer.update(width: width, displayScale: 1, visible: visible)
        await waitUntilIdle(layer)

        let wanted = layout?.wantedTiles(visible: visible) ?? []
        XCTAssertFalse(wanted.isEmpty)
        XCTAssertEqual(layer.renderedTiles, Set(wanted.map(\.key)))
        let calls = await renderer.calls
        XCTAssertEqual(calls.count, wanted.count)
        XCTAssertEqual(calls.map(\.page), wanted.map(\.key.page))
        XCTAssertEqual(calls.map(\.rect), wanted.map(\.pixels))
        XCTAssertTrue(calls.allSatisfy { $0.scale == 1 })
        let concurrent = await renderer.maxConcurrent
        XCTAssertEqual(concurrent, 1)
    }

    /// Eine Kachel, die während des Renderns aus dem Bild läuft, wird verworfen; danach
    /// kommt nur noch, was am neuen Ort gebraucht wird.
    func testTileScrolledAwayDuringRenderIsDropped() async {
        let renderer = FakeRenderer(pages: 10)
        await renderer.hold()
        let layer = TiledDocumentLayer()
        layer.setDocument(renderer)
        layer.update(width: width, displayScale: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 1 }

        let far = CGRect(x: 0, y: 16 + 8 * 808, width: 644, height: 400)
        layer.update(width: width, displayScale: 1, visible: far)
        await renderer.release()
        await waitUntilIdle(layer)

        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, far))
        let pages = Set(await renderer.calls.dropFirst().map(\.page))
        XCTAssertTrue(pages.isSubset(of: Set(wantedKeys(layer, far).map(\.page))))
    }

    /// Ein neues Dokument hebt die Generation; das Ergebnis des alten kommt nicht an.
    func testNewDocumentDiscardsOldResult() async {
        let old = FakeRenderer(pages: 10)
        await old.hold()
        let layer = TiledDocumentLayer()
        layer.setDocument(old)
        layer.update(width: width, displayScale: 1, visible: visible)
        await waitFor { await old.waitingCount == 1 }
        let generation = layer.generation

        let new = FakeRenderer(pages: 10)
        await new.hold()
        layer.setDocument(new)
        XCTAssertGreaterThan(layer.generation, generation)
        layer.update(width: width, displayScale: 1, visible: visible)

        // Das alte Ergebnis kommt an, während das neue Dokument schon dieselben Kacheln wünscht;
        // die Warteschlange ruft das neue erst danach auf.
        await old.release()
        await waitFor { await new.waitingCount == 1 }
        XCTAssertTrue(layer.renderedTiles.isEmpty)
        let oldCalls = await old.calls
        XCTAssertEqual(oldCalls.count, 1)

        await new.release()
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Neue Breite: alte Kacheln bleiben skaliert stehen, nichts wird angefordert; nach der
    /// Pause steigt die Generation und es wird in der neuen Skala gerendert.
    func testWidthChangeScalesOldTilesThenRerenders() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer()
        layer.rescaleDelay = .milliseconds(50)
        layer.setDocument(renderer)
        layer.update(width: width, displayScale: 1, visible: visible)
        await waitUntilIdle(layer)
        let before = layer.renderedTiles
        let generation = layer.generation
        let callsBefore = await renderer.calls.count

        // Breite 950: Layout-Skala 1,5.
        let wide = CGRect(x: 0, y: visible.minY * 1.5, width: 950, height: 400)
        layer.update(width: 950, displayScale: 1, visible: wide)
        XCTAssertTrue(layer.isRescalePending)
        XCTAssertEqual(layer.renderedTiles, before)
        XCTAssertEqual(layer.tileScale(page: 3) ?? 0, 1.5, accuracy: 1e-9)
        XCTAssertEqual(layer.generation, generation)
        await waitUntilIdle(layer)
        let callsPending = await renderer.calls.count
        XCTAssertEqual(callsPending, callsBefore)

        await waitFor { !layer.isRescalePending }
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.generation, generation + 1)
        XCTAssertEqual(layer.tileScale(page: 3) ?? 0, 1, accuracy: 1e-9)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, wide))
        let lastScale = await renderer.calls.last?.scale
        XCTAssertEqual(lastScale, 1.5)
    }

    /// Zurück auf die alte Breite vor Ablauf der Pause: kein Neurendern.
    func testWidthBackBeforeDelayKeepsTiles() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer()
        layer.rescaleDelay = .milliseconds(100)
        layer.setDocument(renderer)
        // Oben im Dokument: bei beiden Breiten liegt nur Seite 0 im Vorlauf.
        let visible = CGRect(x: 0, y: 16, width: 644, height: 400)
        layer.update(width: width, displayScale: 1, visible: visible)
        await waitUntilIdle(layer)
        let generation = layer.generation
        let calls = await renderer.calls.count

        layer.update(width: 950, displayScale: 1, visible: visible)
        XCTAssertTrue(layer.isRescalePending)
        layer.update(width: width, displayScale: 1, visible: visible)
        XCTAssertFalse(layer.isRescalePending)
        try? await Task.sleep(for: .milliseconds(200))
        await waitUntilIdle(layer)

        XCTAssertEqual(layer.generation, generation)
        let callsAfter = await renderer.calls.count
        XCTAssertEqual(callsAfter, calls)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Eine gescheiterte Kachel bleibt leer und wird in derselben Generation nicht
    /// wiederholt, in der nächsten schon.
    func testFailedTileIsNotRetriedInSameGeneration() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer()
        layer.setDocument(renderer)
        let layout = TileLayout(pageSizes: renderer.pageSizes, width: width, displayScale: 1)
        guard let target = layout.wantedTiles(visible: visible).first else {
            return XCTFail("keine Kachel")
        }
        await renderer.fail(FakeRenderer.Call(page: target.key.page, rect: target.pixels, scale: 1))
        layer.update(width: width, displayScale: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.renderedTiles.contains(target.key))

        // Kleiner Scroll: dieselbe Generation, die Kachel bleibt gewünscht.
        layer.update(width: width, displayScale: 1, visible: visible.offsetBy(dx: 0, dy: 1))
        await waitUntilIdle(layer)
        var attempts = await renderer.calls.filter { $0.rect == target.pixels && $0.page == target.key.page }
        XCTAssertEqual(attempts.count, 1)

        // Neue Generation (gleiches Raster): derselbe Aufruf wird wiederholt, die Kachel gelingt nicht
        // mehr als Fehler, weil sie nur einmal scheitern soll.
        layer.setDocument(renderer)
        layer.update(width: width, displayScale: 1, visible: visible)
        await waitUntilIdle(layer)
        attempts = await renderer.calls.filter { $0.rect == target.pixels && $0.page == target.key.page }
        XCTAssertEqual(attempts.count, 2)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }
}
