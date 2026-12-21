// Seitentext und Annotationen für VoiceOver (docs/barrierefreiheit.md): auf dem Mac je Seite
// ein Textbereich zum Lesen und Auswählen, auf dem iPad je Zeile ein Element, dahinter die
// Annotationen der Seite. Der Text wird erst gelesen, wenn eine Hilfstechnik danach fragt.
import Accessibility
import Foundation

#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// Was eine Hilfstechnik in der Kachelansicht auslöst.
enum CanvasAccessibilityEvent: Equatable {
    /// Text ausgewählt (Mac); eine leere Auswahl hebt sie auf und setzt die Einfügestelle.
    case select(page: Int, range: Range<Int>)
    /// Text in der Farbe `color` hervorheben, mit `note` danach die Notiz öffnen.
    case mark(page: Int, range: Range<Int>, color: String, note: Bool)
    /// Das Menü einer Annotation.
    case openMenu(id: String)
    /// Die Notiz einer Annotation, an einem Textfeld sein Text.
    case editNote(id: String)
    case delete(id: String)
}

/// Was die Kachelansicht der Hilfstechnik über die Markierungen sagt.
struct CanvasAccessibility: Equatable {
    var colors: [MarkupColor] = []
    /// Farbe für die nächste Markierung (`#RRGGBB`).
    var lastColor = ""
    /// Ob das Dokument Markierungen annimmt; sonst gibt es keine Aktionen.
    var canMark = false

    /// Aktionen einer Zeile: hervorheben in der letzten und in den übrigen Farben, Notiz.
    func actions(for line: PageTextLine, page: Int) -> [(String, CanvasAccessibilityEvent)] {
        guard canMark else { return [] }
        let range = line.range.lowerBound..<line.writtenEnd
        let last = MarkupColor(hex: lastColor)
        var actions: [(String, CanvasAccessibilityEvent)] = [
            (
                String(localized: "\(last.name) markieren"),
                .mark(page: page, range: range, color: last.hex, note: false)
            )
        ]
        for color in colors where color.id != last.id {
            let name = [color.name, color.meaning].compactMap { $0 }.joined(separator: ", ")
            actions.append(
                (String(localized: "Markieren mit \(name)"), .mark(page: page, range: range, color: color.hex, note: false)))
        }
        actions.append((String(localized: "Notiz"), .mark(page: page, range: range, color: last.hex, note: true)))
        return actions
    }
}

/// Sagt eine Meldung über VoiceOver an; ohne Hilfstechnik geschieht nichts.
@MainActor
enum Announcer {
    static func say(_ text: String) {
        AccessibilityNotification.Announcement(text).post()
    }
}

/// Wie VoiceOver eine Annotation nennt.
enum MarkupSpeech {
    /// „Gelb, Wichtig: <Zitat>“, andere Arten an Text mit ihrem Namen, Formen und Freihand
    /// „Rechteck, Rot“.
    @MainActor
    static func label(_ item: MarkupItem, colors: [MarkupColor]) -> String {
        let color = colors.first { $0.id == item.color.uppercased() } ?? MarkupColor(hex: item.color)
        let kind =
            item.inkTool.map { MarkupMenu.label(of: $0).0 } ?? MarkupMenu.label(of: item.type).0
        let parts = [color.name, color.meaning].compactMap { $0 }
        if item.geometry != nil || item.ink != nil {
            return ([kind] + parts).filter { !$0.isEmpty }.joined(separator: ", ")
        }
        let named = item.type == .highlight || kind.isEmpty ? parts : parts + [kind]
        return "\(named.joined(separator: ", ")): \(item.quote)"
    }

    /// „Notiz: <Text>“, an einem Textfeld sein Text; nil ohne.
    static func value(_ item: MarkupItem) -> String? {
        guard let note = item.note, !note.isEmpty else { return nil }
        return item.type == .textbox ? note : String(localized: "Notiz: \(note)")
    }

    /// Umgebendes Rechteck in Punkten der Seite.
    static func bounds(_ item: MarkupItem) -> CGRect {
        if let ink = item.inkBounds { return ink }
        if let geometry = item.geometry { return geometry.bounds() }
        return item.corners.reduce(CGRect.null) { $0.union($1.bounds) }
    }

