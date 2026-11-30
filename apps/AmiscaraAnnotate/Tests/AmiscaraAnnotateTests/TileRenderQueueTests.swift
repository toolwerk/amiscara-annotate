import CoreGraphics
import XCTest

/// Die Warteschlange mit ihrer Voreinstellung: bis zu vier Aufträge zugleich beim Kern,
/// Abbruch dessen, was keine Quelle mehr will (#113).
@MainActor
final class TileRenderQueueTests: XCTestCase {
    /// Zoom 1 bei Skala 1: Seiten 612 x 792, je 2 x 2 Kacheln, Seite i ab 16 + i * 808.
    private let visible = CGRect(x: 0, y: 16 + 3 * 808, width: 644, height: 400)

    private func continuous(_ renderer: FakeRenderer) -> TileLayout {
        TileLayout(
            pageSizes: renderer.pageSizes,
            spreads: TileLayout.spreads(pageCount: renderer.pageSizes.count, mode: .continuous, coverAlone: true))
    }

    private func wantedKeys(_ layer: TiledDocumentLayer, _ visible: CGRect) -> Set<TileKey> {
        Set(layer.layout?.wantedTiles(visible: visible, renderScale: layer.tileScale).map(\.key) ?? [])
    }

    private func waitUntilIdle(_ queue: TileRenderQueue, file: StaticString = #filePath, line: UInt = #line) async {
        for _ in 0..<2000 {
            await Task.yield()
            if !queue.isRunning { return }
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

    /// Höchstens vier Aufträge zugleich, alle gewünschten Kacheln kommen an.
    func testAtMostFourAtOnce() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue()
        XCTAssertEqual(queue.maxInFlight, 4)
        let layer = TiledDocumentLayer(queue: queue)
        layer.setDocument(renderer)
        await renderer.hold()
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 4 }
        try? await Task.sleep(for: .milliseconds(30))
        let waiting = await renderer.waitingCount
        XCTAssertEqual(waiting, 4)
        XCTAssertEqual(queue.inFlight, 4)

        await renderer.release()
        await waitUntilIdle(queue)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
        let concurrent = await renderer.maxConcurrent
        XCTAssertEqual(concurrent, 4)
        let cancelled = await renderer.cancelled
        XCTAssertTrue(cancelled.isEmpty)
    }

    /// Was beim Blättern aus dem Bild läuft, bricht die Warteschlange ab, solange es wartet;
    /// es zählt nicht als gescheitert und wird beim Zurückblättern wieder angefragt.
    func testTilesScrolledAwayAreCancelledNotFailed() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue()
        let layer = TiledDocumentLayer(queue: queue)
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        let middle = visible.offsetBy(dx: 0, dy: 900)
        let far = CGRect(x: 0, y: 16 + 8 * 808, width: 644, height: 400)

        await renderer.hold()
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: middle)
        await waitFor { await renderer.waitingCount == 4 }
        let first = await renderer.calls
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: far)
        // Die vier alten sind abgebrochen, vier neue für den neuen Ort laufen.
        await waitFor { await renderer.waitingCount == 8 }
        XCTAssertEqual(queue.inFlight, 4)
        await renderer.release()
        await waitUntilIdle(queue)

        let cancelled = await renderer.cancelled
        XCTAssertEqual(cancelled.count, first.count)
        XCTAssertTrue(first.allSatisfy(cancelled.contains))
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, far))

        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: middle)
        await waitUntilIdle(queue)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, middle))
    }

    /// Eine Miniatur, deren Zelle verschwindet, wird abgebrochen; die Ansicht fragt mit
    /// Vorrang „sichtbar“, die Miniaturen mit „Miniatur“.
    func testReleasedThumbnailIsCancelledAndPrioritiesFollowTheRank() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue()
        let layer = TiledDocumentLayer(queue: queue)
        let thumbnails = ThumbnailStore(queue: queue)
        layer.setDocument(renderer)
        thumbnails.setDocument(renderer)

        await renderer.hold()
        thumbnails.request(0)
        await waitFor { await renderer.waitingCount == 1 }
        thumbnails.release(0)
        XCTAssertEqual(queue.inFlight, 0, "sofort abgebrochen")
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        thumbnails.request(1)
        await renderer.release()
        await waitUntilIdle(queue)

        let cancelled = await renderer.cancelled
        XCTAssertEqual(cancelled.map(\.page), [0])
        XCTAssertNil(thumbnails.images[0])
        XCTAssertNotNil(thumbnails.images[1])
        XCTAssertFalse(thumbnails.failed.contains(0))
        let thumbnailScale = Double(
            TileLayout.previewScale(pageSize: renderer.pageSizes[0], longEdge: ThumbnailStore.longEdge))
        let calls = await renderer.calls
        let priorities = await renderer.priorities
        for (call, priority) in zip(calls, priorities) {
            XCTAssertEqual(priority, call.scale == thumbnailScale ? .thumbnail : .visible)
        }
    }

    /// Wird die Warteschlange mit ihrer Hälfte freigegeben, brechen ihre Aufträge ab.
    func testReleasedQueueCancelsItsJobs() async {
        let renderer = FakeRenderer(pages: 10)
        await renderer.hold()
        var queue: TileRenderQueue? = TileRenderQueue()
        var layer: TiledDocumentLayer? = TiledDocumentLayer(queue: queue)
        layer?.setDocument(renderer)
        layer?.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 4 }
        layer = nil
        queue = nil
        await renderer.release()
        await waitFor { await renderer.cancelled.count == 4 }
        XCTAssertNil(queue)
        XCTAssertNil(layer)
    }
}
