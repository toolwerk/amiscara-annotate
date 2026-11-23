import Foundation
import XCTest

final class WorkspaceStateTests: XCTestCase {
    private func file(_ name: String, bookmark: Data = Data([1])) -> FileRef {
        FileRef(bookmark: bookmark, name: name, path: "/Bibliothek/\(name)")
    }

    /// Ein Fenster mit je einem Tab für `names`, der letzte ist aktiv.
    private func state(_ names: String...) -> WorkspaceState {
        var state = WorkspaceState()
        for name in names { _ = state.open(file(name)) }
        return state
    }

    private func names(_ state: WorkspaceState) -> [String] {
        state.tabs.map { $0.panes.map { $0.file?.name ?? "-" }.joined(separator: "|") }
    }

    private func activeName(_ state: WorkspaceState) -> String? {
        state.active.active.file?.name
    }

    // MARK: Tabs

    /// Ein neues Fenster hat genau einen leeren Tab.
    func testNewWindowHasOneEmptyTab() {
        let state = WorkspaceState()
        XCTAssertEqual(state.tabs.count, 1)
        XCTAssertTrue(state.active.isEmpty)
    }

    /// „Öffnen…“ füllt den leeren aktiven Tab, sonst kommt ein neuer rechts vom aktiven;
    /// eine schon offene Datei holt ihren Tab und ihre Hälfte nach vorn.
    func testOpenFillsEmptyTabThenAddsRightOfActiveAndFindsOpenFile() {
        var state = WorkspaceState()
        let first = state.open(file("a.pdf"), page: 4)
        XCTAssertFalse(first.existing)
        XCTAssertEqual(state.tabs.count, 1)
        XCTAssertEqual(state.active.panes[0].page, 4)

        _ = state.open(file("b.pdf"))
        state.select(state.tabs[0].id)
        _ = state.open(file("c.pdf"))
        XCTAssertEqual(names(state), ["a.pdf", "c.pdf", "b.pdf"])
        XCTAssertEqual(activeName(state), "c.pdf")

        let again = state.open(file("b.pdf"))
        XCTAssertTrue(again.existing)
        XCTAssertEqual(state.tabs.count, 3)
        XCTAssertEqual(state.activeTab, state.tabs[2].id)
        XCTAssertEqual(again.pane, state.tabs[2].panes[0].id)

        // Auch die zweite Hälfte eines geteilten Tabs zählt, sie wird die aktive.
        state.select(state.tabs[0].id)
        let copy = state.split(.sideBySide)
        state.update(copy?.id ?? UUID()) { $0.file = self.file("d.pdf") }
        state.activate(state.tabs[0].panes[0].id)
        state.select(state.tabs[1].id)
        let split = state.open(file("d.pdf"))
        XCTAssertTrue(split.existing)
        XCTAssertEqual(state.activeTab, state.tabs[0].id)
        XCTAssertEqual(state.active.activePane, 1)
    }

    /// Ein neuer Tab ist leer und steht rechts vom aktiven.
    func testNewTabIsEmptyRightOfActive() {
        var state = state("a.pdf", "b.pdf")
        state.select(state.tabs[0].id)
        let tab = state.newTab()
        XCTAssertEqual(state.tabs.map(\.id).firstIndex(of: tab), 1)
        XCTAssertEqual(state.activeTab, tab)
        XCTAssertTrue(state.active.isEmpty)
    }

    /// Schließen des aktiven Tabs aktiviert den rechten Nachbarn, am Ende den linken; ein
    /// anderer Tab ändert den aktiven nicht; der letzte hinterlässt einen leeren Tab.
    func testCloseTabActivatesNeighborAndLastLeavesEmptyTab() {
        var state = state("a.pdf", "b.pdf", "c.pdf")
        state.select(state.tabs[1].id)
        XCTAssertEqual(state.closeTab(state.activeTab), .closed)
        XCTAssertEqual(activeName(state), "c.pdf")
        XCTAssertEqual(state.closeTab(state.activeTab), .closed)
        XCTAssertEqual(activeName(state), "a.pdf")

        state = self.state("a.pdf", "b.pdf")
        state.select(state.tabs[0].id)
        state.closeTab(state.tabs[1].id)
        XCTAssertEqual(activeName(state), "a.pdf")

        XCTAssertEqual(state.closeTab(state.activeTab), .lastTabClosed)
        XCTAssertEqual(state.tabs.count, 1)
        XCTAssertTrue(state.active.isEmpty)
        // Ein unbekannter Tab ändert nichts.
        XCTAssertEqual(state.closeTab(UUID()), .closed)
        XCTAssertEqual(state.tabs.count, 1)
    }

