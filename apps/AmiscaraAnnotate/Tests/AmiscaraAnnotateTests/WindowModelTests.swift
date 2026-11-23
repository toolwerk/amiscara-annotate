import Foundation
import XCTest

/// Öffnet jede vorhandene Datei als `FakeRenderer`; fehlt sie oder steht sie in `failing`,
/// scheitert es. `hold()` hält das nächste Öffnen an, bis `release()` kommt.
actor FakeOpener: DocumentOpener {
    private(set) var opened: [String] = []
    private var failing: Set<String> = []
    private var held = false
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var arrived: [CheckedContinuation<Void, Never>] = []

    func fail(_ name: String) { failing.insert(name) }

    func hold() { held = true }

    func release() {
        held = false
        let continuations = waiting
        waiting = []
        for continuation in continuations { continuation.resume() }
    }

    /// Wartet, bis ein angehaltenes Öffnen angekommen ist.
    func waitForHeld() async {
        if !waiting.isEmpty { return }
        await withCheckedContinuation { arrived.append($0) }
    }

    func openDocument(at url: URL) async throws(CoreError) -> any TileRenderer {
        if held {
            await withCheckedContinuation { continuation in
                waiting.append(continuation)
                let ready = arrived
                arrived = []
                for waiter in ready { waiter.resume() }
            }
        }
        opened.append(url.lastPathComponent)
        guard FileManager.default.fileExists(atPath: url.path), !failing.contains(url.lastPathComponent) else {
            throw .notAPDF
        }
        return FakeRenderer(pages: 20)
    }
}

@MainActor
final class WindowModelTests: XCTestCase {
    private var folder: URL!
    private var opener: FakeOpener!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for name in ["a.pdf", "b.pdf", "c.pdf"] { try write(name) }
        opener = FakeOpener()
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func write(_ name: String) throws {
        try Data("%PDF".utf8).write(to: url(name))
    }

    private func url(_ name: String) -> URL { folder.appendingPathComponent(name) }

    private func window(stored: Data? = nil, tab: TabState? = nil) -> WindowModel {
        WindowModel(stored: stored, initialTab: tab, session: .success(opener))
    }

    private func names(_ window: WindowModel) -> [String] {
        window.state.tabs.map { $0.panes.map { $0.file?.name ?? "-" }.joined(separator: "|") }
    }

