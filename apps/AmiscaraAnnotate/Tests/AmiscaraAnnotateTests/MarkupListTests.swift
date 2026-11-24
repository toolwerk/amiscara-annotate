import CoreGraphics
import Foundation
import XCTest

/// Annotationsliste, Tags und Lesezeichen mit dem Store als Attrappe (docs/app.md, Abschnitt
/// „Annotationsliste und Lesezeichen“). Filtern und Normalisieren rechnet hier die Attrappe;
/// die Regeln selbst prüfen die Tests des Kerns.
@MainActor
final class MarkupListTests: XCTestCase {
    private let file = URL(fileURLWithPath: "/Bibliothek/Statistik/Skript.pdf")
    private let undo = MarkupUndo()
    private let manager: UndoManager = {
        let manager = UndoManager()
        manager.groupsByEvent = false
        return manager
    }()

    private func eventually(
        _ condition: @autoclosure () -> Bool, file: StaticString = #filePath, line: UInt = #line
    ) async {
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(2))
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }

    private func item(
        _ id: String, page: Int, y: CGFloat, type: MarkupType = .highlight, color: String = "#FFD60A",
        quote: String = "", note: String? = nil, tags: [String] = [], author: String? = nil, own: Bool = true
    ) -> MarkupItem {
        let corners = MarkupCorners(
            topLeft: CGPoint(x: 72, y: y), topRight: CGPoint(x: 172, y: y), bottomLeft: CGPoint(x: 72, y: y + 12),
            bottomRight: CGPoint(x: 172, y: y + 12))
        var item = MarkupItem(
            id: id, type: type, color: color, opacity: type.opacity, page: page, corners: [corners], chars: 0..<4,
            quote: quote, note: note, time: Date(), author: author, own: own)
        item.tags = tags
        return item
    }

    /// Ein Modell mit dem Begleitordner und den Annotationen der Bibliothek geladen.
    private func model(_ libraries: FakeLibraries) async -> MarkupModel {
        libraries.exists = true
        let model = MarkupModel(libraries: libraries, undo: undo, copyText: { _ in })
        model.undoManager = manager
        model.setDocument(FakeRenderer(pages: 5), url: file)
        await eventually(model.availability == .ready)
        return model
    }

    /// Ein Tag kommt ohne # und Rand und in der Schreibung, die das Dokument schon hat; der
    /// gleiche Tag noch einmal schreibt nichts. Widerrufen nimmt ihn weg, Entfernen ebenso.
    func testTagsAreNormalizedAddedRemovedAndUndone() async {
        let libraries = FakeLibraries()
        libraries.store.add(item("m1", page: 0, y: 100, quote: "Erwartungstreu", tags: ["klausur"]))
        libraries.store.add(item("m2", page: 1, y: 100, quote: "Varianz"))
        let model = await model(libraries)
        await eventually(model.markups.count == 2)
        XCTAssertEqual(model.documentTags, ["klausur"])

        await model.addTag("  #Klausur ", to: "m2")
        XCTAssertEqual(libraries.store.calls.last, "tag m2 klausur")
        XCTAssertEqual(model.tags(of: "m2"), ["klausur"])
        XCTAssertEqual(manager.undoActionName, "Tag hinzufügen")
        let calls = libraries.store.calls.count
        await model.addTag("klausur", to: "m2")
        await model.addTag(" # ", to: "m2")
        XCTAssertEqual(libraries.store.calls.count, calls, "nichts geschrieben")

        manager.undo()
        await undo.settle()
        XCTAssertEqual(libraries.store.current.first { $0.id == "m2" }?.tags, [])
        XCTAssertEqual(libraries.changes, 1, "alle Hälften zeigen neu")

        await model.addTag("DSGVO", to: "m2")
        XCTAssertEqual(model.documentTags, ["DSGVO", "klausur"])
        await model.removeTag("klausur", from: "m1")
        XCTAssertEqual(libraries.store.calls.last, "untag m1 klausur")
        XCTAssertEqual(model.tags(of: "m1"), [])
        XCTAssertEqual(manager.undoActionName, "Tag entfernen")
        manager.undo()
        await undo.settle()
        XCTAssertEqual(libraries.store.current.first { $0.id == "m1" }?.tags, ["klausur"])
    }

    /// Ein Lesezeichen entsteht auf einer Seite und wird umbenannt, jedes mit Widerrufen;
    /// noch einmal auf derselben Seite entfernt es. Ohne Begleitordner legt das erste ihn an.
    func testBookmarksAreSetRenamedAndRemoved() async {
        let libraries = FakeLibraries()
        let model = MarkupModel(libraries: libraries, undo: undo, copyText: { _ in })
        model.undoManager = manager
        model.setDocument(FakeRenderer(pages: 5), url: file)
        await eventually(model.availability == .ready)

        let created = await model.toggleBookmark(page: 2, name: "Kapitel 2")
        XCTAssertEqual(libraries.opened, [false, true])
        XCTAssertEqual(libraries.store.calls.last, "bookmark 2 Kapitel 2")
        XCTAssertEqual(model.bookmarks.map(\.name), ["Kapitel 2"])
        XCTAssertEqual(model.bookmark(onPage: 2)?.id, created?.id)
        XCTAssertNil(model.bookmark(onPage: 1))
        XCTAssertEqual(manager.undoActionName, "Lesezeichen setzen")

        guard let id = created?.id else { return XCTFail("kein Lesezeichen") }
        await model.renameBookmark(id, to: "  t-Tabelle ")
        XCTAssertEqual(libraries.store.calls.last, "rename \(id) t-Tabelle")
        XCTAssertEqual(model.bookmarks.first?.title, "t-Tabelle")
        let calls = libraries.store.calls.count
        await model.renameBookmark(id, to: "t-Tabelle")
        await model.renameBookmark(id, to: "   ")
        XCTAssertEqual(libraries.store.calls.count, calls, "gleicher oder leerer Name schreibt nichts")
        XCTAssertEqual(manager.undoActionName, "Umbenennen")
        manager.undo()
        await undo.settle()
        XCTAssertEqual(libraries.store.currentBookmarks.map(\.name), ["Kapitel 2"])

        // Noch einmal auf derselben Seite: weg, und Widerrufen bringt es zurück.
        let removed = await model.toggleBookmark(page: 2, name: "egal")
        XCTAssertNil(removed)
        XCTAssertEqual(libraries.store.calls.last, "delete \(id)")
        XCTAssertTrue(model.bookmarks.isEmpty)
        XCTAssertEqual(manager.undoActionName, "Lesezeichen entfernen")
        manager.undo()
        await undo.settle()
        XCTAssertEqual(libraries.store.currentBookmarks.map(\.id), [id])

        // Ein zweites auf derselben Seite (von einem anderen Gerät, früher angelegt) steht vorn,
        // auch nachdem das eigene umbenannt wurde: ⌘D trifft immer dasselbe.
        libraries.store.add(
            BookmarkItem(
                id: "fremd", page: 2, name: "Älter", time: Date(), author: nil, own: false,
                created: Date(timeIntervalSince1970: 0)))
        model.reload()
        await eventually(model.bookmarks.count == 2)
        XCTAssertEqual(model.bookmarks.map(\.id), ["fremd", id])
        XCTAssertEqual(model.bookmark(onPage: 2)?.id, "fremd")

        // Ein anderes Dokument hat keins.
        model.setDocument(nil, url: nil)
        XCTAssertTrue(model.bookmarks.isEmpty)
    }

    /// Der Name eines neuen Lesezeichens ist der Abschnitt des Inhaltsverzeichnisses, sonst
    /// „Seite N“.
    func testBookmarkNameComesFromTheOutline() {
        let outline = Outline([
            OutlineItem(id: 0, title: "Einleitung", level: 0, page: 0, top: nil),
            OutlineItem(id: 1, title: " Formelsammlung ", level: 0, page: 3, top: nil),
            OutlineItem(id: 2, title: "", level: 0, page: 6, top: nil),
        ])
        XCTAssertEqual(DocumentModel.bookmarkName(page: 4, outline: outline), "Formelsammlung")
        XCTAssertEqual(DocumentModel.bookmarkName(page: 0, outline: outline), "Einleitung")
        XCTAssertEqual(DocumentModel.bookmarkName(page: 7, outline: outline), "Seite 8")
        XCTAssertEqual(DocumentModel.bookmarkName(page: 1, outline: nil), "Seite 2")
        XCTAssertEqual(DocumentModel.bookmarkName(page: 1, outline: Outline([])), "Seite 2")
    }

    /// Die Liste zeigt alle Annotationen nach Seite, das Lesezeichen einer Seite zuerst, mit
    /// Zitat, sonst Notiz, sonst Art, und Farbe mit Bedeutung. Filter verbinden Werte mit
    /// „oder“ und Filter mit „und“; ein gewählter Wert, der nicht mehr vorkommt, bleibt wählbar.
    func testListRowsFiltersAndReset() async {
        let libraries = FakeLibraries()
        let store = libraries.store
        store.add(item("m1", page: 1, y: 300, quote: "Ein   Schätzer\nheißt", tags: ["klausur"]))
        store.add(item("m2", page: 0, y: 200, type: .underline, color: "#30D158", tags: ["definition"]))
        store.add(item("m3", page: 1, y: 100, type: .ink, color: "#0A84FF", author: "Lea", own: false))
        store.add(item("m4", page: 3, y: 50, type: .note, color: "#ffd60a", note: "Typische\nFrage"))
        store.add(BookmarkItem(id: "b1", page: 1, name: "t-Tabelle", time: nil, author: nil, own: false))
        let model = await model(libraries)
        await eventually(model.markups.count == 4 && model.bookmarks.count == 1)
        let list = MarkupListModel(markups: model)

        XCTAssertEqual(list.total, 5)
        XCTAssertEqual(list.rows.map(\.id), ["m2", "b1", "m3", "m1", "m4"])
        let rows = Dictionary(uniqueKeysWithValues: list.rows.map { ($0.id, $0) })
        XCTAssertEqual(rows["m1"]?.text, "Ein Schätzer heißt")
        XCTAssertEqual(rows["m4"]?.text, "Typische Frage")
        XCTAssertEqual(rows["m2"]?.text, "Unterstreichen")
        XCTAssertEqual(rows["b1"]?.text, "t-Tabelle")
        XCTAssertEqual(rows["m1"]?.colorTitle, "Wichtig")
        XCTAssertEqual(rows["m4"]?.colorTitle, "Wichtig")
        XCTAssertNil(rows["b1"]?.colorTitle)
        XCTAssertEqual(rows["m3"]?.author, "Lea")
        XCTAssertEqual(rows["b1"]?.author, "Anderes Gerät")
        XCTAssertEqual(rows["m1"]?.author, "Ich")
        // Sprung knapp über die Annotation, nie über den Seitenanfang; ein Lesezeichen an den Anfang.
        XCTAssertEqual(rows["m1"]?.top, 300 - MarkupListModel.jumpMargin)
        XCTAssertEqual(rows["m4"]?.top, 26)
        XCTAssertNil(rows["b1"]?.top)

        list.toggle(color: "#ffd60a")
        XCTAssertEqual(list.rows.map(\.id), ["m1", "m4"])
        list.toggle(tag: "klausur")
        XCTAssertEqual(list.rows.map(\.id), ["m1"], "Farbe und Tag")
        list.toggle(tag: "definition")
        XCTAssertEqual(list.rows.map(\.id), ["m1"], "klausur oder definition, und gelb")
        list.toggle(color: "#FFD60A")
        XCTAssertEqual(list.rows.map(\.id), ["m2", "m1"])
        list.reset()
        list.toggle(kind: .bookmark)
        list.toggle(author: .named("Lea"))
        XCTAssertEqual(list.rows.map(\.id), [], "Art und Autor zugleich")
        list.toggle(kind: .ink)
        XCTAssertEqual(list.rows.map(\.id), ["m3"])
        let result = list.result
        XCTAssertEqual(list.kinds(result).first { $0.value == .highlight }?.count, 1)
        XCTAssertEqual(list.authors(result).first { $0.value == .own }?.count, 3)
        XCTAssertEqual(list.colors(result).map(\.value), ["#FFD60A", "#30D158", "#0A84FF"])

        // Ein Tag, der wegfällt, bleibt als gewählter Wert mit 0 stehen.
        list.reset()
        list.toggle(tag: "klausur")
        await model.removeTag("klausur", from: "m1")
        XCTAssertEqual(list.tags(list.result).first { $0.value == "klausur" }?.count, 0)
        XCTAssertTrue(list.rows.isEmpty)
        list.reset()
        XCTAssertTrue(list.filter.isEmpty)
        XCTAssertEqual(list.rows.count, 5)
    }

    /// Ohne Begleitordner ist die Liste leer; Löschen aus der Liste nimmt Markierung und
    /// Lesezeichen weg.
    func testEmptyListAndDeletingFromTheList() async {
        let libraries = FakeLibraries()
        let empty = MarkupModel(libraries: libraries, undo: undo, copyText: { _ in })
        empty.setDocument(FakeRenderer(pages: 5), url: file)
        await eventually(empty.availability == .ready)
        let emptyList = MarkupListModel(markups: empty)
        XCTAssertEqual(emptyList.total, 0)
        XCTAssertTrue(emptyList.rows.isEmpty)

        let other = FakeLibraries()
        other.store.add(item("m1", page: 0, y: 100, quote: "Wort"))
        other.store.add(BookmarkItem(id: "b1", page: 0, name: "", time: nil, author: nil, own: true))
        let model = await model(other)
        await eventually(model.markups.count == 1 && model.bookmarks.count == 1)
        let list = MarkupListModel(markups: model)
        XCTAssertEqual(list.rows.map(\.text), ["Seite 1", "Wort"])
        await model.deleteAnnotation("b1")
        await model.deleteAnnotation("m1")
        XCTAssertEqual(list.total, 0)
        XCTAssertTrue(other.store.currentBookmarks.isEmpty)
        XCTAssertTrue(other.store.current.isEmpty)
    }
}