    /// Verschieben, nächster und voriger Tab mit Umlauf.
    func testMoveAndSelectNextPreviousWrapAround() {
        var state = state("a.pdf", "b.pdf", "c.pdf")
        state.moveTab(from: 0, to: 2)
        XCTAssertEqual(names(state), ["b.pdf", "c.pdf", "a.pdf"])
        state.moveTab(from: 2, to: 0)
        XCTAssertEqual(names(state), ["a.pdf", "b.pdf", "c.pdf"])
        state.moveTab(from: 7, to: 0)
        XCTAssertEqual(names(state), ["a.pdf", "b.pdf", "c.pdf"])

        XCTAssertEqual(activeName(state), "c.pdf")
        state.selectNext()
        XCTAssertEqual(activeName(state), "a.pdf")
        state.selectPrevious()
        XCTAssertEqual(activeName(state), "c.pdf")
        state.selectPrevious()
        XCTAssertEqual(activeName(state), "b.pdf")
    }

    /// Lösen geht erst ab zwei Tabs und aktiviert wie das Schließen den Nachbarn.
    func testDetachNeedsTwoTabs() {
        var state = state("a.pdf")
        XCTAssertNil(state.detachTab(state.activeTab))
        XCTAssertEqual(state.tabs.count, 1)

        state = self.state("a.pdf", "b.pdf")
        let detached = state.detachTab(state.activeTab)
        XCTAssertEqual(detached?.panes[0].file?.name, "b.pdf")
        XCTAssertEqual(names(state), ["a.pdf"])
        XCTAssertEqual(activeName(state), "a.pdf")
    }

    // MARK: Hälften

    /// Teilen kopiert Datei, Seite und Ansicht in eine neue, aktive Hälfte; leer passiert
    /// nichts; geteilt wechselt nur die Achse.
    func testSplitCopiesPaneAndChangesOnlyAxisWhenSplit() {
        var empty = WorkspaceState()
        XCTAssertNil(empty.split(.sideBySide))
        XCTAssertFalse(empty.active.isSplit)

        var state = WorkspaceState()
        let settings = ViewSettings(mode: .twoPages, coverAlone: false, zoom: .free(1.5))
        _ = state.open(file("a.pdf"), page: 7, settings: settings)
        let copy = state.split(.stacked)
        XCTAssertEqual(state.active.panes.count, 2)
        XCTAssertEqual(state.active.axis, .stacked)
        XCTAssertEqual(state.active.activePane, 1)
        XCTAssertEqual(copy?.file, state.active.panes[0].file)
        XCTAssertEqual(copy?.page, 7)
        XCTAssertEqual(copy?.settings, settings)
        XCTAssertNotEqual(copy?.id, state.active.panes[0].id)

        let panes = state.active.panes
        XCTAssertNil(state.split(.sideBySide))
        XCTAssertEqual(state.active.axis, .sideBySide)
        XCTAssertEqual(state.active.panes, panes)
    }

    /// Teilung aufheben behält die aktive Hälfte, eine Hälfte schließen die andere.
    func testUnsplitKeepsActiveAndClosePaneKeepsOther() {
        var state = state("a.pdf")
        let copy = state.split(.sideBySide)
        state.update(copy?.id ?? UUID()) { $0.file = self.file("b.pdf") }
        state.unsplit()
        XCTAssertEqual(names(state), ["b.pdf"])

        _ = state.split(.sideBySide)
        let second = state.active.panes[1].id
        state.update(second) { $0.file = self.file("c.pdf") }
        state.closePane(second)
        XCTAssertEqual(names(state), ["b.pdf"])
        XCTAssertEqual(state.active.activePane, 0)
        // Ungeteilt schließt keine Hälfte.
        state.closePane(state.active.panes[0].id)
        XCTAssertEqual(names(state), ["b.pdf"])
    }

