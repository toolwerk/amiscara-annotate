import CoreGraphics
import XCTest

/// Attrappe des Kerns: zeichnet Aufrufe auf, kann Aufrufe anhalten und Kacheln scheitern lassen.
actor FakeRenderer: TileRenderer {
    struct Call: Equatable {
        var page: Int
        var rect: TilePixelRect
        var scale: Double
        var style: TileStyle = .normal
    }

    nonisolated let pageSizes: [CGSize]
    private(set) var calls: [Call] = []
    /// Vorrang je Aufruf, in der Reihenfolge von `calls`.
    private(set) var priorities: [TilePriority] = []
    /// Aufrufe, deren Task während des Wartens abgebrochen wurde.
    private(set) var cancelled: [Call] = []
    private(set) var maxConcurrent = 0
    private var running = 0
    private var held = false
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var failing: [Call] = []

    init(pages: Int, size: CGSize = CGSize(width: 612, height: 792)) {
        pageSizes = Array(repeating: size, count: pages)
    }

    func hold() { held = true }

    /// Hält Abfragen des Texts an (`MarkupModelTests`), bis `releaseText()` kommt.
    private var textHeld = false
    private var textWaiting: [CheckedContinuation<Void, Never>] = []

    func holdText() { textHeld = true }

    /// Ob das PDF der Attrappe das Kopieren erlaubt (`MarkupModelTests`, #284).
    private(set) var allowsCopy = true
    /// Hält die Antwort auf das Recht zum Kopieren an, bis `releaseCopy()` kommt.
    private var copyHeld = false
    private var copyWaiting: [CheckedContinuation<Void, Never>] = []

    func denyCopy() { allowsCopy = false }

    func holdCopy() { copyHeld = true }

    func releaseCopy() {
        copyHeld = false
        let continuations = copyWaiting
        copyWaiting = []
        for continuation in continuations { continuation.resume() }
    }

    var copyWaitingCount: Int { copyWaiting.count }

    /// Das Recht zum Kopieren, nach dem Warten, solange es angehalten ist.
    func answerCopy() async -> Bool {
        if copyHeld { await withCheckedContinuation { copyWaiting.append($0) } }
        return allowsCopy
    }

    func releaseText() {
        textHeld = false
        let continuations = textWaiting
        textWaiting = []
        for continuation in continuations { continuation.resume() }
    }

    var textWaitingCount: Int { textWaiting.count }

    /// Wartet, solange Abfragen des Texts angehalten sind.
    func passText() async {
        if textHeld { await withCheckedContinuation { textWaiting.append($0) } }
    }

    func release() {
        held = false
        let continuations = waiting
        waiting = []
        for continuation in continuations { continuation.resume() }
    }

    /// Lässt den nächsten gleichen Aufruf einmal scheitern.
    func fail(_ call: Call) { failing.append(call) }

    var waitingCount: Int { waiting.count }

    func renderTile(page: Int, rect: TilePixelRect, scale: Double, style: TileStyle, priority: TilePriority)
        async throws(CoreError) -> CGImage
    {
        let call = Call(page: page, rect: rect, scale: scale, style: style)
        calls.append(call)
        priorities.append(priority)
        running += 1
        maxConcurrent = max(maxConcurrent, running)
        // Suspension-Punkt, damit ein zweiter paralleler Aufruf sichtbar würde.
        await Task.yield()
        if held {
            await withCheckedContinuation { waiting.append($0) }
        }
        running -= 1
        // Wie der Kern: ein abgebrochener Auftrag endet mit einem Fehler.
        if Task.isCancelled {
            cancelled.append(call)
            throw .other("abgebrochen")
        }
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

/// Die Tests der Kachelansicht prüfen die Reihenfolge ihrer Wünsche mit einer Warteschlange,
/// die einen Auftrag zur Zeit gibt; mehrere zugleich und den Abbruch prüft
/// `TileRenderQueueTests`.
@MainActor
final class TiledDocumentLayerTests: XCTestCase {
    /// Zoom 1 bei Skala 1: Seiten 612 x 792, je 2 x 2 Kacheln, Seite i ab 16 + i * 808.
    private let visible = CGRect(x: 0, y: 16 + 3 * 808, width: 644, height: 400)
    private let previewScale = Double(TileLayout.previewScale(pageSize: CGSize(width: 612, height: 792)))

    private func continuous(_ renderer: FakeRenderer) -> TileLayout {
        TileLayout(
            pageSizes: renderer.pageSizes,
            spreads: TileLayout.spreads(pageCount: renderer.pageSizes.count, mode: .continuous, coverAlone: true))
    }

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
        Set(layer.layout?.wantedTiles(visible: visible, renderScale: layer.tileScale).map(\.key) ?? [])
    }

    /// Aufrufe für Kacheln, ohne Vorschauen.
    private func tileCalls(_ renderer: FakeRenderer) async -> [FakeRenderer.Call] {
        await renderer.calls.filter { $0.scale != previewScale }
    }

    /// Vorschau der sichtbaren Seite zuerst, dann die sichtbaren Kacheln, dann die
    /// Vorschauen im Vorlauf, dann die Kacheln im Vorlauf; nie zwei Aufrufe gleichzeitig.
    func testPreviewBeforeTilesCenterFirstOneAtATime() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)

        let wanted = layout.wantedTiles(visible: visible, renderScale: 1)
        XCTAssertFalse(wanted.isEmpty)
        XCTAssertEqual(layer.renderedTiles, Set(wanted.map(\.key)))
        let calls = await renderer.calls
        XCTAssertEqual(calls.first?.page, 3)
        XCTAssertEqual(calls.first?.scale, previewScale)
        XCTAssertEqual(calls.first?.rect, TilePixelRect(x: 0, y: 0, width: 395, height: 512))

        let tiles = await tileCalls(renderer)
        XCTAssertEqual(tiles.count, wanted.count)
        XCTAssertTrue(tiles.allSatisfy { $0.scale == 1 })
        XCTAssertEqual(Set(tiles.map(\.rect)), Set(wanted.map(\.pixels)))
        // Reihenfolge: Vorschau (sichtbar), sichtbare Kacheln, Vorschauen im Vorlauf, Kacheln im Vorlauf.
        let near = Set(
            wanted.filter {
                let origin = layout.pageFrames[$0.key.page]?.origin ?? .zero
                return $0.frame.offsetBy(dx: origin.x, dy: origin.y).intersects(visible)
            }.map { "\($0.key.page)/\($0.pixels.x)/\($0.pixels.y)" })
        let kinds = calls.map { call -> String in
            if call.scale == previewScale { return "Vorschau" }
            return near.contains("\(call.page)/\(call.rect.x)/\(call.rect.y)") ? "sichtbar" : "Vorlauf"
        }
        let runs = kinds.reduce(into: [String]()) { runs, kind in
            if runs.last != kind { runs.append(kind) }
        }
        XCTAssertEqual(runs, ["Vorschau", "sichtbar", "Vorschau", "Vorlauf"])
        // Vorschauen eine Fensterhöhe voraus und mindestens zwei Seiten je Richtung.
        XCTAssertEqual(layer.cachedPreviews, [0, 1, 2, 3, 4, 5])
        XCTAssertTrue(layer.showsPreview(page: 3))
        let concurrent = await renderer.maxConcurrent
        XCTAssertEqual(concurrent, 1)
    }

    /// Eine Kachel, die während des Renderns aus dem Bild läuft, wird verworfen; danach
    /// kommt nur noch, was am neuen Ort gebraucht wird.
    func testTileScrolledAwayDuringRenderIsDropped() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        let before = await renderer.calls.count

        let far = CGRect(x: 0, y: 16 + 8 * 808, width: 644, height: 400)
        await renderer.hold()
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible.offsetBy(dx: 0, dy: 900))
        await waitFor { await renderer.waitingCount == 1 }
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: far)
        await renderer.release()
        await waitUntilIdle(layer)

        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, far))
        let later = await renderer.calls.dropFirst(before + 1).filter { $0.scale == 1 }
        XCTAssertTrue(Set(later.map(\.page)).isSubset(of: Set(wantedKeys(layer, far).map(\.page))))
    }

    /// Ein neues Dokument hebt die Generation und leert die Vorschauen; das Ergebnis des
    /// alten kommt nicht an.
    func testNewDocumentDiscardsOldResult() async {
        let old = FakeRenderer(pages: 10)
        await old.hold()
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(old)
        layer.update(layout: continuous(old), displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await old.waitingCount == 1 }
        let generation = layer.generation

        let new = FakeRenderer(pages: 10)
        await new.hold()
        layer.setDocument(new)
        XCTAssertGreaterThan(layer.generation, generation)
        layer.update(layout: continuous(new), displayScale: 1, zoom: 1, visible: visible)

        // Das neue Dokument bricht den Auftrag des alten ab; dessen Ergebnis (die Vorschau)
        // kommt nicht an, während das neue dieselbe wünscht.
        await old.release()
        await waitFor { await new.waitingCount == 1 }
        await waitFor { await old.cancelled.count == 1 }
        XCTAssertTrue(layer.renderedTiles.isEmpty)
        XCTAssertTrue(layer.cachedPreviews.isEmpty)
        let oldCalls = await old.calls
        XCTAssertEqual(oldCalls.count, 1)

        await new.release()
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Neuer Zoom: die alten Kacheln bleiben, nichts wird angefordert; nach der Pause
    /// steigt die Generation und es wird in der neuen Skala gerendert.
    func testZoomChangeKeepsOldTilesThenRerenders() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.rescaleDelay = .milliseconds(50)
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        let before = layer.renderedTiles
        let generation = layer.generation
        let callsBefore = await tileCalls(renderer).count

        // Zoom 1,5: derselbe Mittelpunkt, zwei Drittel der Fläche.
        let zoomed = visible.insetBy(dx: 644 / 6, dy: 400 / 6)
        layer.update(layout: layout, displayScale: 1, zoom: 1.5, visible: zoomed)
        XCTAssertTrue(layer.isRescalePending)
        XCTAssertEqual(layer.renderedTiles, before)
        XCTAssertEqual(layer.generation, generation)
        await waitUntilIdle(layer)
        let callsPending = await tileCalls(renderer).count
        XCTAssertEqual(callsPending, callsBefore)

        await waitFor { !layer.isRescalePending }
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.generation, generation + 1)
        XCTAssertEqual(layer.tileScale, 1.5)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, zoomed))
        XCTAssertFalse(layer.hasStaleTiles(page: 3))
        let lastScale = await renderer.calls.last?.scale
        XCTAssertEqual(lastScale, 1.5)
    }

    /// Die Kacheln der vorigen Skala bleiben unter den neuen, bis diese die Seite abdecken.
    func testStaleTilesStayUntilCovered() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.hasStaleTiles(page: 3))

        await renderer.hold()
        layer.update(layout: layout, displayScale: 1, zoom: 2, visible: visible, liveZoom: true)
        layer.zoomSettled()
        await waitFor { await renderer.waitingCount == 1 }
        XCTAssertTrue(layer.hasStaleTiles(page: 3))
        XCTAssertTrue(layer.renderedTiles.isEmpty)

        // Nach einer Kachel ist die Seite noch nicht abgedeckt.
        await renderer.release()
        await renderer.hold()
        await waitFor { await renderer.waitingCount == 1 }
        XCTAssertTrue(layer.hasStaleTiles(page: 3))
        XCTAssertFalse(layer.renderedTiles.isEmpty)

        await renderer.release()
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.hasStaleTiles(page: 3))
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Zweiter Zoom, bevor die Seite in der ersten neuen Skala abgedeckt ist: die
    /// vollständige Ebene der vorigen Skala bleibt, die angefangene fällt weg.
    func testSecondZoomKeepsCompleteStaleLayer() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)

        await renderer.hold()
        layer.update(layout: layout, displayScale: 1, zoom: 2, visible: visible, liveZoom: true)
        layer.zoomSettled()
        await waitFor { await renderer.waitingCount == 1 }
        await renderer.release()
        await renderer.hold()
        await waitFor { await renderer.waitingCount == 1 }
        XCTAssertFalse(layer.renderedTiles.isEmpty)
        XCTAssertTrue(layer.hasStaleTiles(page: 3))

        layer.update(layout: layout, displayScale: 1, zoom: 3, visible: visible, liveZoom: true)
        layer.zoomSettled()
        XCTAssertTrue(layer.hasStaleTiles(page: 3))
        XCTAssertTrue(layer.renderedTiles.isEmpty)
        XCTAssertEqual(layer.staleTileScale(page: 3), 1)
        await renderer.release()
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.hasStaleTiles(page: 3))
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Scrollen bei ausstehender Skala schiebt das Neurendern nicht auf.
    func testScrollingDoesNotPostponeRescale() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.rescaleDelay = .milliseconds(80)
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)

        layer.update(layout: layout, displayScale: 1, zoom: 2, visible: visible)
        for step in 1...6 {
            try? await Task.sleep(for: .milliseconds(25))
            layer.update(
                layout: layout, displayScale: 1, zoom: 2,
                visible: visible.offsetBy(dx: 0, dy: CGFloat(step)))
        }
        XCTAssertFalse(layer.isRescalePending)
        XCTAssertEqual(layer.tileScale, 2)
    }

    /// Zurück auf den alten Zoom vor Ablauf der Pause: kein Neurendern.
    func testZoomBackBeforeDelayKeepsTiles() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.rescaleDelay = .milliseconds(100)
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        let generation = layer.generation
        let calls = await renderer.calls.count

        layer.update(layout: layout, displayScale: 1, zoom: 1.5, visible: visible)
        XCTAssertTrue(layer.isRescalePending)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        XCTAssertFalse(layer.isRescalePending)
        try? await Task.sleep(for: .milliseconds(200))
        await waitUntilIdle(layer)

        XCTAssertEqual(layer.generation, generation)
        let callsAfter = await renderer.calls.count
        XCTAssertEqual(callsAfter, calls)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Während der Zoom-Geste wird nichts angefordert, auch nicht nach der Pause; erst
    /// nach dem Loslassen in der neuen Skala.
    func testLiveZoomRequestsNothingUntilSettled() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.rescaleDelay = .milliseconds(20)
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        let generation = layer.generation
        let calls = await renderer.calls.count

        for zoom in [1.2, 1.6, 2] as [CGFloat] {
            layer.update(layout: layout, displayScale: 1, zoom: zoom, visible: visible, liveZoom: true)
        }
        try? await Task.sleep(for: .milliseconds(100))
        await waitUntilIdle(layer)
        let during = await renderer.calls.count
        XCTAssertEqual(during, calls)
        XCTAssertTrue(layer.isRescalePending)
        XCTAssertEqual(layer.generation, generation)

        layer.zoomSettled()
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.generation, generation + 1)
        let scales = Set(await tileCalls(renderer).dropFirst(calls).map(\.scale))
        XCTAssertEqual(scales, [2])
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Geblättert: die Seite der Nachbarzeile wird vorab gerendert, hängt aber nicht im
    /// Dokument; nach dem Blättern hängt sie mit ihren Kacheln, ohne neuen Aufruf.
    func testPrefetchRendersNeighborPage() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let sizes = renderer.pageSizes
        let row = TileLayout(pageSizes: sizes, spreads: [[3]])
        let whole = CGRect(origin: .zero, size: row.contentSize)
        layer.update(layout: row, displayScale: 1, zoom: 1, visible: whole, prefetch: [2, 4])
        await waitUntilIdle(layer)

        XCTAssertEqual(layer.pageState(4).exists, true)
        XCTAssertEqual(layer.pageState(4).attached, false)
        XCTAssertEqual(layer.pageState(3).attached, true)
        XCTAssertTrue(layer.cachedPreviews.isSuperset(of: [2, 3, 4]))
        let neighbor = Set(TileLayout.tiles(page: 4, pageSize: sizes[4], renderScale: 1).map(\.key))
        XCTAssertTrue(neighbor.isSubset(of: layer.renderedTiles))
        let calls = await renderer.calls.count

        let next = TileLayout(pageSizes: sizes, spreads: [[4]])
        layer.update(layout: next, displayScale: 1, zoom: 1, visible: whole, prefetch: [3, 5])
        XCTAssertEqual(layer.pageState(4).attached, true)
        XCTAssertEqual(layer.pageState(3).attached, false)
        XCTAssertTrue(neighbor.isSubset(of: layer.renderedTiles))
        await waitUntilIdle(layer)
        let after = await renderer.calls.dropFirst(calls)
        XCTAssertFalse(after.contains { $0.page == 4 })
        XCTAssertTrue(after.contains { $0.page == 5 })
    }

    /// Höchstens 40 Vorschauen im Speicher, die zuletzt gebrauchten bleiben.
    func testPreviewCacheKeepsMostRecent() async {
        let renderer = FakeRenderer(pages: 60)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        for page in 0..<60 {
            let visible = CGRect(x: 0, y: 16 + CGFloat(page) * 808, width: 644, height: 400)
            layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
            await waitUntilIdle(layer)
            XCTAssertLessThanOrEqual(layer.cachedPreviews.count, TiledDocumentLayer.previewLimit)
        }
        XCTAssertEqual(layer.cachedPreviews.count, TiledDocumentLayer.previewLimit)
        XCTAssertTrue(layer.cachedPreviews.contains(59))
        XCTAssertFalse(layer.cachedPreviews.contains(0))
        // Jede Vorschau wurde genau einmal gerendert.
        let previews = await renderer.calls.filter { $0.scale == previewScale }.map(\.page)
        XCTAssertEqual(previews.count, Set(previews).count)
    }

    /// Eine gescheiterte Vorschau bleibt weiß und wird nicht wiederholt.
    func testFailedPreviewIsNotRetried() async {
        let renderer = FakeRenderer(pages: 10)
        await renderer.fail(
            FakeRenderer.Call(page: 3, rect: TilePixelRect(x: 0, y: 0, width: 395, height: 512), scale: previewScale))
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.showsPreview(page: 3))
        XCTAssertFalse(layer.cachedPreviews.contains(3))

        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible.offsetBy(dx: 0, dy: 1))
        await waitUntilIdle(layer)
        let attempts = await renderer.calls.filter { $0.page == 3 && $0.scale == previewScale }
        XCTAssertEqual(attempts.count, 1)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible.offsetBy(dx: 0, dy: 1)))
    }

    /// Eine gescheiterte Kachel bleibt leer und wird in derselben Generation nicht
    /// wiederholt, in der nächsten schon.
    func testFailedTileIsNotRetriedInSameGeneration() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        guard let target = layout.wantedTiles(visible: visible, renderScale: 1).first else {
            return XCTFail("keine Kachel")
        }
        await renderer.fail(FakeRenderer.Call(page: target.key.page, rect: target.pixels, scale: 1))
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.renderedTiles.contains(target.key))

        // Kleiner Scroll: dieselbe Generation, die Kachel bleibt gewünscht.
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible.offsetBy(dx: 0, dy: 1))
        await waitUntilIdle(layer)
        var attempts = await renderer.calls.filter {
            $0.rect == target.pixels && $0.page == target.key.page && $0.scale == 1
        }
        XCTAssertEqual(attempts.count, 1)

        // Neue Generation (gleiches Raster): dieselbe Kachel wird erneut angefordert und gelingt jetzt,
        // weil der Fehler nur einmal auftritt.
        layer.setDocument(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        attempts = await renderer.calls.filter {
            $0.rect == target.pixels && $0.page == target.key.page && $0.scale == 1
        }
        XCTAssertEqual(attempts.count, 2)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    // MARK: Stil

    /// Neuer Stil ohne neues Dokument: alles wird im neuen Stil neu angefordert, die alten
    /// Kacheln und die alte Vorschau bleiben stehen, bis die neuen da sind.
    func testStyleChangeRerendersAndKeepsOldLayersUntilCovered() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        let wanted = wantedKeys(layer, visible)
        let generation = layer.generation
        let before = await renderer.calls.count

        await renderer.hold()
        layer.setStyle(.night)
        XCTAssertEqual(layer.generation, generation + 1)
        XCTAssertEqual(layer.pageColor(page: 3), TileStyle.night.pageColor)
        await waitFor { await renderer.waitingCount == 1 }
        // Bis die neuen kommen: alte Kacheln als Ebene darunter, alte Vorschau an der Seite.
        XCTAssertTrue(layer.hasStaleTiles(page: 3))
        XCTAssertTrue(layer.renderedTiles.isEmpty)
        XCTAssertTrue(layer.showsPreview(page: 3))
        XCTAssertFalse(layer.showsCurrentPreview(page: 3))

        await renderer.release()
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.renderedTiles, wanted)
        XCTAssertFalse(layer.hasStaleTiles(page: 3))
        XCTAssertTrue(layer.showsCurrentPreview(page: 3))
        let after = await renderer.calls.dropFirst(before)
        XCTAssertTrue(after.allSatisfy { $0.style == .night })
        XCTAssertEqual(after.first?.page, 3)
        XCTAssertEqual(after.first?.scale, previewScale)
        XCTAssertEqual(after.filter { $0.scale == 1 }.count, wanted.count)
    }

    /// Die Markierung eines Treffers liegt über den Kacheln ihrer Seite, auch nach neuer
    /// Skala und neuem Stil, hängt an einer Seite, deren Ebene später entsteht, und geht
    /// mit `nil` und mit einem neuen Dokument.
    func testHighlightStaysOnTopAcrossScaleAndStyle() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        let marks = [CGRect(x: 72, y: 100, width: 80, height: 12), CGRect(x: 72, y: 114, width: 40, height: 12)]
        // Vor dem Layout gibt es die Ebene der Seite noch nicht.
        layer.setHighlight(PageHighlight(page: 3, rects: marks))
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.highlightRects(page: 3), marks)
        XCTAssertTrue(layer.highlightIsOnTop(page: 3))
        XCTAssertEqual(layer.highlightRects(page: 4), [])

        layer.update(layout: continuous(renderer), displayScale: 2, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.highlightRects(page: 3), marks)
        XCTAssertTrue(layer.highlightIsOnTop(page: 3))

        layer.setStyle(.night)
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.highlightRects(page: 3), marks)
        XCTAssertTrue(layer.highlightIsOnTop(page: 3))

        layer.setHighlight(nil)
        XCTAssertEqual(layer.highlightRects(page: 3), [])

        layer.setHighlight(PageHighlight(page: 3, rects: marks))
        layer.setDocument(FakeRenderer(pages: 10))
        XCTAssertNil(layer.highlight)
    }

    /// Derselbe Stil noch einmal fordert nichts an.
    func testSameStyleRequestsNothing() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        layer.setStyle(.sepia)
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        let generation = layer.generation
        let before = await renderer.calls
        XCTAssertTrue(before.allSatisfy { $0.style == .sepia })

        layer.setStyle(.sepia)
        await waitUntilIdle(layer)
        XCTAssertEqual(layer.generation, generation)
        let after = await renderer.calls
        XCTAssertEqual(after, before)
    }

    /// Eine Vorschau im alten Stil, die nach dem Wechsel ankommt, wird verworfen und im
    /// neuen Stil neu angefordert.
    func testPreviewOfOldStyleIsDropped() async {
        let renderer = FakeRenderer(pages: 10)
        await renderer.hold()
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 1 }

        layer.setStyle(.night)
        await renderer.release()
        await waitUntilIdle(layer)
        let calls = await renderer.calls
        guard calls.count >= 2 else { return XCTFail("nur \(calls.count) Aufrufe") }
        XCTAssertEqual(calls[0].style, .normal)
        XCTAssertEqual(calls[1].style, .night)
        XCTAssertEqual(calls[1].page, 3)
        XCTAssertEqual(calls[1].scale, previewScale)
        XCTAssertTrue(layer.showsCurrentPreview(page: 3))
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
    }

    /// Eine Vorschau von vor dem neuen Rendern (etwa vor dem Ausblenden der Annotationen
    /// des PDFs) wird abgebrochen und neu angefordert, auch im selben Stil.
    func testPreviewBeforeRenderAgainIsDropped() async {
        let renderer = FakeRenderer(pages: 10)
        await renderer.hold()
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 1 }

        layer.renderAgain()
        await renderer.release()
        await waitUntilIdle(layer)
        let calls = await renderer.calls
        let cancelled = await renderer.cancelled
        guard calls.count >= 2 else { return XCTFail("nur \(calls.count) Aufrufe") }
        XCTAssertEqual(cancelled, [calls[0]])
        XCTAssertEqual(calls[1], calls[0], "dieselbe Vorschau neu angefordert")
        XCTAssertTrue(layer.showsCurrentPreview(page: 3))
    }

    /// Scheitert nach dem Wechsel die neue Vorschau, fällt die alte weg, statt im alten
    /// Stil stehen zu bleiben.
    func testFailedPreviewAfterStyleChangeDropsOldPreview() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        layer.setDocument(renderer)
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertTrue(layer.showsPreview(page: 3))

        await renderer.fail(
            FakeRenderer.Call(
                page: 3, rect: TilePixelRect(x: 0, y: 0, width: 395, height: 512), scale: previewScale,
                style: .night))
        layer.setStyle(.night)
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.showsPreview(page: 3))
        XCTAssertTrue(layer.showsCurrentPreview(page: 4))
    }

    /// Ansicht und Miniaturen teilen die Warteschlange: eine laufende Miniatur rendert zu
    /// Ende, danach kommen erst alle Vorschauen und Kacheln der Ansicht, dann die übrigen
    /// Miniaturen; jedes Ergebnis geht an die Quelle seines Auftrags.
    func testThumbnailsWaitForTheView() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue(maxInFlight: 1)
        let layer = TiledDocumentLayer(queue: queue)
        let thumbnails = ThumbnailStore(queue: queue)
        layer.setDocument(renderer)
        thumbnails.setDocument(renderer)
        let thumbnailScale = Double(
            TileLayout.previewScale(pageSize: renderer.pageSizes[0], longEdge: ThumbnailStore.longEdge))

        await renderer.hold()
        for page in 0..<3 { thumbnails.request(page) }
        await waitFor { await renderer.waitingCount == 1 }
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await renderer.release()
        await waitUntilIdle(layer)

        let calls = await renderer.calls
        let isThumbnail = calls.map { $0.scale == thumbnailScale }
        XCTAssertEqual(isThumbnail.filter { $0 }.count, 3)
        XCTAssertEqual(isThumbnail.first, true)
        // Nach der ersten Miniatur erst alles der Ansicht, dann die Miniaturen.
        let view = isThumbnail.dropFirst().prefix { !$0 }
        XCTAssertEqual(view.count, calls.count - 3)
        XCTAssertEqual(Set(thumbnails.images.keys), [0, 1, 2])
        XCTAssertEqual(layer.renderedTiles, Set(layout.wantedTiles(visible: visible, renderScale: 1).map(\.key)))
        // Die Miniaturen fragen den Kern mit Vorrang „Miniatur“; den Vorrang der Ansicht
        // prüft `TileRenderQueueTests`.
        let priorities = await renderer.priorities
        for (thumbnail, priority) in zip(isThumbnail, priorities) where thumbnail {
            XCTAssertEqual(priority, .thumbnail)
        }
    }

    /// Während eines Strichs der Freihand bricht die Pause den laufenden Auftrag ab und
    /// beginnt keinen; sein Ergebnis kommt nicht an (der Kern hat es im Cache). Ein
    /// `resume()` ohne Pause bewirkt nichts.
    func testPausedQueueCancelsAndStartsNothing() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue(maxInFlight: 1)
        let layer = TiledDocumentLayer(queue: queue)
        layer.setDocument(renderer)
        queue.resume()
        XCTAssertFalse(queue.isPaused)

        // Ein Auftrag läuft, dann kommt die Pause: er wird abgebrochen, sein Ergebnis verworfen.
        await renderer.hold()
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 1 }
        queue.pause()
        queue.pause()
        XCTAssertFalse(queue.isRunning)
        await renderer.release()
        await waitFor { await renderer.cancelled.count == 1 }
        try? await Task.sleep(for: .milliseconds(30))
        let paused = await renderer.calls.count
        XCTAssertEqual(paused, 1)
        XCTAssertTrue(layer.cachedPreviews.isEmpty, "das abgebrochene Ergebnis kommt nicht an")

        // Neue Wünsche während der Pause starten nichts; erst die letzte Pause endet.
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible.offsetBy(dx: 0, dy: 808))
        queue.resume()
        try? await Task.sleep(for: .milliseconds(30))
        let stillPaused = await renderer.calls.count
        XCTAssertEqual(stillPaused, 1)
        XCTAssertTrue(queue.isPaused)

        queue.resume()
        XCTAssertFalse(queue.isPaused)
        await waitUntilIdle(layer)
        XCTAssertFalse(layer.cachedPreviews.isEmpty)
        let calls = await renderer.calls.count
        XCTAssertGreaterThan(calls, 1)
        // Der abgebrochene Auftrag (die Vorschau der Seite 3) zählt nicht als gescheitert:
        // Die Seite liegt im Vorlauf und bekommt ihre Vorschau doch noch.
        let cancelled = await renderer.cancelled
        XCTAssertEqual(cancelled.map(\.page), [3])
        XCTAssertTrue(layer.cachedPreviews.isSuperset(of: [3, 4]))
    }

    // MARK: Messung (#52)

    /// „Erste Seite scharf“ kommt einmal je Dokument, erst wenn alle sichtbaren Kacheln
    /// der ersten sichtbaren Seite da sind, und wieder nach einem neuen Dokument.
    func testFirstPageSharpOncePerDocument() async {
        let renderer = FakeRenderer(pages: 10)
        await renderer.hold()
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        var reports = 0
        layer.onFirstPageSharp = { reports += 1 }
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 1 }
        XCTAssertEqual(reports, 0, "nur die Vorschau unterwegs")

        await renderer.release()
        await waitUntilIdle(layer)
        XCTAssertEqual(reports, 1)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible.offsetBy(dx: 0, dy: 200))
        await waitUntilIdle(layer)
        XCTAssertEqual(reports, 1, "Scrollen meldet nicht noch einmal")

        let next = FakeRenderer(pages: 10)
        layer.setDocument(next)
        layer.update(layout: continuous(next), displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertEqual(reports, 2)
    }

    /// Ein Bild beim Blättern ist leer, solange eine sichtbare Seite weder Vorschau noch
    /// Kacheln zeigt; der Bericht beginnt danach neu. Bewegungen vor „erste Seite scharf“
    /// (Öffnen, Ansteuern der Lesestelle) zählen nicht.
    func testScrollingCountsEmptyFrames() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer(queue: TileRenderQueue(maxInFlight: 1))
        await renderer.hold()
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 1 }
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible.offsetBy(dx: 0, dy: 50))
        XCTAssertEqual(layer.scrollFrames, 0, "vor der ersten scharfen Seite")
        await renderer.release()
        await waitUntilIdle(layer)

        // Innerhalb der fertigen Seite: kein leeres Bild.
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible.offsetBy(dx: 0, dy: 150))
        XCTAssertEqual(layer.scrollFrames, 1)
        XCTAssertEqual(layer.emptyFrames, 0)

        // Weit weg, solange nichts gerendert ist: leer.
        await renderer.hold()
        layer.update(
            layout: layout, displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: 16 + 8 * 808, width: 644, height: 400))
        XCTAssertEqual(layer.scrollFrames, 2)
        XCTAssertEqual(layer.emptyFrames, 1)
        await renderer.release()
        await waitUntilIdle(layer)

        layer.reportScrolling()
        XCTAssertEqual(layer.scrollFrames, 0)
        XCTAssertEqual(layer.emptyFrames, 0)
    }
}
