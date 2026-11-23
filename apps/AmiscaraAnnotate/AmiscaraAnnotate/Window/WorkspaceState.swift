// Tabs und Hälften eines Fensters, ohne AppKit und UIKit, damit die Tests die Regeln
// ohne App prüfen können (docs/app.md, Abschnitt „Tabs und Fenster“).
import Foundation

/// Eine Datei, wie sie über den Neustart gemerkt wird.
struct FileRef: Codable, Hashable, Sendable {
    /// Lesezeichen der Datei; leer, wenn es sich nicht anlegen ließ. Dann wird die
    /// Hälfte nicht gespeichert (`storable`).
    var bookmark: Data
    /// Dateiname für Tab, Kopf und Hinweis, auch wenn die Datei fehlt.
    var name: String
    /// Pfad beim letzten Öffnen; an ihm erkennt „Öffnen…“ eine schon offene Datei.
    var path: String
}

/// Eine Hälfte eines Tabs: ein Dokument oder leer.
struct PaneState: Codable, Hashable, Sendable, Identifiable {
    var id = UUID()
    var file: FileRef?
    /// Aktuelle Seite, Index ab 0.
    var page = 0
    var settings = ViewSettings()
}

/// Wie die beiden Hälften eines geteilten Tabs stehen.
enum SplitAxis: String, Codable, Sendable {
    case sideBySide
    case stacked
}

/// Ein Tab: eine Hälfte oder zwei nebeneinander bzw. untereinander.
struct TabState: Codable, Hashable, Sendable, Identifiable {
    static let fractionRange: ClosedRange<Double> = 0.2...0.8

    var id = UUID()
    /// Eine oder zwei Hälften.
    var panes: [PaneState] = [PaneState()]
    var axis: SplitAxis = .sideBySide
    /// Anteil der ersten Hälfte, 0,2 bis 0,8.
    var fraction = 0.5
    /// Index der aktiven Hälfte in `panes`.
    var activePane = 0

    var isSplit: Bool { panes.count > 1 }

    /// Eine Hälfte ohne Datei.
    var isEmpty: Bool { panes.count == 1 && panes[0].file == nil }

    var active: PaneState { panes[min(max(activePane, 0), panes.count - 1)] }

    /// Grenzen einhalten: eine oder zwei Hälften, aktive Hälfte und Anteil im Bereich.
    mutating func normalize() {
        if panes.isEmpty { panes = [PaneState()] }
        if panes.count > 2 { panes = Array(panes.prefix(2)) }
        for index in panes.indices where panes[index].page < 0 { panes[index].page = 0 }
        activePane = min(max(activePane, 0), panes.count - 1)
        let range = Self.fractionRange
        fraction = fraction.isFinite ? min(max(fraction, range.lowerBound), range.upperBound) : 0.5
    }
}

/// Alle Tabs eines Fensters; gespeichert wird er per `SceneStorage` (`encoded()`).
struct WorkspaceState: Codable, Equatable, Sendable {
    static let currentVersion = 1

    var version = Self.currentVersion
    /// Nie leer; ein leerer Tab ist eine Hälfte ohne Datei.
    private(set) var tabs: [TabState]
    private(set) var activeTab: UUID

    /// Wo eine Datei nach „Öffnen…“ steht.
    struct OpenResult: Equatable {
        var tab: UUID
        var pane: UUID
        /// Die Datei war im Fenster schon offen, ihr Tab und ihre Hälfte sind jetzt vorn.
        var existing: Bool
    }

    enum CloseResult: Equatable {
        case closed
        /// Der letzte Tab ist zu; ein leerer steht an seiner Stelle.
        case lastTabClosed
    }

    /// Ein Fenster mit einem leeren Tab oder mit `tab`.
    init(tab: TabState = TabState()) {
        var tab = tab
        tab.normalize()
        tabs = [tab]
        activeTab = tab.id
    }

    var activeIndex: Int { tabs.firstIndex { $0.id == activeTab } ?? 0 }

    var active: TabState { tabs[activeIndex] }

    // MARK: Tabs

    mutating func select(_ tab: UUID) {
        guard tabs.contains(where: { $0.id == tab }) else { return }
        activeTab = tab
    }