    /// Eine Hälfte anwählen aktiviert auch ihren Tab; der Anteil bleibt in 0,2 bis 0,8.
    func testActivatePaneSelectsTabAndFractionIsClamped() {
        var state = state("a.pdf", "b.pdf")
        state.select(state.tabs[0].id)
        _ = state.split(.sideBySide)
        let first = state.tabs[0].panes[0].id
        state.select(state.tabs[1].id)
        state.activate(first)
        XCTAssertEqual(state.activeTab, state.tabs[0].id)
        XCTAssertEqual(state.active.activePane, 0)

        state.setFraction(0.05)
        XCTAssertEqual(state.active.fraction, 0.2)
        state.setFraction(0.95)
        XCTAssertEqual(state.active.fraction, 0.8)
        state.setFraction(.nan)
        XCTAssertEqual(state.active.fraction, 0.5)
    }

    // MARK: Speichern

    /// Kodieren und Dekodieren ergibt denselben Zustand, samt Hälften, Achse, Anteil,
    /// Seiten und Ansichten.
    func testRoundTrip() {
        var state = state("a.pdf", "b.pdf")
        _ = state.split(.stacked)
        state.setFraction(0.3)
        state.update(state.active.panes[1].id) {
            $0.page = 12
            $0.settings = ViewSettings(mode: .singlePage, zoom: .free(2.5))
        }
        XCTAssertEqual(WorkspaceState.decode(state.encoded()), state)
    }

    /// Ohne Daten, mit kaputten Daten und mit einer anderen Version: ein leerer Tab.
    func testBrokenDataGivesEmptyWindow() throws {
        for data in [nil, Data(), Data("kein JSON".utf8), Data("{\"tabs\":[]}".utf8)] {
            let decoded = WorkspaceState.decode(data)
            XCTAssertEqual(decoded.tabs.count, 1)
            XCTAssertTrue(decoded.active.isEmpty)
        }
        var json = try XCTUnwrap(
            JSONSerialization.jsonObject(with: state("a.pdf").encoded()) as? [String: Any])
        json["version"] = 2
        let decoded = WorkspaceState.decode(try JSONSerialization.data(withJSONObject: json))
        XCTAssertTrue(decoded.active.isEmpty)
    }

    /// Unbekannter aktiver Tab wird der erste, über zwei Hälften gekürzt, aktive Hälfte,
    /// Anteil und Seite begrenzt, ein Tab ohne Hälfte wird leer.
    func testDecodeNormalizes() throws {
        let pane = { (name: String) in PaneState(file: self.file(name), page: -3) }
        let wide = TabState(
            panes: [pane("a.pdf"), pane("b.pdf"), pane("c.pdf")], axis: .stacked, fraction: 3,
            activePane: 5)
        let bare = TabState(panes: [])
        var json = try XCTUnwrap(
            JSONSerialization.jsonObject(with: JSONEncoder().encode(WorkspaceState(tab: wide))) as? [String: Any])
        json["tabs"] = try [wide, bare].map { try JSONSerialization.jsonObject(with: JSONEncoder().encode($0)) }
        json["activeTab"] = UUID().uuidString

        let state = WorkspaceState.decode(try JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(state.tabs.count, 2)
        XCTAssertEqual(state.activeTab, state.tabs[0].id)
        XCTAssertEqual(names(state), ["a.pdf|b.pdf", "-"])
        XCTAssertEqual(state.tabs[0].activePane, 1)
        XCTAssertEqual(state.tabs[0].fraction, 0.8)
        XCTAssertEqual(state.tabs[0].panes.map(\.page), [0, 0])
    }

    /// Eine Hälfte ohne Lesezeichen wird nicht gespeichert; die aktive bleibt, wenn es
    /// sie noch gibt, ein Tab ohne Hälfte wird leer.
    func testPanesWithoutBookmarkAreNotStored() {
        var state = state("a.pdf")
        _ = state.split(.sideBySide)
        state.update(state.active.panes[0].id) { $0.file = self.file("ohne.pdf", bookmark: Data()) }
        _ = state.open(file("leer.pdf", bookmark: Data()))

        let stored = WorkspaceState.decode(state.encoded())
        XCTAssertEqual(names(stored), ["a.pdf", "-"])
        XCTAssertEqual(stored.tabs[0].activePane, 0)
        XCTAssertEqual(stored.tabs[0].panes[0].id, state.tabs[0].panes[1].id)
    }
}