    /// Nach Lage auf der Seite: von oben nach unten, dann von links.
    static func ordered(_ items: [MarkupItem]) -> [MarkupItem] {
        items.map { ($0, bounds($0)) }
            .filter { !$0.1.isNull }
            .sorted { ($0.1.minY, $0.1.minX) < ($1.1.minY, $1.1.minX) }
            .map(\.0)
    }
}

/// Der Text einer Seite mit Zeilen und Kanten. Die Zeichen des Kerns sind Unicode-Skalarwerte,
/// die des Systems UTF-16-Einheiten; hier wird umgerechnet.
struct ReadablePage: Equatable {
    let lines: [PageTextLine]
    let text: String
    /// UTF-16-Stelle je Zeichen und das Ende.
    private let offsets: [Int]

    init(lines: [PageTextLine]) {
        self.lines = lines
        text = lines.map(\.text).joined()
        var offsets: [Int] = [0]
        offsets.reserveCapacity(text.utf16.count + 1)
        for scalar in text.unicodeScalars { offsets.append(offsets[offsets.count - 1] + (scalar.value > 0xFFFF ? 2 : 1)) }
        self.offsets = offsets
    }

    /// Ob die Seite lesbaren Text hat.
    var isEmpty: Bool { lines.allSatisfy(\.isBlank) }
    var utf16Count: Int { offsets[offsets.count - 1] }

    func utf16Range(_ chars: Range<Int>) -> NSRange {
        let from = offsets[min(max(chars.lowerBound, 0), offsets.count - 1)]
        let to = offsets[min(max(chars.upperBound, chars.lowerBound, 0), offsets.count - 1)]
        return NSRange(location: from, length: to - from)
    }

    /// Zeichen zu einem Bereich des Systems, auf den Text begrenzt; ein halbes Zeichen zählt ganz.
    func chars(_ range: NSRange) -> Range<Int> {
        guard range.location != NSNotFound, range.location >= 0, range.length >= 0 else { return 0..<0 }
        let end = min(range.location, utf16Count) + min(range.length, utf16Count)
        let from = char(atUTF16: range.location)
        let to = range.length == 0 ? from : offsets.partitioningIndex { $0 >= min(end, utf16Count) }
        return from..<max(from, to)
    }

    private func char(atUTF16 offset: Int) -> Int {
        max(offsets.partitioningIndex { $0 > min(max(offset, 0), utf16Count) } - 1, 0)
    }

    /// Zeile des Zeichens an der UTF-16-Stelle `offset`; am Ende die letzte, ohne Text 0.
    func line(atUTF16 offset: Int) -> Int {
        let char = char(atUTF16: offset)
        return min(lines.partitioningIndex { $0.range.upperBound > char }, max(lines.count - 1, 0))
    }

    /// UTF-16-Bereich der Zeile `index`; leer außerhalb.
    func utf16Range(ofLine index: Int) -> NSRange {
        lines.indices.contains(index) ? utf16Range(lines[index].range) : NSRange(location: 0, length: 0)
    }

    /// Umgebendes Rechteck der Zeichen in Punkten der Seite; bei einem leeren Bereich die
    /// Einfügestelle. nil ohne Text.
    func rect(_ chars: Range<Int>) -> CGRect? {
        if chars.isEmpty {
            guard let line = lines.first(where: { chars.lowerBound < $0.range.upperBound }) ?? lines.last else { return nil }
            let at = min((chars.lowerBound - line.range.lowerBound) * 2, line.edges.count - 1)
            return CGRect(x: line.edges[max(at, 0)], y: line.rect.minY, width: 1, height: line.rect.height)
        }
        let rect = lines.reduce(CGRect.null) { rect, line in
            let part = chars.clamped(to: line.range)
            guard !part.isEmpty else { return rect }
            let from = (part.lowerBound - line.range.lowerBound) * 2
            let to = (part.upperBound - line.range.lowerBound) * 2
            guard to <= line.edges.count, let left = line.edges[from..<to].min(), let right = line.edges[from..<to].max()
            else { return rect.union(line.rect) }
            return rect.union(CGRect(x: left, y: line.rect.minY, width: right - left, height: line.rect.height))
        }
        return rect.isNull ? nil : rect
    }

