import CoreGraphics
import Foundation
import XCTest

/// Seitentext und Annotationen für VoiceOver (docs/barrierefreiheit.md) ohne Fenster: Zeilen,
/// Umrechnung zwischen Zeichen des Kerns und des Systems, Rechtecke und Namen.
final class PageAccessibilityTests: XCTestCase {
    private func line(_ start: Int, _ text: String, y: CGFloat) -> PageTextLine {
        let count = text.unicodeScalars.count
        var edges: [CGFloat] = []
        for index in 0..<count {
            let left = 10 + CGFloat(index) * 10
            edges += [left, left + 10]
        }
        let rect = CGRect(x: 10, y: y, width: CGFloat(count) * 10, height: 10)
        return PageTextLine(range: start..<start + count, rect: rect, text: text, edges: edges)
    }

    /// Das zweite Zeichen der ersten Zeile braucht zwei UTF-16-Einheiten.
    private var page: ReadablePage { ReadablePage(lines: [line(0, "a𝑥b ", y: 0), line(4, "cd", y: 20)]) }

    func testConvertsBetweenCharactersAndUTF16() {
        XCTAssertEqual(page.text, "a𝑥b cd")
        XCTAssertEqual(page.utf16Count, 7)
        XCTAssertEqual(page.utf16Range(1..<2), NSRange(location: 1, length: 2))
        XCTAssertEqual(page.chars(NSRange(location: 1, length: 2)), 1..<2)
        // Ein halbes Zeichen zählt ganz.
        XCTAssertEqual(page.chars(NSRange(location: 2, length: 1)), 1..<2)
        XCTAssertEqual(page.chars(NSRange(location: 5, length: 0)), 4..<4)
        XCTAssertEqual(page.chars(NSRange(location: 5, length: 100)), 4..<6)
        XCTAssertEqual(page.chars(NSRange(location: 50, length: 3)), 6..<6)
        XCTAssertEqual(page.chars(NSRange(location: NSNotFound, length: 0)), 0..<0)
        XCTAssertEqual(page.chars(NSRange(location: 1, length: Int.max)), 1..<6)
    }

    func testFindsLines() {
        XCTAssertEqual(page.line(atUTF16: 0), 0)
        XCTAssertEqual(page.line(atUTF16: 4), 0)
        XCTAssertEqual(page.line(atUTF16: 5), 1)
        XCTAssertEqual(page.line(atUTF16: 7), 1)
        XCTAssertEqual(page.utf16Range(ofLine: 1), NSRange(location: 5, length: 2))
        XCTAssertEqual(page.utf16Range(ofLine: 9), NSRange(location: 0, length: 0))
    }

    func testRectanglesAndPoints() {
        XCTAssertEqual(page.rect(1..<3), CGRect(x: 20, y: 0, width: 20, height: 10))
        XCTAssertEqual(page.rect(0..<6), CGRect(x: 10, y: 0, width: 40, height: 30))
        XCTAssertEqual(page.rect(4..<4), CGRect(x: 10, y: 20, width: 1, height: 10))
        XCTAssertEqual(page.char(at: CGPoint(x: 25, y: 5)), 1)
        XCTAssertNil(page.char(at: CGPoint(x: 25, y: 15)))
    }

    /// Eine Seite ohne Text ist leer und bricht nirgends ab.
    func testEmptyPage() {
        let empty = ReadablePage(lines: [])
        XCTAssertTrue(empty.isEmpty)
        XCTAssertEqual(empty.utf16Count, 0)
        XCTAssertEqual(empty.line(atUTF16: 3), 0)
        XCTAssertEqual(empty.chars(NSRange(location: 0, length: 5)), 0..<0)
        XCTAssertNil(empty.rect(0..<0))
        XCTAssertTrue(ReadablePage(lines: [line(0, "  ", y: 0)]).isEmpty)
    }

    private func item(
        _ id: String, _ type: MarkupType, color: String = "#FFD60A", quote: String = "", note: String? = nil,
        geometry: ShapeGeometry? = nil
    ) -> MarkupItem {
        MarkupItem(
            id: id, type: type, color: color, opacity: 1, page: 0, corners: [], chars: 0..<0, quote: quote, note: note,
            time: nil, author: nil, own: true, geometry: geometry)
    }

    @MainActor
    func testNamesMarkups() {
        let colors = MarkupColor.defaults
        XCTAssertEqual(
            MarkupSpeech.label(item("a", .highlight, quote: "Varianz"), colors: colors), "Gelb, Wichtig: Varianz")
        XCTAssertEqual(
            MarkupSpeech.label(item("a", .underline, color: "#bf5af2", quote: "Varianz"), colors: colors),
            "Violett, Unterstreichen: Varianz")
        XCTAssertEqual(
            MarkupSpeech.label(item("a", .rect, color: "#FF453A", geometry: .rect(.zero)), colors: colors),
            "Rechteck, Rot, Widerspruch")
        XCTAssertEqual(MarkupSpeech.value(item("a", .highlight, note: "Prüfen")), "Notiz: Prüfen")
        XCTAssertEqual(MarkupSpeech.value(item("a", .textbox, note: "Prüfen")), "Prüfen")
        XCTAssertNil(MarkupSpeech.value(item("a", .highlight)))
    }

    /// Aktionen einer Zeile auf dem iPad: zuerst die zuletzt gewählte Farbe, jede übrige einmal,
    /// zuletzt „Notiz“; ohne den Leerraum am Zeilenende und nur, wo Markieren geht.
    func testActionsOfALine() {
        let colors = MarkupColor.defaults
        var state = CanvasAccessibility(colors: colors, lastColor: colors[1].hex.lowercased(), canMark: true)
        let actions = state.actions(for: line(4, "ab ", y: 0), page: 2)
        XCTAssertEqual(actions.count, colors.count + 1)
        XCTAssertEqual(actions.first?.0, "\(colors[1].name) markieren")
        let marked = actions.map { action -> String? in
            guard case .mark(page: 2, range: 4..<6, let color, let note) = action.1 else { return nil }
            return color.uppercased() + (note ? " Notiz" : "")
        }
        XCTAssertEqual(
            marked,
            [colors[1].id] + colors.filter { $0.id != colors[1].id }.map(\.id) + ["\(colors[1].id) Notiz"])
        state.canMark = false
        XCTAssertTrue(state.actions(for: line(0, "ab", y: 0), page: 0).isEmpty)
    }

    /// Vorgelesen wird nach der Lage: von oben nach unten, dann von links.
    func testOrdersByPosition() {
        func rect(_ x: CGFloat, _ y: CGFloat) -> ShapeGeometry { .rect(CGRect(x: x, y: y, width: 5, height: 5)) }
        let items = [
            item("unten", .rect, geometry: rect(0, 50)), item("rechts", .rect, geometry: rect(40, 10)),
            item("links", .rect, geometry: rect(0, 10)),
        ]
        XCTAssertEqual(MarkupSpeech.ordered(items).map(\.id), ["links", "rechts", "unten"])
    }
}
