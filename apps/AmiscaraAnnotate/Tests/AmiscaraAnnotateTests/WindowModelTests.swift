import Foundation
import XCTest

extension FakeRenderer: OpenedDocument {
    func outline() async throws(CoreError) -> [OutlineItem] { [] }
    func documentLink(page: Int, at point: CGPoint, tolerance: CGFloat) async -> DocumentLink? { nil }
    func documentLinks(page: Int) async -> [PageLinkEntry] { [] }
    /// Ein Treffer liegt als eine Zeile bei y 396 seiner Seite, 10 Punkte je Zeichen breit.
    func textRects(page: Int, start: Int, count: Int) async -> [CGRect] {
        guard pageSizes.indices.contains(page), count > 0 else { return [] }
        return [CGRect(x: 72 + CGFloat(start) * 10, y: 396, width: CGFloat(count) * 10, height: 12)]
    }
}

/// Merkt Passwörter im Speicher statt im Schlüsselbund.
final class MemoryPasswordStore: PasswordStore, @unchecked Sendable {
    private let lock = NSLock()
    private var saved: [String: String] = [:]

    func password(for fingerprint: String) -> String? { lock.withLock { saved[fingerprint] } }
    func save(_ password: String, for fingerprint: String, label: String) {
        lock.withLock { saved[fingerprint] = password }
    }
    func remove(for fingerprint: String) { lock.withLock { saved[fingerprint] = nil } }
}

