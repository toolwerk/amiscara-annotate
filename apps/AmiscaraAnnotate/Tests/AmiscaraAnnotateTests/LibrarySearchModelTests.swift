import Foundation
import XCTest

/// Index ohne Kern: liefert zu jedem Suchtext die gesetzten Dokumente und merkt sich die
/// Aufrufe.
final class FakeSearchIndex: LibrarySearchIndex, @unchecked Sendable {
    private let lock = NSLock()
    private var documents: [SearchDocumentHits] = []
    private var allPages: [String: [SearchPageHit]] = [:]
    private var progress = IndexProgress()
    private var failure: CoreError?
    private var notSearched = 0
    private var _updates: [[LibraryDocument]] = []
    private var _roots: [URL] = []
    private var _queries: [String] = []
    private var _removed = false

    var updates: [[LibraryDocument]] { lock.withLock { _updates } }
    var roots: [URL] { lock.withLock { _roots } }
    var queries: [String] { lock.withLock { _queries } }
    var removed: Bool { lock.withLock { _removed } }

    /// Dokumente mit Treffern: Pfad und Seiten, jede Seite mit dem Ausschnitt „… Wort …“.
    func set(_ hits: [(path: String, pages: [Int])], notSearched: Int = 0) {
        lock.withLock {
            documents = hits.map { hit in
                let pages = hit.pages.map(Self.hit)
                allPages[hit.path] = pages
                return SearchDocumentHits(path: hit.path, pageCount: pages.count, pages: Array(pages.prefix(3)))
            }
            self.notSearched = notSearched
        }
    }

    func setProgress(_ progress: IndexProgress) { lock.withLock { self.progress = progress } }
    func fail(_ error: CoreError?) { lock.withLock { failure = error } }

    static func hit(_ page: Int) -> SearchPageHit {
        SearchPageHit(page: page, charStart: page, charCount: 4, snippet: "… Wort …", highlights: [2..<6])
    }

    func update(_ documents: [LibraryDocument]) { lock.withLock { _updates.append(documents) } }
    func setRoot(_ root: URL) { lock.withLock { _roots.append(root) } }

    func search(_ query: String, maxDocuments: Int) throws(CoreError) -> SearchResult {
        let (documents, notSearched, failure) = lock.withLock {
            _queries.append(query)
            return (self.documents, self.notSearched, self.failure)
        }
        if let failure { throw failure }
        return SearchResult(
            documents: Array(documents.prefix(maxDocuments)), documentCount: documents.count,
            pageCount: documents.reduce(0) { $0 + $1.pageCount }, notSearched: notSearched)
    }

    func searchDocument(_ query: String, path: String) throws(CoreError) -> [SearchPageHit] {
        lock.withLock { allPages[path] ?? [] }
    }

    func status() -> IndexProgress { lock.withLock { progress } }
    func remove() { lock.withLock { _removed = true } }
}

/// Bibliotheken für die Suche ohne `LibraryModel`.
@MainActor
final class FakeSearchSource: LibrarySearchSource {
    var libraryIDs: [String] = []
    var indexes: [String: FakeSearchIndex] = [:]
    /// Bibliotheken, in die gerade Dateien aus iCloud kommen.
    var loading: Set<String> = []

    func isLoading(_ libraries: [String]) -> Bool { libraries.contains(where: loading.contains) }

    func searchIndex(_ id: String) -> (any LibrarySearchIndex)? { indexes[id] }

    func item(library: String, path: String) -> CatalogItem? {
        let name = String(path.split(separator: "/").last ?? "").replacingOccurrences(of: ".pdf", with: "")
        return CatalogItem(
            id: "\(library)/\(path)", source: .document(library: library),
            document: LibraryDocument(
                path: path, name: name, folder: "", size: 1, modifiedMs: 1, availability: .local),
            isFavorite: false, lastOpenedMs: 0)
    }

    @discardableResult
    func add(_ id: String) -> FakeSearchIndex {
        let index = FakeSearchIndex()
        libraryIDs.append(id)
        indexes[id] = index
        return index
    }
}

@MainActor
final class LibrarySearchModelTests: XCTestCase {
    private var source = FakeSearchSource()

    override func setUp() async throws {
        source = FakeSearchSource()
    }