    /// Das Zeichen an `point` der Seite; nil neben den Zeilen.
    func char(at point: CGPoint) -> Int? {
        guard let line = lines.first(where: { $0.rect.contains(point) }) else { return nil }
        let hit = stride(from: 0, to: line.edges.count - 1, by: 2).first {
            line.edges[$0] <= point.x && point.x <= line.edges[$0 + 1]
        }
        return hit.map { line.range.lowerBound + $0 / 2 }
    }
}

extension RandomAccessCollection where Index == Int {
    /// Erste Stelle, an der `predicate` gilt, wenn es ab dort immer gilt; sonst das Ende.
    fileprivate func partitioningIndex(where predicate: (Element) -> Bool) -> Int {
        var low = startIndex
        var high = endIndex
        while low < high {
            let middle = low + (high - low) / 2
            if predicate(self[middle]) { high = middle } else { low = middle + 1 }
        }
        return low
    }
}

/// Die Elemente der Kachelansicht für die Hilfstechnik: hält Text und Annotationen der
/// lesbaren Seiten und behält die Elemente, solange sich ihr Inhalt nicht ändert, damit
/// VoiceOver seine Stelle nicht verliert.
@MainActor
final class PageAccessibility {
    /// Was die Elemente von der Ansicht brauchen.
    @MainActor
    protocol Host: AnyObject {
        /// Lesbare Seiten in ihrer Reihenfolge (`CanvasController.readablePages`).
        var readablePages: [Int] { get }
        /// Rahmen der Seite in Punkten des Dokuments.
        func pageFrame(_ page: Int) -> CGRect?
        /// Ob die Seite zu sehen ist.
        func isVisible(_ page: Int) -> Bool
        /// Rechteck des Dokuments in Bildschirmkoordinaten des Mac; auf dem iPad unverändert.
        func screenRect(_ rect: CGRect) -> CGRect
        /// Bildschirmpunkt des Mac als Punkt des Dokuments.
        func documentPoint(_ point: CGPoint) -> CGPoint
        /// Scrollt, bis das Rechteck des Dokuments zu sehen ist.
        func reveal(_ rect: CGRect)
        /// Ob die Kachelansicht den Fokus der Tasten hat, und ihn nehmen.
        var hasKeyFocus: Bool { get }
        func takeKeyFocus()
        /// Die Elemente haben sich geändert.
        func elementsChanged()
    }

    weak var host: (any Host)?
    var onEvent: (CanvasAccessibilityEvent) -> Void = { _ in }
    private(set) var pageCount = 0
    private(set) var markups: [Int: [MarkupItem]] = [:]
    private(set) var state = CanvasAccessibility()
    private(set) var selection: TextSelection? {
        didSet {
            if selection != nil {
                insertion = nil
            } else if let old = oldValue, !old.isEmpty {
                insertion = (old.page, old.range.upperBound)
            }
        }
    }
    /// Einfügestelle, solange nichts ausgewählt ist: die zuletzt gesetzte oder das Ende der
    /// letzten Auswahl, wie im `MarkupModel`.
    private(set) var insertion: (page: Int, index: Int)?
    /// Gelesene Seiten.
    private var texts: [Int: ReadablePage] = [:]
    private var loading: Set<Int> = []
    private var document: (any TextSelecting)?
    /// Zählt die Dokumente; Text eines früheren kommt nicht mehr an.
    private var generation = 0
    /// Ob schon eine Hilfstechnik gefragt hat; vorher wird nichts gelesen und nichts gemeldet.
    private(set) var isActive = false
    /// Gesammelte Meldung einer Änderung.
    private var report: Task<Void, Never>?
    /// So viele Seiten neben den lesbaren behalten ihren Text.
    private static let kept = 8

    #if os(macOS)
    private var pageElements: [Int: PageTextElement] = [:]
    private var markupElements: [String: MarkupElement] = [:]
    #else
    private var headings: [Int: PageHeadingElement] = [:]
    private var lineElements: [Int: [PageLineElement]] = [:]
    /// Lage der Seite, für die ihre Zeilen stehen; nur eine neue frischt sie auf, weil eine Seite
    /// Zehntausende Zeilen haben kann.
    private var lineFrames: [Int: CGRect] = [:]
    private var markupElements: [String: MarkupElement] = [:]
    /// Die Ansicht, in deren Koordinaten die Elemente liegen.
    weak var container: UIView?
    #endif