    /// Nächster Tab, nach dem letzten wieder der erste.
    mutating func selectNext() {
        activeTab = tabs[(activeIndex + 1) % tabs.count].id
    }

    /// Voriger Tab, vor dem ersten der letzte.
    mutating func selectPrevious() {
        activeTab = tabs[(activeIndex + tabs.count - 1) % tabs.count].id
    }

    /// Neuer leerer Tab rechts vom aktiven, er wird der aktive.
    @discardableResult
    mutating func newTab() -> UUID {
        insert(TabState())
    }

    /// Öffnet `file`: steht die Datei schon in einer Hälfte des Fensters, kommen deren
    /// Tab und Hälfte nach vorn; sonst füllt sie den aktiven Tab, wenn er leer ist, und
    /// sonst einen neuen Tab rechts vom aktiven.
    mutating func open(_ file: FileRef, page: Int = 0, settings: ViewSettings = ViewSettings()) -> OpenResult {
        if let (tabIndex, paneIndex) = location(ofPath: file.path) {
            tabs[tabIndex].activePane = paneIndex
            activeTab = tabs[tabIndex].id
            return OpenResult(tab: activeTab, pane: tabs[tabIndex].panes[paneIndex].id, existing: true)
        }
        let pane = PaneState(file: file, page: max(page, 0), settings: settings)
        if active.isEmpty {
            let index = activeIndex
            tabs[index].panes[0].file = pane.file
            tabs[index].panes[0].page = pane.page
            tabs[index].panes[0].settings = pane.settings
            return OpenResult(tab: activeTab, pane: tabs[index].panes[0].id, existing: false)
        }
        let tab = insert(TabState(panes: [pane]))
        return OpenResult(tab: tab, pane: pane.id, existing: false)
    }

    /// Schließt `tab`. War er der aktive, wird es sein rechter Nachbar, sonst der linke.
    @discardableResult
    mutating func closeTab(_ tab: UUID) -> CloseResult {
        guard let index = tabs.firstIndex(where: { $0.id == tab }) else { return .closed }
        guard tabs.count > 1 else {
            let empty = TabState()
            tabs = [empty]
            activeTab = empty.id
            return .lastTabClosed
        }
        remove(at: index)
        return .closed
    }

    /// Verschiebt den Tab an `source` nach `destination` (Index nach dem Verschieben).
    mutating func moveTab(from source: Int, to destination: Int) {
        guard tabs.indices.contains(source) else { return }
        let tab = tabs.remove(at: source)
        tabs.insert(tab, at: min(max(destination, 0), tabs.count))
    }

    /// Nimmt `tab` aus dem Fenster, um es in einem neuen zu zeigen; nur ab zwei Tabs.
    mutating func detachTab(_ tab: UUID) -> TabState? {
        guard tabs.count > 1, let index = tabs.firstIndex(where: { $0.id == tab }) else { return nil }
        return remove(at: index)
    }

    // MARK: Hälften

    /// Teilt den aktiven Tab: ungeteilt mit Datei kommt eine zweite, aktive Hälfte mit
    /// derselben Datei, Seite und Ansicht dazu; leer bleibt er; geteilt ändert sich nur
    /// die Achse. Liefert die neue Hälfte.
    @discardableResult
    mutating func split(_ axis: SplitAxis) -> PaneState? {
        let index = activeIndex
        if tabs[index].isSplit {
            tabs[index].axis = axis
            return nil
        }
        guard tabs[index].panes[0].file != nil else { return nil }
        var copy = tabs[index].panes[0]
        copy.id = UUID()
        tabs[index].panes.append(copy)
        tabs[index].axis = axis
        tabs[index].activePane = 1
        return copy
    }

    /// Hebt die Teilung des aktiven Tabs auf, die aktive Hälfte bleibt.
    mutating func unsplit() {
        let index = activeIndex
        guard tabs[index].isSplit else { return }
        tabs[index].panes = [tabs[index].active]
        tabs[index].activePane = 0
    }

    /// Schließt eine Hälfte eines geteilten Tabs, die andere bleibt.
    mutating func closePane(_ pane: UUID) {
        guard let (tabIndex, paneIndex) = location(ofPane: pane), tabs[tabIndex].isSplit else { return }
        tabs[tabIndex].panes.remove(at: paneIndex)
        tabs[tabIndex].activePane = 0
    }

