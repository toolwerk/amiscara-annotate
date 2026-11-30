import CoreGraphics
import XCTest

@MainActor
final class ThumbnailStoreTests: XCTestCase {
    /// Skala einer Miniatur der Seite 612 x 792: die lange Kante hat 256 Pixel.
    private let scale = Double(
        TileLayout.previewScale(pageSize: CGSize(width: 612, height: 792), longEdge: ThumbnailStore.longEdge))

    /// Eine Warteschlange mit einem Auftrag zur Zeit, damit die Reihenfolge der Aufrufe
    /// feststeht; mehrere zugleich prüft `TileRenderQueueTests`.
    private func store(_ renderer: FakeRenderer) -> (ThumbnailStore, TileRenderQueue) {
        let queue = TileRenderQueue(maxInFlight: 1)
        let store = ThumbnailStore(queue: queue)
        store.setDocument(renderer)
        return (store, queue)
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

    /// Die zuletzt angefragte Seite zuerst, je eine ganze Seite mit 256 Pixeln langer
    /// Kante; eine freigegebene Seite wird nicht gerendert.
    func testMostRecentRequestFirst() async {
        let renderer = FakeRenderer(pages: 10)
        let (store, queue) = store(renderer)
        for page in [1, 2, 3, 4] { store.request(page) }
        store.release(4)
        await waitUntilIdle(queue)

        let calls = await renderer.calls
        XCTAssertEqual(calls.map(\.page), [3, 2, 1])
        XCTAssertTrue(calls.allSatisfy { $0.scale == scale })
        XCTAssertEqual(calls.first?.rect, TilePixelRect(x: 0, y: 0, width: 198, height: 256))
        XCTAssertEqual(Set(store.images.keys), [1, 2, 3])
    }

    /// Über der Grenze geht die am längsten nicht gebrauchte Miniatur; eine Seite mit Bild
    /// wird nicht noch einmal gerendert.
    func testLimitDropsOldest() async {
        let renderer = FakeRenderer(pages: 10)
        let (store, queue) = store(renderer)
        store.limit = 2
        for page in [0, 1] {
            store.request(page)
            await waitUntilIdle(queue)
            store.release(page)
        }
        // Seite 0 wieder gebraucht: sie ist jetzt die jüngste.
        store.request(0)
        store.release(0)
        store.request(2)
        await waitUntilIdle(queue)
        XCTAssertEqual(Set(store.images.keys), [0, 2])
        let calls = await renderer.calls
        XCTAssertEqual(calls.map(\.page), [0, 1, 2])
    }

    /// Ein Ergebnis des alten Dokuments wird verworfen, das neue rendert selbst.
    func testNewDocumentDiscardsOldResult() async {
        let first = FakeRenderer(pages: 3)
        let (store, queue) = store(first)
        await first.hold()
        store.request(0)
        await waitFor { await first.waitingCount == 1 }

        let second = FakeRenderer(pages: 3)
        store.setDocument(second)
        await first.release()
        await waitUntilIdle(queue)
        XCTAssertTrue(store.images.isEmpty)

        // Die alte Zelle verschwindet erst nach der Anfrage der neuen: das zählt nicht.
        store.request(0, of: second)
        store.release(0, of: first)
        store.request(1, of: first)
        await waitUntilIdle(queue)
        XCTAssertEqual(Set(store.images.keys), [0])
        let calls = await second.calls
        XCTAssertEqual(calls.map(\.page), [0])
    }

    /// Eine gescheiterte Miniatur bleibt Platzhalter und wird nicht noch einmal versucht;
    /// ein neuer Stil versucht es wieder und rendert alle angefragten neu.
    func testFailureKeepsPlaceholderUntilNewStyle() async {
        let renderer = FakeRenderer(pages: 3)
        let (store, queue) = store(renderer)
        await renderer.fail(
            FakeRenderer.Call(page: 0, rect: TilePixelRect(x: 0, y: 0, width: 198, height: 256), scale: scale))
        store.request(0)
        store.request(1)
        await waitUntilIdle(queue)
        XCTAssertEqual(Set(store.images.keys), [1])
        XCTAssertEqual(store.failed, [0])

        store.request(0)
        await waitUntilIdle(queue)
        var calls = await renderer.calls
        XCTAssertEqual(calls.map(\.page), [1, 0])

        store.setStyle(.night)
        XCTAssertTrue(store.images.isEmpty)
        await waitUntilIdle(queue)
        XCTAssertEqual(Set(store.images.keys), [0, 1])
        calls = await renderer.calls
        XCTAssertEqual(calls.suffix(2).map(\.style), [.night, .night])
    }
}