    func setDocument(_ document: (any TextSelecting)?, pageCount: Int) {
        generation += 1
        self.document = document
        self.pageCount = pageCount
        texts = [:]
        loading = []
        markups = [:]
        selection = nil
        insertion = nil
        markupElements = [:]
        #if os(macOS)
        pageElements = [:]
        #else
        headings = [:]
        lineElements = [:]
        lineFrames = [:]
        #endif
        changed()
    }

    func update(markups items: [MarkupItem], selection: TextSelection?, state: CanvasAccessibility) {
        self.state = state
        let grouped = Dictionary(grouping: items, by: \.page)
        let markupsChanged = grouped != markups
        markups = grouped
        let selectionChanged = selection != self.selection
        self.selection = selection
        if markupsChanged { changed() }
        #if os(macOS)
        if selectionChanged, isActive, let page = selection?.page, let element = pageElements[page] {
            NSAccessibility.post(element: element, notification: .selectedTextChanged)
        }
        #else
        _ = selectionChanged
        #endif
    }

    /// Ausschnitt, Zoom oder Inhalt sind anders: gesammelt melden, damit VoiceOver die Rahmen
    /// neu liest.
    func changed() {
        guard isActive else { return }
        report?.cancel()
        report = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled else { return }
            self?.host?.elementsChanged()
        }
    }

    /// Text der Seite; beim ersten Mal nil, dann wird er gelesen und danach gemeldet.
    func text(of page: Int) -> ReadablePage? {
        if let text = texts[page] { return text }
        guard isActive, let document, loading.insert(page).inserted else { return nil }
        let generation = generation
        Task { [weak self] in
            let lines = await document.pageLines(page: page)
            guard let self, generation == self.generation else { return }
            self.loading.remove(page)
            self.texts[page] = ReadablePage(lines: lines)
            self.trim()
            self.changed()
        }
        return nil
    }

    /// Liest den Text der Seiten, falls er fehlt, und kommt mit ihm zurück.
    func load(_ pages: [Int]) async {
        guard let document else { return }
        let generation = generation
        for page in pages where texts[page] == nil {
            let lines = await document.pageLines(page: page)
            guard generation == self.generation else { return }
            texts[page] = ReadablePage(lines: lines)
        }
    }

    private func trim() {
        guard let pages = host?.readablePages, let first = pages.first, let last = pages.last else { return }
        let near = (first - Self.kept)...(last + Self.kept)
        texts = texts.filter { near.contains($0.key) }
        #if os(macOS)
        pageElements = pageElements.filter { near.contains($0.key) }
        #else
        headings = headings.filter { near.contains($0.key) }
        lineElements = lineElements.filter { near.contains($0.key) }
        #endif
        let shown = Set(near.flatMap { markups[$0] ?? [] }.map(\.id))
        markupElements = markupElements.filter { shown.contains($0.key) }
    }

    /// „Seite n von m“, ohne Text „Seite n, ohne Text“.
    func pageLabel(_ page: Int) -> String {
        if let text = texts[page], text.isEmpty { return String(localized: "Seite \(page + 1), ohne Text") }
        return String(localized: "Seite \(page + 1) von \(pageCount)")
    }

    /// Rechteck der Seite in Punkten des Dokuments.
    func documentRect(_ rect: CGRect, page: Int) -> CGRect? {
        host?.pageFrame(page).map { rect.offsetBy(dx: $0.minX, dy: $0.minY) }
    }

    /// VoiceOver steht auf einem Element der Seite: es scrollt in den Ausschnitt.
    func focused(_ rect: CGRect, page: Int) {
        guard let rect = documentRect(rect, page: page) else { return }
        host?.reveal(rect)
    }

    private func markupElements(on page: Int) -> [MarkupElement] {
        MarkupSpeech.ordered(markups[page] ?? []).map { item in
            if let element = markupElements[item.id] {
                element.take(item)
                return element
            }
            #if os(macOS)
            let element = MarkupElement(item: item, owner: self)
            #else
            let element = MarkupElement(item: item, owner: self, container: container)
            #endif
            markupElements[item.id] = element
            return element
        }
    }
}