    /// Macht `pane` zur aktiven Hälfte und ihren Tab zum aktiven.
    mutating func activate(_ pane: UUID) {
        guard let (tabIndex, paneIndex) = location(ofPane: pane) else { return }
        tabs[tabIndex].activePane = paneIndex
        activeTab = tabs[tabIndex].id
    }

    /// Anteil der ersten Hälfte im aktiven Tab, begrenzt auf 0,2 bis 0,8.
    mutating func setFraction(_ fraction: Double) {
        let index = activeIndex
        tabs[index].fraction = fraction
        tabs[index].normalize()
    }

    /// Ändert eine Hälfte, wo immer sie steht.
    mutating func update(_ pane: UUID, _ change: (inout PaneState) -> Void) {
        guard let (tabIndex, paneIndex) = location(ofPane: pane) else { return }
        let id = tabs[tabIndex].panes[paneIndex].id
        change(&tabs[tabIndex].panes[paneIndex])
        tabs[tabIndex].panes[paneIndex].id = id
        tabs[tabIndex].normalize()
    }

    var allPanes: [PaneState] { tabs.flatMap(\.panes) }

    // MARK: Speichern

    /// Ohne Hälften, deren Datei kein Lesezeichen hat; ein Tab ohne Hälfte wird leer.
    var storable: WorkspaceState {
        var state = self
        for index in state.tabs.indices {
            let activeID = state.tabs[index].active.id
            let panes = state.tabs[index].panes.filter { $0.file.map { !$0.bookmark.isEmpty } ?? true }
            guard panes.count != state.tabs[index].panes.count else { continue }
            state.tabs[index].panes = panes.isEmpty ? [PaneState()] : panes
            state.tabs[index].activePane = state.tabs[index].panes.firstIndex { $0.id == activeID } ?? 0
        }
        return state
    }

    func encoded() -> Data {
        // Nur Werte aus der App, das Kodieren scheitert nicht; sonst gilt ein leeres Fenster.
        (try? JSONEncoder().encode(storable)) ?? Data()
    }

    /// Zustand aus `SceneStorage`: ohne Daten, mit kaputten oder mit einer anderen
    /// Version ein leerer Tab, sonst in den Grenzen (unbekannter aktiver Tab wird der
    /// erste, höchstens zwei Hälften, aktive Hälfte und Anteil begrenzt).
    static func decode(_ data: Data?) -> WorkspaceState {
        guard let data, var state = try? JSONDecoder().decode(WorkspaceState.self, from: data),
            state.version == currentVersion
        else { return WorkspaceState() }
        if state.tabs.isEmpty { state.tabs = [TabState()] }
        for index in state.tabs.indices { state.tabs[index].normalize() }
        if !state.tabs.contains(where: { $0.id == state.activeTab }) { state.activeTab = state.tabs[0].id }
        return state
    }

    // MARK: Hilfen

    private func location(ofPath path: String) -> (Int, Int)? {
        for (tabIndex, tab) in tabs.enumerated() {
            if let paneIndex = tab.panes.firstIndex(where: { $0.file?.path == path }) {
                return (tabIndex, paneIndex)
            }
        }
        return nil
    }

    private func location(ofPane pane: UUID) -> (Int, Int)? {
        for (tabIndex, tab) in tabs.enumerated() {
            if let paneIndex = tab.panes.firstIndex(where: { $0.id == pane }) {
                return (tabIndex, paneIndex)
            }
        }
        return nil
    }

    /// Fügt `tab` rechts vom aktiven ein und macht ihn zum aktiven.
    private mutating func insert(_ tab: TabState) -> UUID {
        tabs.insert(tab, at: activeIndex + 1)
        activeTab = tab.id
        return tab.id
    }

    /// Nimmt den Tab an `index` heraus; war er der aktive, wird es der rechte Nachbar,
    /// sonst der linke. Voraussetzung: mindestens zwei Tabs.
    @discardableResult
    private mutating func remove(at index: Int) -> TabState {
        let wasActive = tabs[index].id == activeTab
        let tab = tabs.remove(at: index)
        if wasActive { activeTab = tabs[min(index, tabs.count - 1)].id }
        return tab
    }
}
