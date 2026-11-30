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
        for (call, priority) in zip(calls, priorities) where call.scale == thumbnailScale {
            XCTAssertEqual(priority, .thumbnail)
        }
        XCTAssertTrue(priorities.contains(.visible), "Sichtbares der Ansicht mit Vorrang „sichtbar“")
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

    /// Was gerade zu sehen ist, geht mit Vorrang „sichtbar“ an den Kern, Vorlauf,
    /// Nachbarzeilen und Vorschauen außerhalb des Bilds mit niedrigerem.
    func testPrefetchGoesAtLowerPriority() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue()
        let layer = TiledDocumentLayer(queue: queue)
        layer.setDocument(renderer)
        let layout = continuous(renderer)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(queue)

        let previewScale = Double(TileLayout.previewScale(pageSize: renderer.pageSizes[0]))
        let visiblePages = Set(layout.pages(in: visible))
        let near = Set(
            layout.wantedTiles(visible: visible, renderScale: 1).filter {
                let origin = layout.pageFrames[$0.key.page]?.origin ?? .zero
                return $0.frame.offsetBy(dx: origin.x, dy: origin.y).intersects(visible)
            }.map { "\($0.key.page)/\($0.pixels.x)/\($0.pixels.y)" })
        let calls = await renderer.calls
        let priorities = await renderer.priorities
        XCTAssertTrue(priorities.contains(.thumbnail), "Vorlauf mit niedrigem Vorrang")
        for (call, priority) in zip(calls, priorities) {
            let seen = call.scale == previewScale
                ? visiblePages.contains(call.page) : near.contains("\(call.page)/\(call.rect.x)/\(call.rect.y)")
            XCTAssertEqual(priority, seen ? .visible : .thumbnail, "\(call)")
        }
    }

    /// Sind alle vier Plätze mit Aufträgen niedrigen Vorrangs belegt, beginnen sichtbare
    /// trotzdem sofort; im Kern überholen sie die wartenden.
    func testVisibleJobsStartWhenLowSlotsAreFull() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue()
        let layer = TiledDocumentLayer(queue: queue)
        let thumbnails = ThumbnailStore(queue: queue)
        layer.setDocument(renderer)
        thumbnails.setDocument(renderer)

        await renderer.hold()
        for page in 0..<6 { thumbnails.request(page) }
        await waitFor { await renderer.waitingCount == 4 }
        layer.update(layout: continuous(renderer), displayScale: 1, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount > 4 }
        try? await Task.sleep(for: .milliseconds(30))
        // Vorschau und Kacheln der sichtbaren Seite, nichts vom Vorlauf.
        let waiting = await renderer.waitingCount
        XCTAssertEqual(queue.inFlight, waiting)
        let priorities = await renderer.priorities
        XCTAssertEqual(Array(priorities.prefix(4)), Array(repeating: .thumbnail, count: 4))
        XCTAssertEqual(Array(priorities.dropFirst(4)), Array(repeating: .visible, count: waiting - 4))

        await renderer.release()
        await waitUntilIdle(queue)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
        XCTAssertEqual(Set(thumbnails.images.keys), Set(0..<6))
    }

    /// Auch sichtbare Aufträge sind begrenzt: neben vier mit niedrigem Vorrang höchstens
    /// vier sichtbare, also acht.
    func testVisibleJobsAreCappedToo() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue()
        let layer = TiledDocumentLayer(queue: queue)
        let thumbnails = ThumbnailStore(queue: queue)
        layer.setDocument(renderer)
        thumbnails.setDocument(renderer)

        await renderer.hold()
        for page in 0..<6 { thumbnails.request(page) }
        await waitFor { await renderer.waitingCount == 4 }
        // Bildschirmskala 2: Vorschau und sechs Kacheln im Bild, mehr als vier sichtbare.
        layer.update(layout: continuous(renderer), displayScale: 2, zoom: 1, visible: visible)
        await waitFor { await renderer.waitingCount == 8 }
        try? await Task.sleep(for: .milliseconds(30))
        let waiting = await renderer.waitingCount
        XCTAssertEqual(waiting, 8)
        XCTAssertEqual(queue.inFlight, 8)
        let priorities = await renderer.priorities
        XCTAssertEqual(priorities, Array(repeating: .thumbnail, count: 4) + Array(repeating: .visible, count: 4))

        await renderer.release()
        await waitUntilIdle(queue)
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, visible))
        let concurrent = await renderer.maxConcurrent
        XCTAssertEqual(concurrent, 8)
    }

    /// Eine Kachel, die mit niedrigem Vorrang wartet und dann ins Bild kommt, bleibt nicht
    /// auf niedrigem Vorrang: Die Warteschlange bricht sie ab und fragt sie als sichtbar neu an.
    func testWaitingPrefetchThatBecomesVisibleIsRaised() async {
        let renderer = FakeRenderer(pages: 10)
        let queue = TileRenderQueue()
        let layer = TiledDocumentLayer(queue: queue)
        layer.setDocument(renderer)
        let layout = continuous(renderer)

        await renderer.hold()
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        // Erst die sichtbaren, dann füllen Aufträge des Vorlaufs (Vorschauen, Kacheln) die
        // übrigen Plätze.
        await waitFor { await renderer.priorities.contains(.thumbnail) }
        let calls = await renderer.calls
        let priorities = await renderer.priorities
        guard
            let (low, _) = zip(calls, priorities).first(where: { $0.1 == .thumbnail }),
            let page = layout.pageFrames[low.page]
        else { return XCTFail("keine Kachel des Vorlaufs wartet") }

        // Das Bild rückt so weit, dass diese Kachel (oder Vorschau ihrer Seite) zu sehen ist.
        let offset = low.scale == 1 ? CGFloat(low.rect.y) : 0
        let further = CGRect(
            x: visible.minX, y: page.minY + offset, width: visible.width, height: visible.height)
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: further)
        await renderer.release()
        await waitUntilIdle(queue)

        let after = await renderer.calls
        let afterPriorities = await renderer.priorities
        let cancelled = await renderer.cancelled
        XCTAssertTrue(cancelled.contains(low), "der wartende Auftrag mit niedrigem Vorrang ist abgebrochen")
        XCTAssertTrue(
            zip(after, afterPriorities).dropFirst(calls.count).contains { $0.0 == low && $0.1 == .visible },
            "und als sichtbar neu angefragt")
        XCTAssertEqual(layer.renderedTiles, wantedKeys(layer, further))
    }
}