#if os(macOS)
extension PageAccessibility {
    /// Alle Elemente: je lesbarer Seite ihr Text, dahinter ihre Annotationen.
    var elements: [NSAccessibilityElement] {
        isActive = true
        return (host?.readablePages ?? []).flatMap { page -> [NSAccessibilityElement] in
            _ = text(of: page)
            return [pageElement(page)] + markupElements(on: page)
        }
    }

    func pageElement(_ page: Int) -> PageTextElement {
        if let element = pageElements[page] { return element }
        let element = PageTextElement(page: page, owner: self)
        pageElements[page] = element
        return element
    }

    /// Das Element unter einem Bildschirmpunkt: erst eine Annotation, dann die Seite.
    func element(at point: CGPoint) -> NSAccessibilityElement? {
        let hits = elements.filter { $0.accessibilityFrame().contains(point) }
        return hits.first { $0 is MarkupElement } ?? hits.first
    }

    /// Das Element mit dem Fokus der Tasten: die Seite der Auswahl, sonst die erste sichtbare.
    var focusedElement: NSAccessibilityElement? {
        isActive = true
        let pages = host?.readablePages ?? []
        let page = selection.map(\.page).flatMap { pages.contains($0) ? $0 : nil }
            ?? pages.first { host?.isVisible($0) == true }
        return page.map(pageElement)
    }

    /// VoiceOver wählt aus; die Auswahl gilt sofort, das Modell zieht nach.
    func select(_ range: Range<Int>, page: Int) {
        selection = range.isEmpty ? nil : TextSelection(page: page, anchor: range.lowerBound, focus: range.upperBound)
        if range.isEmpty { insertion = (page, range.lowerBound) }
        onEvent(.select(page: page, range: range))
        if let rect = texts[page]?.rect(range) { focused(rect, page: page) }
    }
}

/// AppKit fragt die Elemente nur im Hauptthread, zeichnet ihre Methoden dafür aber nicht aus;
/// `body` läuft deshalb hier als Teil des Main Actors, mit dem Element als Argument.
private func onMain<Element, T>(_ element: Element, _ body: @MainActor (Element) -> T) -> T {
    let element = Unchecked(value: element)
    return MainActor.assumeIsolated { Unchecked(value: body(element.value)) }.value
}

private struct Unchecked<T>: @unchecked Sendable {
    let value: T
}

/// Der Text einer Seite als Textbereich zum Lesen: VoiceOver liest ihn, wählt darin mit seinen
/// Befehlen aus, und die Auswahl lässt sich markieren. Lebt nur im Hauptthread (`onMain`).
final class PageTextElement: NSAccessibilityElement {
    let page: Int
    private weak var owner: PageAccessibility?

    init(page: Int, owner: PageAccessibility) {
        self.page = page
        self.owner = owner
        super.init()
    }

    private var content: ReadablePage? { onMain(self) { me in me.owner?.text(of: me.page) } }

    override func isAccessibilityElement() -> Bool { true }
    override func accessibilityRole() -> NSAccessibility.Role? { .textArea }
    override func accessibilityLabel() -> String? { onMain(self) { me in me.owner?.pageLabel(me.page) } }
    override func accessibilityIdentifier() -> String { "page-\(page + 1)" }
    override func accessibilityParent() -> Any? { onMain(self) { me in (me.owner?.host as? NSView).map { NSAccessibility.unignoredAncestor(of: $0) ?? $0 } } }
    override func accessibilityWindow() -> Any? { onMain(self) { me in (me.owner?.host as? NSView)?.window } }
    override func accessibilityTopLevelUIElement() -> Any? { onMain(self) { me in (me.owner?.host as? NSView)?.window } }
    override func isAccessibilityEnabled() -> Bool { true }

    override func accessibilityFrame() -> NSRect {
        onMain(self) { me in
            guard let owner = me.owner, let frame = owner.host?.pageFrame(me.page) else { return .zero }
            return owner.host?.screenRect(frame) ?? .zero
        }
    }

    override func isAccessibilityFocused() -> Bool {
        onMain(self) { me in
            me.owner?.host?.hasKeyFocus == true && me.owner?.focusedElement === me
        }
    }