/// Öffnet jede vorhandene Datei als `FakeRenderer`; fehlt sie oder steht sie in `failing`,
/// scheitert es, eine in `protected` braucht das Passwort „geheim“. `hold()` hält das
/// nächste Öffnen an, bis `release()` kommt.
actor FakeOpener: DocumentOpener {
    private(set) var opened: [String] = []
    private var failing: Set<String> = []
    private var protected: Set<String> = []

    func protect(_ name: String) { protected.insert(name) }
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

    func openDocument(at url: URL, password: String?) async throws(CoreError) -> any OpenedDocument {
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
        if protected.contains(url.lastPathComponent), password != "geheim" { throw .passwordProtected }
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
        WindowModel(stored: stored, initialTab: tab, session: .success(opener), passwordStore: MemoryPasswordStore())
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

    /// „Zuletzt“ bekommt nur, was der Nutzer öffnet: nicht das Wiederherstellen nach dem
    /// Neustart, wohl aber das erneute Öffnen einer fehlenden Datei und „Ersetzen“.
    func testOnOpenedReportsChosenFilesButNotRestoredOnes() async throws {
        var reported: [String] = []
        let first = window()
        first.onOpened = { reported.append($0.lastPathComponent) }
        await first.open(url("a.pdf"))
        await first.open(url("b.pdf"))
        XCTAssertEqual(reported, ["a.pdf", "b.pdf"])
        let snapshot = first.snapshot
        first.close()

        reported = []
        try FileManager.default.removeItem(at: url("a.pdf"))
        let restored = window(stored: snapshot)
        restored.onOpened = { reported.append($0.lastPathComponent) }
        await eventually { restored.activeModel?.document != nil }
        restored.selectPrevious()
        await eventually { restored.activeModel?.missingFile != nil }
        XCTAssertEqual(reported, [])

        try write("a.pdf")
        await restored.open(url("a.pdf"))
        XCTAssertEqual(reported, ["a.pdf"])
        let pane = restored.activeTab.active.id
        await restored.replace(pane, with: url("c.pdf"))
        XCTAssertEqual(reported, ["a.pdf", "c.pdf"])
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

    /// Ein geschütztes PDF bekommt seinen Tab erst nach dem richtigen Passwort; Abbrechen
    /// legt keinen an.
    func testProtectedFileGetsTabAfterPassword() async {
        await opener.protect("b.pdf")
        let window = window()
        await window.open(url("a.pdf"))
        await window.open(url("b.pdf"))
        XCTAssertEqual(names(window), ["a.pdf"])
        XCTAssertEqual(window.passwordModel?.passwordPrompt?.fileName, "b.pdf")

        window.passwordModel?.submitPassword("falsch", remember: false)
        await eventually { window.passwordModel?.passwordPrompt?.wrong == true }
        XCTAssertEqual(names(window), ["a.pdf"])

        window.passwordModel?.submitPassword("geheim", remember: false)
        await eventually { window.state.tabs.count == 2 }
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf"])
        XCTAssertNil(window.passwordModel)
        XCTAssertNotNil(window.activeModel?.document)

        await window.open(url("c.pdf"))
        await opener.protect("c.pdf")
        await window.open(url("a.pdf"))
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf", "c.pdf"])

        let other = self.window()
        await other.open(url("b.pdf"))
        if let prompting = other.passwordModel { other.cancelPassword(prompting) }
        XCTAssertNil(other.passwordModel)
        XCTAssertTrue(other.activeTab.isEmpty)
        XCTAssertTrue(other.models.isEmpty)
    }

    /// PDFs von außen öffnen der Reihe nach, das erste im leeren Tab, keins schließt ein
    /// noch wartendes.
    func testOpenExternalOpensAllInOrder() async {
        let window = window()
        window.openExternal(url("a.pdf"))
        window.openExternal(url("b.pdf"))
        window.openExternal(url("c.pdf"))
        await eventually { window.state.tabs.count == 3 }
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf", "c.pdf"])
        let opened = await opener.opened
        XCTAssertEqual(opened, ["a.pdf", "b.pdf", "c.pdf"])
    }

    /// Ein geschütztes PDF hält die Reihe an, bis sein Passwort eingegeben ist.
    func testOpenExternalWaitsForPassword() async {
        await opener.protect("b.pdf")
        let window = window()
        window.openExternal(url("a.pdf"))
        window.openExternal(url("b.pdf"))
        window.openExternal(url("c.pdf"))
        await eventually { window.passwordModel?.passwordPrompt?.fileName == "b.pdf" }
        XCTAssertEqual(names(window), ["a.pdf"])
        let before = await opener.opened
        XCTAssertFalse(before.contains("c.pdf"))

        window.passwordModel?.submitPassword("geheim", remember: false)
        await eventually { window.state.tabs.count == 3 }
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf", "c.pdf"])
        XCTAssertNil(window.passwordModel)
    }

    /// Bricht der Nutzer die Abfrage ab, geht die Reihe ohne das geschützte PDF weiter.
    func testOpenExternalContinuesAfterCancelledPassword() async {
        await opener.protect("b.pdf")
        let window = window()
        window.openExternal(url("a.pdf"))
        window.openExternal(url("b.pdf"))
        window.openExternal(url("c.pdf"))
        await eventually { window.passwordModel?.passwordPrompt?.fileName == "b.pdf" }
        if let prompting = window.passwordModel { window.cancelPassword(prompting) }
        await eventually { window.state.tabs.count == 2 }
        XCTAssertEqual(names(window), ["a.pdf", "c.pdf"])
        XCTAssertNil(window.passwordModel)
    }

    /// Solange das eingegebene Passwort noch geprüft wird, wartet ein weiteres PDF von
    /// außen, statt das geschützte zu schließen.
    func testOpenExternalWaitsWhilePasswordIsChecked() async {
        await opener.protect("b.pdf")
        let window = window()
        window.openExternal(url("a.pdf"))
        window.openExternal(url("b.pdf"))
        await eventually { window.passwordModel?.passwordPrompt?.fileName == "b.pdf" }

        await opener.hold()
        window.passwordModel?.submitPassword("geheim", remember: false)
        await opener.waitForHeld()
        window.openExternal(url("c.pdf"))
        for _ in 0..<5 { await Task.yield() }
        await opener.release()
        await eventually { window.state.tabs.count == 3 }
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf", "c.pdf"])
    }

    /// Scheitert das Öffnen mit Passwort an etwas anderem, kommt die Meldung, und die
    /// Reihe geht ohne das PDF weiter.
    func testOpenExternalContinuesAfterFailedPasswordOpen() async {
        await opener.protect("b.pdf")
        let window = window()
        window.openExternal(url("a.pdf"))
        window.openExternal(url("b.pdf"))
        window.openExternal(url("c.pdf"))
        await eventually { window.passwordModel?.passwordPrompt?.fileName == "b.pdf" }

        await opener.fail("b.pdf")
        window.passwordModel?.submitPassword("geheim", remember: false)
        await eventually { window.openError != nil }
        XCTAssertNil(window.passwordModel)
        XCTAssertEqual(names(window), ["a.pdf"])

        window.openError = nil
        await eventually { window.state.tabs.count == 2 }
        XCTAssertEqual(names(window), ["a.pdf", "c.pdf"])
    }

    /// Scheitert ein PDF der Reihe, wartet die Reihe, bis der Nutzer die Meldung
    /// bestätigt, und geht dann ohne das PDF weiter.
    func testOpenExternalWaitsForConfirmedError() async {
        await opener.fail("b.pdf")
        let window = window()
        window.openExternal(url("a.pdf"))
        window.openExternal(url("b.pdf"))
        window.openExternal(url("c.pdf"))
        await eventually { window.openError != nil }
        for _ in 0..<5 { await Task.yield() }
        XCTAssertEqual(names(window), ["a.pdf"])
        let before = await opener.opened
        XCTAssertEqual(before, ["a.pdf", "b.pdf"])

        window.openError = nil
        await eventually { window.state.tabs.count == 2 }
        XCTAssertEqual(names(window), ["a.pdf", "c.pdf"])
    }

    /// Ein PDF von außen wartet, bis „Öffnen…“ fertig ist, statt es zu schließen.
    func testOpenExternalWaitsForOpenDialog() async {
        await opener.hold()
        let window = window()
        let opening = Task { await window.open(url("a.pdf")) }
        await opener.waitForHeld()
        window.openExternal(url("b.pdf"))
        for _ in 0..<5 { await Task.yield() }
        await opener.release()
        await opening.value
        await eventually { window.state.tabs.count == 2 }
        XCTAssertEqual(names(window), ["a.pdf", "b.pdf"])
    }

    /// Schließt das Fenster, verfällt die Reihe; danach öffnet nichts mehr.
    func testCloseDropsOpenQueue() async {
        await opener.hold()
        let window = window()
        window.openExternal(url("a.pdf"))
        window.openExternal(url("b.pdf"))
        await opener.waitForHeld()
        window.close()
        await opener.release()
        window.openExternal(url("c.pdf"))
        try? await Task.sleep(nanoseconds: 20_000_000)
        let opened = await opener.opened
        XCTAssertEqual(opened, ["a.pdf"])
        XCTAssertTrue(window.models.isEmpty)
    }

    /// Eine Adresse, die keine Datei ist, öffnet nichts.
    func testOpenExternalIgnoresNonFileURL() async throws {
        let window = window()
        window.openExternal(try XCTUnwrap(URL(string: "https://example.org/x.pdf")))
        await Task.yield()
        try? await Task.sleep(nanoseconds: 20_000_000)
        let opened = await opener.opened
        XCTAssertTrue(opened.isEmpty)
        XCTAssertTrue(window.activeTab.isEmpty)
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

/// Bibliotheken für Links (#45): jede Datei liegt in der Bibliothek `lib`, ihr Store hat die
/// Markierungen von `store`; `target` ist, wohin jeder Link führt.
@MainActor
final class LinkLibraries: MarkupLibraries {
    let store = FakeMarkupStore()
    var target: AnnotationLinkTarget = .unknownLibrary
    private(set) var resolved: [AnnotationLink] = []

    func markupPlace(of url: URL) -> MarkupPlace { .library(id: "lib", path: url.lastPathComponent) }

    func markupStore(for place: MarkupPlace, create: Bool) async throws(MarkupFailure) -> (any MarkupStore)? {
        store
    }

    func markupsChanged() {}

    func resolve(_ link: AnnotationLink) async -> AnnotationLinkTarget {
        resolved.append(link)
        return target
    }
}

@MainActor
final class LinkTests: XCTestCase {
    private var folder: URL!
    private var opener: FakeOpener!
    private var libraries: LinkLibraries!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for name in ["a.pdf", "b.pdf"] { try Data("%PDF".utf8).write(to: folder.appendingPathComponent(name)) }
        opener = FakeOpener()
        libraries = LinkLibraries()
        libraries.store.state = .document
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func window() -> WindowModel {
        WindowModel(
            stored: nil, initialTab: nil, session: .success(opener), passwordStore: MemoryPasswordStore(),
            markupLibraries: libraries)
    }

    private func link(annot: String? = nil, page: Int? = nil) -> AnnotationLink {
        AnnotationLink(lib: "0190a0b0-0000-7000-8000-000000000001", doc: "doc", page: page, annot: annot)
    }

    /// Ein Link öffnet das Dokument, springt an die heutige Stelle der Annotation und lässt
    /// sie aufleuchten, auch wenn die Seite im Link eine andere ist.
    func testALinkOpensTheDocumentAtTheAnnotation() async throws {
        let item = MarkupItem(
            id: "urn:uuid:0190A0B0-0000-7000-8000-00000000000A", type: .highlight, color: "#FFD60A", opacity: 0.4,
            page: 7,
            corners: [
                MarkupCorners(
                    topLeft: CGPoint(x: 72, y: 300), topRight: CGPoint(x: 172, y: 300),
                    bottomLeft: CGPoint(x: 72, y: 312), bottomRight: CGPoint(x: 172, y: 312))
            ], chars: 0..<4, quote: "Wort", note: nil, time: Date(), author: nil, own: true)
        libraries.store.add(item)
        let file = folder.appendingPathComponent("b.pdf")
        libraries.target = .document(file, annot: "0190a0b0-0000-7000-8000-00000000000a", page: 2)
        let window = window()
        await window.open(folder.appendingPathComponent("a.pdf"))
        window.openLink(link(annot: "0190a0b0-0000-7000-8000-00000000000a", page: 2))
        await eventually { window.activeModel?.highlight != nil }
        let model = try XCTUnwrap(window.activeModel)
        XCTAssertEqual(model.filePath, file.standardizedFileURL.path)
        XCTAssertEqual(model.navigation?.action, .follow(CanvasLocation(page: 7, top: 300 - 24)))
        // Entsteht die Kachelansicht erst mit dem Tab, beginnt sie an derselben Stelle.
        XCTAssertEqual(model.start?.page, 7)
        XCTAssertEqual(model.currentPage, 7)
        XCTAssertEqual(model.highlight?.page, 7)
        XCTAssertEqual(model.highlight?.rects, [CGRect(x: 72, y: 300, width: 100, height: 12)])
        XCTAssertEqual(window.state.tabs.count, 2)
        XCTAssertNil(window.linkNotice)

        // Noch einmal: der offene Tab kommt nach vorn, kein dritter.
        await window.open(folder.appendingPathComponent("a.pdf"))
        window.openLink(link(annot: "0190a0b0-0000-7000-8000-00000000000a"))
        await eventually { window.activeModel?.filePath == file.standardizedFileURL.path }
        XCTAssertEqual(window.state.tabs.count, 2)
        XCTAssertEqual(window.activeModel?.filePath, file.standardizedFileURL.path)
    }

    /// Fehlt die Annotation, gilt die Seite aus dem Link; ist sie verwaist, geht dazu die
    /// Liste der Verwaisten auf.
    func testWithoutTheAnnotationThePageOfTheLinkCounts() async throws {
        let file = folder.appendingPathComponent("b.pdf")
        libraries.target = .document(file, annot: "fehlt", page: 5)
        let window = window()
        window.openLink(link(annot: "fehlt", page: 5))
        await eventually { window.activeModel?.navigation != nil }
        let model = try XCTUnwrap(window.activeModel)
        XCTAssertEqual(model.navigation?.action, .follow(CanvasLocation(page: 4, top: nil)))
        XCTAssertEqual(model.start?.page, 4)
        XCTAssertNil(model.highlight)
        XCTAssertFalse(model.markups.showsOrphans)
    }

    /// Was nichts öffnet, erklärt die App, statt einen Fehler zu zeigen.
    func testLinksThatOpenNothingExplainWhy() async {
        let window = window()
        window.openLink(nil)
        await eventually { window.linkNotice != nil }
        XCTAssertEqual(window.linkNotice, .invalid)
        for (target, notice) in [
            (AnnotationLinkTarget.unknownLibrary, LinkNotice.unknownLibrary), (.missingDocument("Studium"), .missingDocument("Studium")),
            (.unreachable("Studium"), .unreachable("Studium")), (.single, .single),
            (.downloading("Studium"), .downloading("Studium")), (.failed("x"), .failed("x")),
        ] {
            window.linkNotice = nil
            libraries.target = target
            window.openLink(link())
            await eventually { window.linkNotice != nil }
            XCTAssertEqual(window.linkNotice, notice)
            XCTAssertNil(window.openError)
        }
        XCTAssertTrue(LinkNotice.unknownLibrary.message.contains("Bibliothek hinzufügen"))
        XCTAssertEqual(window.state.tabs.first?.panes.first?.file, nil)
    }

    /// Eine verwaiste Annotation: die Seite aus dem Link und die Liste der Verwaisten.
    func testAnOrphanOpensItsListAtThePageOfTheLink() async throws {
        libraries.store.reanchorResult = ReanchorSummary(
            total: 1, found: 0, anchored: 0,
            orphans: [
                OrphanItem(
                    id: "urn:uuid:0190a0b0-0000-7000-8000-00000000000b", type: .highlight, color: "#FFD60A",
                    quote: "weg", page: 2, note: false, reason: .notFound, suggestion: nil)
            ], newVersion: true, pagesNow: 20)
        let file = folder.appendingPathComponent("b.pdf")
        libraries.target = .document(file, annot: "0190a0b0-0000-7000-8000-00000000000b", page: 6)
        let window = window()
        window.openLink(link(annot: "0190a0b0-0000-7000-8000-00000000000b", page: 6))
        await eventually { window.activeModel?.markups.showsOrphans == true }
        let model = try XCTUnwrap(window.activeModel)
        XCTAssertEqual(model.navigation?.action, .follow(CanvasLocation(page: 5, top: nil)))
        XCTAssertNil(model.highlight)
    }

    /// Lädt die Hälfte ihre Markierungen noch, wartet der Link darauf, statt gleich auf die
    /// Seite aus dem Link zu springen.
    func testALinkWaitsForTheMarkupsToLoad() async throws {
        let item = MarkupItem(
            id: "a1", type: .underline, color: "#FFD60A", opacity: 1, page: 9,
            corners: [
                MarkupCorners(
                    topLeft: CGPoint(x: 72, y: 100), topRight: CGPoint(x: 172, y: 100),
                    bottomLeft: CGPoint(x: 72, y: 112), bottomRight: CGPoint(x: 172, y: 112))
            ], chars: 0..<4, quote: "Wort", note: nil, time: Date(), author: nil, own: true)
        libraries.store.add(item)
        libraries.store.holdMarkups()
        let file = folder.appendingPathComponent("b.pdf")
        libraries.target = .document(file, annot: "a1", page: 1)
        let window = window()
        window.openLink(link(annot: "a1", page: 1))
        await eventually { libraries.store.markupsWaitingCount == 1 }
        XCTAssertNil(window.activeModel?.navigation, "noch kein Sprung")
        libraries.store.releaseMarkups()
        await eventually { window.activeModel?.highlight != nil }
        XCTAssertEqual(window.activeModel?.navigation?.action, .follow(CanvasLocation(page: 9, top: 100 - 24)))
    }

    /// Kaltstart: Der wiederhergestellte Tab zeigt die Datei des Links noch nicht; der Link
    /// wartet auf ihn und springt dann.
    func testALinkWaitsForTheTabThatRestoresItsFile() async throws {
        let file = folder.appendingPathComponent("b.pdf")
        let first = window()
        await first.open(file)
        let snapshot = first.snapshot
        first.close()
        await opener.hold()
        libraries.target = .document(file, annot: nil, page: 8)
        let restored = WindowModel(
            stored: snapshot, initialTab: nil, session: .success(opener), passwordStore: MemoryPasswordStore(),
            markupLibraries: libraries)
        restored.openLink(link(page: 8))
        await opener.waitForHeld()
        // Der Link ist gefolgt, aber die Datei ist noch nicht offen: kein Sprung, kein Abbruch.
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertFalse(libraries.resolved.isEmpty)
        XCTAssertNil(restored.activeModel?.navigation)
        await opener.release()
        await eventually { restored.activeModel?.navigation != nil }
        XCTAssertEqual(restored.activeModel?.navigation?.action, .follow(CanvasLocation(page: 7, top: nil)))
        XCTAssertEqual(restored.state.tabs.count, 1)
    }

    /// Solange die Erklärung zu einem Link steht, wartet die Reihe; erst nach „OK“ öffnet
    /// das nächste PDF von außen.
    func testANoticeHoldsTheQueueUntilItIsDismissed() async {
        libraries.target = .unknownLibrary
        let window = window()
        window.openLink(link())
        window.openExternal(folder.appendingPathComponent("a.pdf"))
        await eventually { window.linkNotice != nil }
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertNil(window.activeModel?.document, "das PDF wartet")
        window.linkNotice = nil
        await eventually { window.activeModel?.document != nil }
        XCTAssertEqual(window.activeModel?.filePath, folder.appendingPathComponent("a.pdf").standardizedFileURL.path)
    }

    /// Fragt das PDF des Links nach seinem Passwort, endet das Warten sofort und ohne Sprung,
    /// auch wenn das Passwort gleich danach kommt.
    func testAPasswordPromptEndsTheLinkWithoutAJump() async throws {
        await opener.protect("b.pdf")
        let file = folder.appendingPathComponent("b.pdf")
        libraries.target = .document(file, annot: nil, page: 9)
        let window = window()
        window.openLink(link(page: 9))
        await eventually { window.passwordModel != nil }
        let started = ContinuousClock.now
        window.passwordModel?.submitPassword("geheim", remember: false)
        await eventually { window.activeModel?.document != nil }
        try? await Task.sleep(for: .milliseconds(200))
        XCTAssertNil(window.activeModel?.navigation, "kein Sprung nach dem Passwort")
        XCTAssertLessThan(ContinuousClock.now - started, WindowModel.linkRestoreWait)
    }

    /// Ein Link wartet in der Reihe, solange ein geschütztes PDF von außen auf sein Passwort
    /// wartet, statt dessen Abfrage zu verdrängen.
    func testALinkWaitsBehindAPasswordPrompt() async {
        await opener.protect("a.pdf")
        let file = folder.appendingPathComponent("b.pdf")
        libraries.target = .document(file, annot: nil, page: 3)
        let window = window()
        window.openExternal(folder.appendingPathComponent("a.pdf"))
        await eventually { window.passwordModel != nil }
        window.openLink(link(page: 3))
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertNotNil(window.passwordModel, "die Abfrage bleibt")
        XCTAssertTrue(libraries.resolved.isEmpty)
        window.passwordModel?.submitPassword("geheim", remember: false)
        await eventually { window.activeModel?.filePath == file.standardizedFileURL.path }
        XCTAssertEqual(window.state.tabs.count, 2)
    }

    private func eventually(_ condition: () -> Bool, file: StaticString = #filePath, line: UInt = #line) async {
        for _ in 0..<400 {
            if condition() { return }
            try? await Task.sleep(nanoseconds: 5_000_000)
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }
}
