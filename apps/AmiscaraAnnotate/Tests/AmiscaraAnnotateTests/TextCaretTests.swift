import CoreGraphics
import XCTest

/// Auswahl mit der Tastatur (docs/barrierefreiheit.md): Schritte über drei Zeilen, deren mittlere
/// kurz ist, mit dem Text einer Attrappe.
final class TextCaretTests: XCTestCase {
    /// „Eins zwei drei “, „vier “, „fünf sechs sie“, je Zeichen 10 Punkte breit ab x 100, Zeilen
    /// bei y 100, 120 und 140.
    private final class Text: TextSelecting {
        static let rows = ["Eins zwei drei ", "vier ", "fünf sechs sie"]
        let lines: [PageTextLine]

        init() {
            var start = 0
            lines = Self.rows.enumerated().map { row, text in
                let range = start..<start + text.count
                start = range.upperBound
                let width = CGFloat(text.count) * 10
                let rect = CGRect(x: 100, y: 100 + CGFloat(row) * 20, width: width, height: 12)
                return PageTextLine(range: range, rect: rect, text: text, edges: [])
            }
        }

        private var characters: [Character] { Array(Self.rows.joined()) }

        func textPosition(page: Int, at point: CGPoint, tolerance: CGFloat) async -> Int? { nil }
        func selectionText(page: Int, range: Range<Int>) async -> String { String(characters[range]) }
        func copyAllowed() async -> Bool { true }
        func pageLines(page: Int) async -> [PageTextLine] { page == 0 ? lines : [] }

        func charBoundary(page: Int, index: Int, forward: Bool) async -> Int {
            min(max(index + (forward ? 1 : -1), 0), characters.count)
        }

        func wordBoundary(page: Int, index: Int, forward: Bool) async -> Int {
            let text = characters
            if forward { return text.indices.first { $0 > index && text[$0] == " " } ?? text.count }
            return text.indices.last { $0 < index && ($0 == 0 || text[$0 - 1] == " ") } ?? 0
        }

        func lineNeighbor(page: Int, index: Int, down: Bool, x: CGFloat?) async -> (index: Int, x: CGFloat)? {
            guard let row = lines.lastIndex(where: { $0.range.lowerBound <= index }) else { return nil }
            let x = x ?? 100 + CGFloat(index - lines[row].range.lowerBound) * 10
            let next = row + (down ? 1 : -1)
            guard lines.indices.contains(next) else { return nil }
            let line = lines[next]
            return (min(line.range.lowerBound + Int((x - 100) / 10), line.writtenEnd), x)
        }
    }

    private let text = Text()

    /// Ohne Auswahl beginnt sie an der ersten Zeile, die ab der Oberkante zu sehen ist, am ersten
    /// Zeichen, das kein Leerraum ist; unter allen Zeilen an der letzten, ohne Text gar nicht.
    func testStartsAtTheFirstVisibleLine() {
        XCTAssertEqual(TextCaret.start(page: 0, top: 0, lines: text.lines)?.focus, 0)
        XCTAssertEqual(TextCaret.start(page: 0, top: 115, lines: text.lines)?.focus, 15)
        XCTAssertEqual(TextCaret.start(page: 0, top: 500, lines: text.lines)?.focus, 20)
        XCTAssertNil(TextCaret.start(page: 0, top: 0, lines: []))
        let indented = PageTextLine(
            range: 7..<11, rect: CGRect(x: 0, y: 0, width: 40, height: 10), text: "  ab", edges: [])
        XCTAssertEqual(TextCaret.start(page: 3, top: 0, lines: [indented]), TextCaret(page: 3, anchor: 9, focus: 9))
    }

    /// Zeichen und Wort in beide Richtungen; der Anker bleibt.
    func testCharactersAndWords() async {
        var caret = TextCaret(page: 0, anchor: 5, focus: 5)
        caret = await caret.moved(.character(forward: true), in: text)
        XCTAssertEqual(caret, TextCaret(page: 0, anchor: 5, focus: 6))
        caret = await caret.moved(.word(forward: true), in: text)
        XCTAssertEqual(caret.focus, 9)
        caret = await caret.moved(.word(forward: false), in: text)
        XCTAssertEqual(caret.focus, 5)
        caret = await caret.moved(.word(forward: false), in: text)
        XCTAssertEqual(caret, TextCaret(page: 0, anchor: 5, focus: 0))
        caret = await caret.moved(.character(forward: false), in: text)
        XCTAssertEqual(caret.focus, 0)
    }

    /// Über die kurze mittlere Zeile hinweg bleibt die waagerechte Lage.
    func testLinesKeepTheColumn() async {
        var caret = TextCaret(page: 0, anchor: 10, focus: 10)
        caret = await caret.moved(.line(down: true), in: text)
        XCTAssertEqual(caret.focus, 19)
        caret = await caret.moved(.line(down: true), in: text)
        XCTAssertEqual(caret.focus, 30)
        caret = await caret.moved(.character(forward: false), in: text)
        XCTAssertNil(caret.x)
    }

    /// Am Rand der Seite reicht die Auswahl bis zu ihrem ersten oder letzten Zeichen.
    func testLinesEndAtThePage() async {
        let down = await TextCaret(page: 0, anchor: 22, focus: 22).moved(.line(down: true), in: text)
        XCTAssertEqual(down.focus, 34)
        let up = await TextCaret(page: 0, anchor: 3, focus: 3).moved(.line(down: false), in: text)
        XCTAssertEqual(up.focus, 0)
    }
}