    override func setAccessibilityFocused(_ focused: Bool) {
        onMain(self) { me in
            guard focused, let owner = me.owner else { return }
            owner.host?.takeKeyFocus()
            // Nur eine Seite außerhalb des Ausschnitts scrollt herein, sonst spränge die Ansicht.
            if owner.host?.isVisible(me.page) == false {
                let first = me.content?.lines.first { !$0.isBlank }?.rect ?? CGRect(x: 0, y: 0, width: 1, height: 1)
                owner.focused(first, page: me.page)
            }
        }
    }

    // MARK: Text

    override func accessibilityValue() -> Any? { onMain(self) { me in me.content?.text ?? "" } }
    override func accessibilityNumberOfCharacters() -> Int { onMain(self) { me in me.content?.utf16Count ?? 0 } }
    override func accessibilityVisibleCharacterRange() -> NSRange { onMain(self) { me in NSRange(location: 0, length: me.content?.utf16Count ?? 0) } }

    override func accessibilityString(for range: NSRange) -> String? {
        onMain(self) { me in
            guard let content = me.content else { return nil }
            return (content.text as NSString).substring(with: content.utf16Range(content.chars(range)))
        }
    }

    override func accessibilityAttributedString(for range: NSRange) -> NSAttributedString? {
        onMain(self) { me in
            me.accessibilityString(for: range).map { NSAttributedString(string: $0) }
        }
    }

    override func accessibilityLine(for index: Int) -> Int { onMain(self) { me in me.content?.line(atUTF16: index) ?? 0 } }
    override func accessibilityRange(forLine line: Int) -> NSRange {
        onMain(self) { me in
            me.content?.utf16Range(ofLine: line) ?? NSRange(location: 0, length: 0)
        }
    }

    override func accessibilityRange(for index: Int) -> NSRange {
        onMain(self) { me in
            guard let content = me.content else { return NSRange(location: 0, length: 0) }
            return content.utf16Range(content.chars(NSRange(location: index, length: 1)))
        }
    }

    override func accessibilityRange(for point: NSPoint) -> NSRange {
        onMain(self) { me in
            let none = NSRange(location: 0, length: 0)
            guard let content = me.content, let host = me.owner?.host, let frame = host.pageFrame(me.page) else { return none }
            let inside = host.documentPoint(point)
            guard let char = content.char(at: CGPoint(x: inside.x - frame.minX, y: inside.y - frame.minY)) else { return none }
            return content.utf16Range(char..<char + 1)
        }
    }

    override func accessibilityFrame(for range: NSRange) -> NSRect {
        onMain(self) { me in
            guard let owner = me.owner, let content = me.content, let rect = content.rect(content.chars(range)),
                let shown = owner.documentRect(rect, page: me.page)
            else { return .zero }
            return owner.host?.screenRect(shown) ?? .zero
        }
    }

    // MARK: Auswahl

    private var selected: Range<Int>? {
        onMain(self) { me in
            if let selection = me.owner?.selection { return selection.page == me.page ? selection.range : nil }
            guard let insertion = me.owner?.insertion, insertion.page == me.page else { return nil }
            return insertion.index..<insertion.index
        }
    }

    override func accessibilitySelectedTextRange() -> NSRange {
        onMain(self) { me in
            guard let content = me.content, let selected = me.selected else { return NSRange(location: 0, length: 0) }
            return content.utf16Range(selected)
        }
    }

    override func setAccessibilitySelectedTextRange(_ range: NSRange) {
        onMain(self) { me in
            guard let content = me.content else { return }
            me.owner?.select(content.chars(range), page: me.page)
        }
    }

    override func accessibilitySelectedTextRanges() -> [NSValue]? { onMain(self) { me in [NSValue(range: me.accessibilitySelectedTextRange())] } }
    override func accessibilitySelectedText() -> String? { onMain(self) { me in me.accessibilityString(for: me.accessibilitySelectedTextRange()) } }

    override func accessibilityInsertionPointLineNumber() -> Int {
        onMain(self) { me in
            guard let selected = me.selected, let content = me.content else { return 0 }
            let focus = me.owner?.selection?.focus ?? selected.lowerBound
            return content.line(atUTF16: content.utf16Range(focus..<focus).location)
        }
    }