    /// Wartet, bis `condition` gilt (Wiederherstellen läuft in einem eigenen Task).
    private func eventually(_ condition: () -> Bool, file: StaticString = #filePath, line: UInt = #line) async {
        for _ in 0..<200 {
            if condition() { return }
            try? await Task.sleep(nanoseconds: 5_000_000)
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }

    /// „Öffnen…“ füllt den leeren Tab, dann neue Tabs; eine offene Datei wird nicht noch
    /// einmal geöffnet, ihr Tab kommt nach vorn. Jede Datei bekommt ein Lesezeichen.
    func testOpenPlacesFilesAndFindsOpenOnes() async {
        let window = window()
        await window.open(url("a.pdf"))
        await window.open(url("b.pdf"))
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf"])
        XCTAssertNotNil(window.activeModel?.document)
        XCTAssertFalse(window.state.tabs[0].panes[0].file?.bookmark.isEmpty ?? true)

        await window.open(url("a.pdf"))
        XCTAssertEqual(window.state.activeTab, window.state.tabs[0].id)
        let opened = await opener.opened
        XCTAssertEqual(opened, ["a.pdf", "b.pdf"])
    }

    /// Scheitert das Öffnen, kommt die Meldung, und es entsteht kein Tab.
    func testFailedOpenShowsErrorWithoutTab() async {
        await opener.fail("c.pdf")
        let window = window()
        await window.open(url("a.pdf"))
        await window.open(url("c.pdf"))
        XCTAssertEqual(names(window), ["a.pdf"])
        XCTAssertNotNil(window.openError)
    }

    /// Nach dem Neustart öffnet nur der aktive Tab seine Datei an der gemerkten Seite, die
    /// übrigen beim Anwählen; eine fehlende Datei zeigt den Hinweis und öffnet nach
    /// „Öffnen…“ mit demselben Pfad wieder an ihrer Seite.
    func testRestoreOpensActiveTabFirstAndReopensMissingFile() async throws {
        let first = window()
        await first.open(url("a.pdf"))
        first.activeModel?.currentPage = 7
        await first.open(url("b.pdf"))
        first.activeModel?.currentPage = 3
        let snapshot = first.snapshot
        first.close()

        try FileManager.default.removeItem(at: url("a.pdf"))
        let restored = window(stored: snapshot)
        XCTAssertEqual(names(restored), ["a.pdf", "b.pdf"])
        await eventually { restored.activeModel?.document != nil }
        XCTAssertEqual(restored.activeModel?.currentPage, 3)
        XCTAssertNil(restored.models[restored.state.tabs[0].panes[0].id])

        restored.selectPrevious()
        await eventually { restored.activeModel?.missingFile != nil }
        XCTAssertEqual(restored.activeModel?.missingFile, "a.pdf")
        // Der Zustand behält die Datei für den nächsten Start.
        XCTAssertEqual(WorkspaceState.decode(restored.snapshot).tabs[0].panes[0].file?.name, "a.pdf")

        try write("a.pdf")
        await restored.open(url("a.pdf"))
        XCTAssertEqual(restored.state.tabs.count, 2)
        XCTAssertNotNil(restored.activeModel?.document)
        XCTAssertNil(restored.activeModel?.missingFile)
        XCTAssertEqual(restored.activeModel?.currentPage, 7)
    }

    /// Ein Tab aus einem anderen Fenster öffnet seine Datei; ein gespeicherter Zustand geht vor.
    func testInitialTabAndStoredState() async {
        let source = window()
        await source.open(url("a.pdf"))
        await source.open(url("b.pdf"))
        let tab = source.detachTab(source.state.activeTab)
        XCTAssertEqual(names(source), ["a.pdf"])

        let detached = window(tab: tab)
        XCTAssertEqual(names(detached), ["b.pdf"])
        await eventually { detached.activeModel?.document != nil }

        let stored = window(stored: source.snapshot, tab: tab)
        XCTAssertEqual(names(stored), ["a.pdf"])
    }

    /// Teilen öffnet die Datei in der neuen Hälfte, der Ordner-Knopf ersetzt deren Datei,
    /// Schließen der Hälfte gibt ihr Modell frei.
    func testSplitReplaceAndClosePane() async {
        let window = window()
        await window.open(url("a.pdf"))
        window.split(.sideBySide)
        let second = window.activeTab.panes[1].id
        await eventually { window.models[second]?.document != nil }

        await window.replace(second, with: url("c.pdf"))
        XCTAssertEqual(names(window), ["a.pdf|c.pdf"])
        XCTAssertEqual(window.models[second]?.fileName, "c.pdf")

        window.closePane(second)
        XCTAssertEqual(names(window), ["a.pdf"])
        XCTAssertNil(window.models[second])
        XCTAssertEqual(window.models.count, 1)
    }

    /// Schließt das Fenster, während eine Datei noch öffnet, bleibt kein Dokument offen.
    func testCloseDuringOpenReleasesDocument() async {
        await opener.hold()
        let window = window()
        let opening = Task { await window.open(url("a.pdf")) }
        await opener.waitForHeld()
        window.close()
        await opener.release()
        await opening.value
        XCTAssertTrue(window.models.isEmpty)
        XCTAssertTrue(window.activeTab.isEmpty)
        XCTAssertNil(window.openError)
    }

    /// Nach „Neuer Tab“ übernimmt das nächste Öffnen die Ansicht der Hälfte davor.
    func testNewTabKeepsViewOfPreviousPane() async {
        let window = window()
        await window.open(url("a.pdf"))
        window.activeModel?.setMode(.twoPages)
        window.newTab()
        await window.open(url("b.pdf"))
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf"])
        XCTAssertEqual(window.activeModel?.settings.mode, .twoPages)
    }
}
