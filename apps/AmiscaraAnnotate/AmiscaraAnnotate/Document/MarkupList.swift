// Die Annotationsliste einer Hälfte: alle Annotationen der offenen Datei mit Filtern nach
// Art, Farbe, Tag und Autor und der Text jeder Zeile (docs/app.md, Abschnitt
// „Annotationsliste und Lesezeichen“). Gefiltert und gezählt wird im Kern über den Store; die
// Filter gelten für das offene Dokument und werden nicht gespeichert.
import CoreGraphics
import Foundation
import Observation

@MainActor
@Observable
final class MarkupListModel {
    /// Eine Zeile der Liste.
    struct Row: Equatable, Identifiable {
        let id: String
        /// Seite ab 0.
        let page: Int
        let kind: AnnotationKind
        /// Zitat, sonst Notiz oder Text, sonst die Art; bei einem Lesezeichen sein Name.
        let text: String
        /// Farbe als `#RRGGBB`; nil für ein Lesezeichen.
        let color: String?
        /// Bedeutung der Farbe, sonst ihr Name; nil ohne Farbe.
        let colorTitle: String?
        let tags: [String]
        let author: String
        let time: Date?
        /// Wohin ein Klick springt: Oberkante in Punkten der Seite, nil für den Seitenanfang.
        let top: CGFloat?
    }

    /// Abstand über der Annotation, wenn die Liste zu ihr springt.
    static let jumpMargin: CGFloat = 24

    /// Die gewählten Filter; leer bei jedem neuen Dokument.
    var filter = AnnotationFilter()

    private let markups: MarkupModel

    init(markups: MarkupModel) {
        self.markups = markups
    }

    /// Was die Filter gerade ergeben.
    var result: AnnotationListResult { markups.list(filter: filter) }

    /// Alle Annotationen der Datei.
    var total: Int { markups.markups.count { !$0.id.hasPrefix(MarkupItem.inkDraftPrefix) } + markups.bookmarks.count }

    /// Die sichtbaren Zeilen in der Reihenfolge der Liste.
    var rows: [Row] { rows(for: result) }

    func rows(for result: AnnotationListResult) -> [Row] {
        let items = Dictionary(markups.markups.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let bookmarks = Dictionary(markups.bookmarks.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return result.visible.compactMap { id in
            if let item = items[id] { return row(item) }
            if let bookmark = bookmarks[id] { return row(bookmark) }
            return nil
        }
    }

    private func row(_ item: MarkupItem) -> Row {
        let kind = AnnotationKind(item.type)
        let quote = Self.line(item.quote)
        let note = item.note.map(Self.line) ?? ""
        return Row(
            id: item.id, page: item.page, kind: kind,
            text: !quote.isEmpty ? quote : !note.isEmpty ? note : kind.title,
            color: item.color, colorTitle: colorTitle(item.color), tags: item.tags,
            author: AnnotationAuthor(own: item.own, name: item.author).title, time: item.time,
            top: max(0, MarkupModel.top(of: item) - Self.jumpMargin))
    }

    private func row(_ bookmark: BookmarkItem) -> Row {
        Row(
            id: bookmark.id, page: bookmark.page, kind: .bookmark, text: bookmark.title, color: nil,
            colorTitle: nil, tags: bookmark.tags,
            author: AnnotationAuthor(own: bookmark.own, name: bookmark.author).title, time: bookmark.time,
            top: nil)
    }

    /// Text in einer Zeile: Leerraum zusammengefasst, ohne Rand.
    private static func line(_ text: String) -> String {
        text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    /// Wie die Liste eine Farbe nennt: mit ihrer Bedeutung, ohne Bedeutung mit ihrem Namen.
    func colorTitle(_ hex: String) -> String {
        let key = hex.uppercased()
        if let known = markups.colors.first(where: { $0.id == key }) {
            if let meaning = known.meaning?.trimmingCharacters(in: .whitespacesAndNewlines), !meaning.isEmpty {
                return meaning
            }
            return known.name
        }
        return MarkupColor(hex: key, meaning: nil).name
    }

    // MARK: Filter

    /// Die Werte eines Filters zur Wahl: die vorkommenden mit ihrer Zahl, dazu gewählte, die
    /// nicht mehr vorkommen, mit 0, damit sie sich abwählen lassen.
    func kinds(_ result: AnnotationListResult) -> [AnnotationCount<AnnotationKind>] {
        Self.withChosen(result.kinds, filter.kinds)
    }

    func colors(_ result: AnnotationListResult) -> [AnnotationCount<String>] {
        Self.withChosen(result.colors, filter.colors)
    }

    func tags(_ result: AnnotationListResult) -> [AnnotationCount<String>] {
        Self.withChosen(result.tags, filter.tags)
    }

    func authors(_ result: AnnotationListResult) -> [AnnotationCount<AnnotationAuthor>] {
        Self.withChosen(result.authors, filter.authors)
    }

    private static func withChosen<Value>(_ counts: [AnnotationCount<Value>], _ chosen: Set<Value>)
        -> [AnnotationCount<Value>]
    {
        let missing = chosen.filter { value in !counts.contains { $0.value == value } }
        return counts + missing.map { AnnotationCount(value: $0, count: 0) }
            .sorted { String(describing: $0.value) < String(describing: $1.value) }
    }

    func toggle(kind: AnnotationKind) { filter.kinds.formSymmetricDifference([kind]) }
    func toggle(color: String) { filter.colors.formSymmetricDifference([color.uppercased()]) }
    func toggle(tag: String) { filter.tags.formSymmetricDifference([tag]) }
    func toggle(author: AnnotationAuthor) { filter.authors.formSymmetricDifference([author]) }

    /// „Zurücksetzen“: alle Filter leer.
    func reset() { filter = AnnotationFilter() }
}