    /// Wartet bis zu zwei Sekunden, bis `condition` gilt.
    private func eventually(
        _ what: String, within seconds: Double = 2, file: StaticString = #filePath, line: UInt = #line,
        _ condition: () -> Bool
    ) async {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(10))
        }
        if !condition() { XCTFail("nicht eingetreten: \(what)", file: file, line: line) }
    }

    /// Gesucht wird erst 250 ms nach der letzten Eingabe, und nur der letzte Text; leer
    /// oder nur Leerzeichen gibt kein Ergebnis.
    func testSearchWaitsForTheLastInput() async {
        let index = source.add("A")
        index.set([(path: "Skript.pdf", pages: [46, 47])])
        let model = LibrarySearchModel(source: source)
        model.selection = .library("A")
        model.text = "Kon"
        model.text = "Konfidenz"
        XCTAssertNil(model.outcome)
        await eventually("Ergebnis da") { model.outcome != nil }
        XCTAssertEqual(index.queries, ["Konfidenz"])
        XCTAssertEqual(model.outcome?.groups.map(\.name), ["Skript"])
        XCTAssertEqual(model.outcome?.pageCount, 2)
        // Ohne Wahl ist der erste Treffer gewählt.
        XCTAssertEqual(model.chosen?.hit.page, 46)

        model.text = "   "
        XCTAssertFalse(model.isActive)
        XCTAssertNil(model.outcome)
        XCTAssertNil(model.choice)
    }

    /// Die Suche gilt der gewählten Bibliothek, ein Ordner schränkt nicht ein; „Alle“ und
    /// „Zuletzt“ suchen überall, mehrere Bibliotheken nach Seitenzahl, dann Name.
    func testScopeAndMergeOfSeveralLibraries() async {
        let first = source.add("A")
        let second = source.add("B")
        first.set([(path: "Zeta.pdf", pages: [1, 2]), (path: "Alpha.pdf", pages: [3])], notSearched: 2)
        second.set([(path: "Beta.pdf", pages: [4, 5]), (path: "Gamma.pdf", pages: [6, 7, 8])], notSearched: 1)
        let model = LibrarySearchModel(source: source)
        XCTAssertTrue(model.canWiden)
        model.selection = .folder(id: "A", path: "Ordner")
        XCTAssertEqual(model.searchedLibraries, ["A"])
        model.text = "wort"
        await eventually("Ergebnis aus A") { model.outcome?.groups.count == 2 }
        XCTAssertTrue(second.queries.isEmpty)
        // Eine Bibliothek: Reihenfolge des Index.
        XCTAssertEqual(model.outcome?.groups.map(\.name), ["Zeta", "Alpha"])

        model.scope = .all
        XCTAssertEqual(model.searchedLibraries, ["A", "B"])
        await eventually("Ergebnis aus beiden") { model.outcome?.groups.count == 4 }
        XCTAssertEqual(model.outcome?.groups.map(\.name), ["Gamma", "Beta", "Zeta", "Alpha"])
        XCTAssertEqual(model.outcome?.documentCount, 4)
        XCTAssertEqual(model.outcome?.pageCount, 8)
        XCTAssertEqual(model.outcome?.notSearched, 3)

        model.scope = .selection
        model.selection = .recent
        XCTAssertFalse(model.selectionIsLibrary)
        XCTAssertEqual(model.searchedLibraries, ["A", "B"])
    }

    /// Ein Dokument klappt auf alle Seiten auf; „weitere Dokumente“ zeigt 50 mehr.
    func testExpandAndMoreDocuments() async {
        let index = source.add("A")
        index.set((0..<60).map { (path: "Dok \($0).pdf", pages: $0 == 0 ? Array(0..<5) : [0]) })
        let model = LibrarySearchModel(source: source)
        model.selection = .library("A")
        model.text = "wort"
        await eventually("erste 50") { model.outcome?.groups.count == 50 }
        XCTAssertEqual(model.outcome?.documentCount, 60)
        let group = try? XCTUnwrap(model.outcome?.groups.first)
        guard let group else { return }
        XCTAssertEqual(model.pages(of: group).count, 3)
        model.expand(group)
        await eventually("aufgeklappt") { model.pages(of: group).count == 5 }

        model.showMoreDocuments()
        await eventually("alle 60") { model.outcome?.groups.count == 60 }
        XCTAssertEqual(model.pages(of: group).count, 5, "bleibt aufgeklappt")

        model.text = "anders"
        await eventually("neues Ergebnis") { index.queries.last == "anders" && model.outcome?.groups.count == 50 }
        XCTAssertEqual(model.pages(of: group).count, 3, "neuer Text klappt zu")
    }

    /// Solange ein Index liest, sucht das Modell neu; die Wahl bleibt bei gleichem Dokument
    /// und gleicher Seite.
    func testBusyIndexSearchesAgainAndKeepsTheChoice() async {
        let index = source.add("A")
        index.setProgress(IndexProgress(indexed: 0, pending: 3, busy: true))
        let model = LibrarySearchModel(source: source)
        model.selection = .library("A")
        model.text = "wort"
        await eventually("leeres Ergebnis") { model.outcome != nil }
        XCTAssertEqual(model.outcome?.groups, [])
        XCTAssertEqual(model.outcome?.busy, true)
        XCTAssertEqual(model.outcome?.indexed, 0)

        index.set([(path: "a.pdf", pages: [1, 2]), (path: "b.pdf", pages: [4])])
        await eventually("Treffer nach dem Lesen", within: 4) { model.outcome?.groups.count == 2 }
        guard let group = model.outcome?.groups.first(where: { $0.hits.path == "a.pdf" }) else {
            return XCTFail("a.pdf fehlt")
        }
        model.choose(group, FakeSearchIndex.hit(2))
        index.setProgress(IndexProgress(indexed: 3))
        index.set([(path: "b.pdf", pages: [4, 5, 6]), (path: "a.pdf", pages: [1, 2])])
        await eventually("neue Reihenfolge", within: 4) { model.outcome?.groups.first?.hits.path == "b.pdf" }
        XCTAssertEqual(model.chosen?.group.hits.path, "a.pdf")
        XCTAssertEqual(model.chosen?.hit.page, 2)
        XCTAssertEqual(model.outcome?.busy, false)
    }

    /// Nach „Laden“ sucht das Modell weiter, bis die Dateien da sind, und zeigt dann ihre
    /// Treffer, ohne neue Eingabe.
    func testSearchesAgainWhileFilesArrive() async {
        let index = source.add("A")
        index.set([(path: "a.pdf", pages: [1])], notSearched: 2)
        let model = LibrarySearchModel(source: source)
        model.selection = .library("A")
        model.text = "wort"
        await eventually("erstes Ergebnis") { model.outcome?.notSearched == 2 }
        let searches = index.queries.count

        source.loading = ["A"]
        model.refresh()
        await eventually("sofort neu gesucht") { index.queries.count > searches }
        index.set([(path: "a.pdf", pages: [1]), (path: "geladen.pdf", pages: [3])])
        source.loading = []
        await eventually("Treffer der geladenen Datei", within: 4) { model.outcome?.groups.count == 2 }
        XCTAssertEqual(model.outcome?.notSearched, 0)
    }

    /// Ein aufgeklapptes Dokument bleibt aufgeklappt, während der Index noch liest.
    func testExpandedStaysWhileTheIndexReads() async {
        let index = source.add("A")
        index.setProgress(IndexProgress(indexed: 1, pending: 2, busy: true))
        index.set([(path: "a.pdf", pages: Array(0..<6))])
        let model = LibrarySearchModel(source: source)
        model.selection = .library("A")
        model.text = "wort"
        await eventually("Ergebnis") { model.outcome?.groups.count == 1 }
        guard let group = model.outcome?.groups.first else { return XCTFail("kein Dokument") }
        model.expand(group)
        await eventually("aufgeklappt") { model.pages(of: group).count == 6 }
        let searches = index.queries.count
        await eventually("zwei weitere Suchen", within: 6) { index.queries.count >= searches + 2 }
        XCTAssertEqual(model.pages(of: group).count, 6)
        index.setProgress(IndexProgress(indexed: 3))
    }

    /// Bei mehreren Bibliotheken fehlt bei Gleichstand an der Grenze kein Dokument: Gekürzt
    /// wird wie im Index nach Pfad, gezeigt nach Name.
    func testCutOfSeveralLibrariesFollowsTheIndex() async {
        let first = source.add("A")
        let second = source.add("B")
        // A hat 60 Dokumente mit je einer Seite, der Index liefert die ersten 50 nach Pfad;
        // zusammen mit „Zwei“ aus B bleiben die ersten 49 davon.
        first.set((0..<60).map { (path: "a-\(String(format: "%02d", $0)).pdf", pages: [0]) })
        second.set([(path: "Zwei.pdf", pages: [0, 1])])
        let model = LibrarySearchModel(source: source)
        model.selection = .recent
        model.text = "wort"
        await eventually("Ergebnis") { model.outcome?.groups.count == 50 }
        let names = model.outcome?.groups.map(\.name) ?? []
        XCTAssertEqual(names.first, "Zwei")
        XCTAssertEqual(names.dropFirst().first, "a-00")
        XCTAssertEqual(names.last, "a-48")
        XCTAssertEqual(model.outcome?.documentCount, 61)
    }

    /// Angehalten sucht das Modell nicht weiter; `resume` sucht wieder.
    func testStopEndsTheLoopAndResumeSearchesAgain() async {
        let index = source.add("A")
        index.setProgress(IndexProgress(indexed: 0, pending: 1, busy: true))
        let model = LibrarySearchModel(source: source)
        model.selection = .library("A")
        model.text = "wort"
        await eventually("Ergebnis") { model.outcome != nil }
        model.stop()
        let searches = index.queries.count
        try? await Task.sleep(for: .milliseconds(2500))
        XCTAssertEqual(index.queries.count, searches, "keine Suche nach dem Anhalten")
        model.resume()
        await eventually("wieder gesucht") { index.queries.count > searches }
        index.setProgress(IndexProgress(indexed: 1))
    }

    /// Ein Fehler des Index steht als Meldung da.
    func testFailureIsReported() async {
        let index = source.add("A")
        index.fail(.other("kaputt"))
        let model = LibrarySearchModel(source: source)
        model.selection = .library("A")
        model.text = "wort"
        await eventually("Meldung") { model.error != nil }
        XCTAssertEqual(model.error, LibrarySearchModel.message(.other("kaputt")))
        XCTAssertNil(model.outcome)
    }
}
