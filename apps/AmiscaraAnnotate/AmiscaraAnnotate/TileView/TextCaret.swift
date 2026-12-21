// Auswahl im Text mit der Tastatur: ⇧ und Pfeile ab der Auswahl oder Einfügestelle, die
// ⌥ und Pfeile versetzen, sonst ab der ersten sichtbaren Zeile (docs/barrierefreiheit.md, Abschnitt „Tastatur“). Ohne AppKit und UIKit,
// die Schritte selbst rechnet der Kern (`TextSelecting`).
import CoreGraphics

/// Ein Schritt der Auswahl.
enum CaretStep: Equatable, Sendable {
    case character(forward: Bool)
    case word(forward: Bool)
    case line(down: Bool)
}

/// Anker und bewegliches Ende einer Auswahl, als Grenzen zwischen Zeichen einer Seite.
struct TextCaret: Equatable, Sendable {
    let page: Int
    var anchor: Int
    var focus: Int
    /// Waagerechte Lage, die Schritte von Zeile zu Zeile halten; kurze Zeilen dazwischen
    /// verlieren sie so nicht.
    var x: CGFloat? = nil

    /// Beginn ohne Auswahl: der Anfang der ersten Zeile der Seite, die ab `top` (Punkte der
    /// Seite) zu sehen ist, sonst ihrer letzten; nil ohne Text.
    static func start(page: Int, top: CGFloat, lines: [PageTextLine]) -> TextCaret? {
        let written = lines.filter { !$0.isBlank }
        guard let line = written.first(where: { $0.rect.midY >= top }) ?? written.last else { return nil }
        let start = line.range.lowerBound + line.text.unicodeScalars.prefix { $0.properties.isWhitespace }.count
        return TextCaret(page: page, anchor: start, focus: start)
    }

    /// Nach `step` in `text`. Am Rand der Seite endet die Auswahl dort: Eine Auswahl über
    /// Seiten gibt es auch mit der Maus nicht.
    func moved(_ step: CaretStep, in text: any TextSelecting) async -> TextCaret {
        var next = self
        switch step {
        case .character(let forward):
            next.x = nil
            next.focus = await text.charBoundary(page: page, index: focus, forward: forward)
        case .word(let forward):
            next.x = nil
            next.focus = await text.wordBoundary(page: page, index: focus, forward: forward)
        case .line(let down):
            if let step = await text.lineNeighbor(page: page, index: focus, down: down, x: x) {
                next.focus = step.index
                next.x = step.x
            } else if down {
                let lines = await text.pageLines(page: page)
                next.focus = lines.last(where: { !$0.isBlank })?.writtenEnd ?? focus
            } else {
                next.focus = 0
            }
        }
        return next
    }
}