    /// Nur Auswahl und Fokus lassen sich setzen, der Text nicht.
    override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        switch selector {
        case #selector(NSAccessibilityElement.setAccessibilitySelectedTextRange(_:)),
            #selector(NSAccessibilityElement.setAccessibilityFocused(_:)):
            return true
        case let selector where NSStringFromSelector(selector).hasPrefix("setAccessibility"):
            return false
        default:
            return super.isAccessibilitySelectorAllowed(selector)
        }
    }
}

/// Eine Annotation als Knopf, der ihr Menü öffnet, mit „Notiz bearbeiten“ und „Löschen“.
final class MarkupElement: NSAccessibilityElement {
    private(set) var item: MarkupItem
    private weak var owner: PageAccessibility?

    init(item: MarkupItem, owner: PageAccessibility) {
        self.item = item
        self.owner = owner
        super.init()
    }

    func take(_ item: MarkupItem) { self.item = item }

    override func isAccessibilityElement() -> Bool { true }
    override func accessibilityRole() -> NSAccessibility.Role? { .button }
    override func accessibilityRoleDescription() -> String? { String(localized: "Annotation") }
    override func accessibilityParent() -> Any? { onMain(self) { me in (me.owner?.host as? NSView).map { NSAccessibility.unignoredAncestor(of: $0) ?? $0 } } }
    override func accessibilityWindow() -> Any? { onMain(self) { me in (me.owner?.host as? NSView)?.window } }
    override func accessibilityTopLevelUIElement() -> Any? { onMain(self) { me in (me.owner?.host as? NSView)?.window } }
    override func isAccessibilityEnabled() -> Bool { true }

    /// Mit der Notiz im Namen: Den Wert eines Knopfs liest VoiceOver nicht immer vor.
    override func accessibilityLabel() -> String? {
        onMain(self) { me in
            guard let owner = me.owner else { return nil }
            return [MarkupSpeech.label(me.item, colors: owner.state.colors), MarkupSpeech.value(me.item)].compactMap { $0 }
                .joined(separator: ". ")
        }
    }

    override func accessibilityFrame() -> NSRect {
        onMain(self) { me in
            guard let owner = me.owner, let rect = owner.documentRect(MarkupSpeech.bounds(me.item), page: me.item.page) else { return .zero }
            return owner.host?.screenRect(rect) ?? .zero
        }
    }

    override func accessibilityPerformPress() -> Bool {
        onMain(self) { me in
            guard let owner = me.owner else { return false }
            owner.focused(MarkupSpeech.bounds(me.item), page: me.item.page)
            owner.onEvent(.openMenu(id: me.item.id))
            return true
        }
    }

    override func accessibilityCustomActions() -> [NSAccessibilityCustomAction]? {
        onMain(self) { me in
            guard let owner = me.owner, owner.state.canMark else { return nil }
            return owner.actions(for: me.item).map { name, event in
                NSAccessibilityCustomAction(name: name) { [weak owner] in
                    owner?.onEvent(event)
                    return true
                }
            }
        }
    }
}
#else
extension PageAccessibility {
    /// Alle Elemente: je lesbarer Seite Überschrift, Zeilen und Annotationen. `turnsPages`:
    /// am Ende blättert VoiceOver weiter (Einzel- und Doppelseite).
    func elements(turnsPages: Bool) -> [UIAccessibilityElement] {
        isActive = true
        let all = (host?.readablePages ?? []).flatMap { page -> [UIAccessibilityElement] in
            let lines = lineElements(on: page)
            return [heading(page)] + lines + markupElements(on: page)
        }
        for element in all { element.accessibilityTraits.remove(.causesPageTurn) }
        if turnsPages { all.last?.accessibilityTraits.insert(.causesPageTurn) }
        return all
    }

    private func heading(_ page: Int) -> PageHeadingElement {
        let element = headings[page] ?? PageHeadingElement(page: page, owner: self, container: container)
        headings[page] = element
        element.refresh()
        return element
    }

    private func lineElements(on page: Int) -> [PageLineElement] {
        guard let text = text(of: page) else { return [] }
        if lineElements[page] == nil {
            lineElements[page] = text.lines.filter { !$0.isBlank }.map {
                PageLineElement(page: page, line: $0, owner: self, container: container)
            }
            lineFrames[page] = nil
        }
        let elements = lineElements[page] ?? []
        if let frame = host?.pageFrame(page), lineFrames[page] != frame {
            lineFrames[page] = frame
            for element in elements { element.refresh() }
        }
        return elements
    }

    fileprivate func custom(_ actions: [(String, CanvasAccessibilityEvent)]) -> [UIAccessibilityCustomAction] {
        actions.map { name, event in
            UIAccessibilityCustomAction(name: name) { [weak self] _ in
                self?.onEvent(event)
                return true
            }
        }
    }
}

/// „Seite n von m“ am Anfang jeder Seite, als Überschrift für den Rotor.
final class PageHeadingElement: UIAccessibilityElement {
    let page: Int
    private weak var owner: PageAccessibility?

    init(page: Int, owner: PageAccessibility, container: UIView?) {
        self.page = page
        self.owner = owner
        super.init(accessibilityContainer: container as Any)
        accessibilityTraits = .header
        accessibilityIdentifier = "page-\(page + 1)"
    }

    func refresh() {
        guard let owner, let frame = owner.host?.pageFrame(page) else { return }
        accessibilityLabel = owner.pageLabel(page)
        accessibilityFrameInContainerSpace = CGRect(x: frame.minX, y: frame.minY, width: frame.width, height: min(24, frame.height))
    }

    override func accessibilityElementDidBecomeFocused() {
        super.accessibilityElementDidBecomeFocused()
        owner?.focused(CGRect(x: 0, y: 0, width: 1, height: 24), page: page)
    }
}

/// Eine Zeile Text mit den Aktionen zum Markieren.
final class PageLineElement: UIAccessibilityElement {
    let page: Int
    let line: PageTextLine
    private weak var owner: PageAccessibility?

    init(page: Int, line: PageTextLine, owner: PageAccessibility, container: UIView?) {
        self.page = page
        self.line = line
        self.owner = owner
        super.init(accessibilityContainer: container as Any)
        accessibilityLabel = line.text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        accessibilityTraits = .staticText
    }

    func refresh() {
        if let rect = owner?.documentRect(line.rect, page: page) { accessibilityFrameInContainerSpace = rect }
    }

    override var accessibilityCustomActions: [UIAccessibilityCustomAction]? {
        get { owner.map { $0.custom($0.state.actions(for: line, page: page)) } }
        set {}
    }

    override func accessibilityElementDidBecomeFocused() {
        super.accessibilityElementDidBecomeFocused()
        owner?.focused(line.rect, page: page)
    }
}

/// Eine Annotation; Doppeltippen öffnet ihr Menü, dazu „Notiz bearbeiten“ und „Löschen“.
final class MarkupElement: UIAccessibilityElement {
    private(set) var item: MarkupItem
    private weak var owner: PageAccessibility?

    init(item: MarkupItem, owner: PageAccessibility, container: UIView?) {
        self.item = item
        self.owner = owner
        super.init(accessibilityContainer: container as Any)
        accessibilityTraits = .button
        take(item)
    }

    func take(_ item: MarkupItem) {
        self.item = item
        guard let owner else { return }
        accessibilityLabel = MarkupSpeech.label(item, colors: owner.state.colors)
        accessibilityValue = MarkupSpeech.value(item)
        if let rect = owner.documentRect(MarkupSpeech.bounds(item), page: item.page) {
            accessibilityFrameInContainerSpace = rect
        }
    }

    override func accessibilityActivate() -> Bool {
        owner?.onEvent(.openMenu(id: item.id))
        return owner != nil
    }

    override var accessibilityCustomActions: [UIAccessibilityCustomAction]? {
        get { owner.map { $0.state.canMark ? $0.custom($0.actions(for: item)) : [] } }
        set {}
    }

    override func accessibilityElementDidBecomeFocused() {
        super.accessibilityElementDidBecomeFocused()
        owner?.focused(MarkupSpeech.bounds(item), page: item.page)
    }
}
#endif

extension PageAccessibility {
    /// Aktionen einer Annotation: Notiz (an einem Textfeld sein Text) und Löschen.
    func actions(for item: MarkupItem) -> [(String, CanvasAccessibilityEvent)] {
        [
            (
                item.type == .textbox ? String(localized: "Text bearbeiten") : String(localized: "Notiz bearbeiten"),
                .editNote(id: item.id)
            ),
            (String(localized: "Löschen"), .delete(id: item.id)),
        ]
    }
}
