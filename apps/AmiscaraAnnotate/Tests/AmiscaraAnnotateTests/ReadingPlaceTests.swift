import CoreGraphics
import XCTest

final class ReadingPlaceTests: XCTestCase {
    private func place(page: Int, offset: CGFloat, zoom: ZoomMode = .fitWidth) -> ReadingPlace {
        ReadingPlace(page: page, offset: offset, settings: ViewSettings(mode: .twoPages, coverAlone: false, zoom: zoom))
    }

    /// Eine gültige Stelle bleibt, wie sie ist.
    func testValidPlaceStays() {
        let valid = place(page: 3, offset: 0.4, zoom: .free(1.5))
        XCTAssertEqual(valid.clamped(pageCount: 10), valid)
    }

    /// Hat das Dokument weniger Seiten als gemerkt, gilt die letzte; ohne Seiten die erste.
    func testPageStaysInDocument() {
        XCTAssertEqual(place(page: 40, offset: 0.2).clamped(pageCount: 10).page, 9)
        XCTAssertEqual(place(page: -1, offset: 0.2).clamped(pageCount: 10).page, 0)
        XCTAssertEqual(place(page: 5, offset: 0.2).clamped(pageCount: 0).page, 0)
    }

    /// Die Stelle in der Seite bleibt in 0…1, nicht endlich wird sie 0.
    func testOffsetInRange() {
        XCTAssertEqual(place(page: 0, offset: -0.5).clamped(pageCount: 1).offset, 0)
        XCTAssertEqual(place(page: 0, offset: 1.5).clamped(pageCount: 1).offset, 1)
        XCTAssertEqual(place(page: 0, offset: .nan).clamped(pageCount: 1).offset, 0)
    }

    /// Ein freier Zoom kommt in die Grenzen des Zooms, Ansicht und Deckblatt bleiben.
    func testFreeZoomInRange() {
        let clamped = place(page: 0, offset: 0, zoom: .free(20)).clamped(pageCount: 1)
        XCTAssertEqual(clamped.settings.zoom, .free(8))
        XCTAssertEqual(clamped.settings.mode, .twoPages)
        XCTAssertFalse(clamped.settings.coverAlone)
        XCTAssertEqual(place(page: 0, offset: 0, zoom: .free(.nan)).clamped(pageCount: 1).settings.zoom, .free(1))
        XCTAssertEqual(place(page: 0, offset: 0, zoom: .fitPage).clamped(pageCount: 1).settings.zoom, .fitPage)
    }
}

/// Lesestellen im Speicher statt im Datenordner.
final class MemoryReadingStore: ReadingPlaceStore, @unchecked Sendable {
    private let lock = NSLock()
    private var places: [String: ReadingPlace] = [:]

    func position(for path: String) -> ReadingPlace? { lock.withLock { places[path] } }
    func save(_ place: ReadingPlace, for path: String, wait: Bool) { lock.withLock { places[path] = place } }
    func waitForPendingSaves() {}
}

@MainActor
final class DocumentModelReadingTests: XCTestCase {
    private var folder: URL!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data("%PDF".utf8).write(to: folder.appendingPathComponent("a.pdf"))
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private var file: URL { folder.appendingPathComponent("a.pdf") }

    private func model(_ store: MemoryReadingStore) -> DocumentModel {
        DocumentModel(session: .success(FakeOpener()), passwordStore: MemoryPasswordStore(), readingStore: store)
    }

    /// Eine neu gewählte Datei öffnet an der gemerkten Stelle samt Ansicht und Zoom, und
    /// eine gemeldete Stelle wird beim Schließen gemerkt.
    func testOpenRestoresAndCloseSaves() async {
        let store = MemoryReadingStore()
        let path = file.standardizedFileURL.path
        let saved = ReadingPlace(
            page: 12, offset: 0.4, settings: ViewSettings(mode: .twoPages, coverAlone: false, zoom: .free(1.5)))
        store.save(saved, for: path, wait: true)

        let model = model(store)
        await model.open(file)
        XCTAssertEqual(model.currentPage, 12)
        XCTAssertEqual(model.settings, saved.settings)
        XCTAssertEqual(model.start?.page, 12)
        XCTAssertEqual(model.start?.offset, 0.4)

        guard let document = model.document else { return XCTFail("kein Dokument") }
        model.positionChanged(page: 15, offset: 0.25, from: document)
        model.userZoomed(2)
        model.close()
        XCTAssertEqual(
            store.position(for: path),
            ReadingPlace(page: 15, offset: 0.25, settings: ViewSettings(mode: .twoPages, coverAlone: false, zoom: .free(2))))
    }

    /// Mit Vorgabe (Wiederherstellen eines Tabs) gelten deren Seite und Ansicht; die Stelle in
    /// der Seite kommt nur von derselben Seite. Ohne gemerkte Stelle beginnt es oben.
    func testExplicitPageWinsOverStoredPlace() async {
        let store = MemoryReadingStore()
        let path = file.standardizedFileURL.path
        store.save(ReadingPlace(page: 5, offset: 0.6, settings: ViewSettings(mode: .singlePage)), for: path, wait: true)

        let same = model(store)
        await same.open(file, page: 5, settings: ViewSettings())
        XCTAssertEqual(same.settings, ViewSettings())
        XCTAssertEqual(same.start?.page, 5)
        XCTAssertEqual(same.start?.offset, 0.6)

        let other = model(store)
        await other.open(file, page: 8, settings: ViewSettings())
        XCTAssertEqual(other.start?.page, 8)
        XCTAssertEqual(other.start?.offset, 0)

        // Eine Stelle in Höhen der Seite gilt nicht für die horizontale Ansicht (Breiten).
        let sideways = model(store)
        await sideways.open(file, page: 5, settings: ViewSettings(mode: .continuousHorizontal))
        XCTAssertEqual(sideways.start?.page, 5)
        XCTAssertEqual(sideways.start?.offset, 0)

        let empty = model(MemoryReadingStore())
        await empty.open(file)
        XCTAssertEqual(empty.currentPage, 0)
        XCTAssertEqual(empty.start?.offset, 0)
    }

    /// Ein Treffer der Suche geht der Lesestelle vor: seine Seite, knapp über ihm, Ansicht
    /// und Zoom aus der Lesestelle, der Treffer markiert.
    func testSearchTargetWinsOverStoredPlace() async {
        let store = MemoryReadingStore()
        let path = file.standardizedFileURL.path
        let stored = ViewSettings(mode: .singlePage, coverAlone: false, zoom: .free(1.5))
        store.save(ReadingPlace(page: 0, offset: 0.2, settings: stored), for: path, wait: true)

        let model = model(store)
        await model.open(file, target: SearchTarget(page: 4, charStart: 3, charCount: 5))
        XCTAssertEqual(model.currentPage, 4)
        XCTAssertEqual(model.settings, stored)
        XCTAssertEqual(model.start?.page, 4)
        // Oberkante 396 minus 24 Punkte Abstand, in Höhen der Seite (792).
        XCTAssertEqual(model.start?.offset ?? -1, (396 - DocumentModel.hitMargin) / 792, accuracy: 0.0001)
        XCTAssertEqual(
            model.highlight, PageHighlight(page: 4, rects: [CGRect(x: 102, y: 396, width: 50, height: 12)]))
    }

    /// Fortlaufend horizontal misst die Stelle entlang der Leserichtung: 24 Punkte links
    /// vom Treffer, in Breiten der Seite; die Lesestelle dieser Ansicht bleibt gültig.
    func testSearchTargetInHorizontalViewUsesTheLeftEdge() async {
        let store = MemoryReadingStore()
        let path = file.standardizedFileURL.path
        let stored = ViewSettings(mode: .continuousHorizontal, coverAlone: false, zoom: .fitPage)
        store.save(ReadingPlace(page: 1, offset: 0.3, settings: stored), for: path, wait: true)

        let model = model(store)
        await model.open(file, target: SearchTarget(page: 6, charStart: 8, charCount: 3))
        XCTAssertEqual(model.currentPage, 6)
        XCTAssertEqual(model.settings, stored)
        // Linke Kante 72 + 8 * 10 = 152, minus 24 Punkte, in Breiten der Seite (612).
        XCTAssertEqual(model.start?.page, 6)
        XCTAssertEqual(model.start?.offset ?? -1, (152 - DocumentModel.hitMargin) / 612, accuracy: 0.0001)
        XCTAssertEqual(
            model.highlight, PageHighlight(page: 6, rects: [CGRect(x: 152, y: 396, width: 30, height: 12)]))

        // Die gemeldete Stelle wird mit der horizontalen Ansicht gemerkt.
        guard let document = model.document else { return XCTFail("kein Dokument") }
        model.positionChanged(page: 6, offset: 0.2, from: document)
        model.close()
        XCTAssertEqual(store.position(for: path), ReadingPlace(page: 6, offset: 0.2, settings: stored))
    }

    /// Ohne Lesestelle öffnet ein Treffer in der Ansicht der Hälfte mit ihrem Standardzoom.
    func testSearchTargetWithoutStoredPlaceKeepsTheView() async {
        let model = DocumentModel(
            session: .success(FakeOpener()), settings: ViewSettings(mode: .twoPages, coverAlone: true, zoom: .free(2)),
            passwordStore: MemoryPasswordStore(), readingStore: MemoryReadingStore())
        await model.open(file, target: SearchTarget(page: 2, charStart: 0, charCount: 4))
        XCTAssertEqual(model.currentPage, 2)
        XCTAssertEqual(model.settings.mode, .twoPages)
        XCTAssertEqual(model.settings.zoom, ViewSettings.defaultZoom(for: .twoPages))
        XCTAssertEqual(model.highlight?.page, 2)
    }

    /// Die Markierung geht mit einem anderen Dokument und beim Schließen; ohne Rechtecke
    /// öffnet der Treffer oben auf seiner Seite und markiert nichts.
    func testHighlightEndsWithOtherDocumentAndClose() async throws {
        let other = folder.appendingPathComponent("b.pdf")
        try Data("%PDF".utf8).write(to: other)
        let model = model(MemoryReadingStore())
        await model.open(file, target: SearchTarget(page: 1, charStart: 0, charCount: 4))
        XCTAssertNotNil(model.highlight)
        await model.open(other)
        XCTAssertNil(model.highlight)

        await model.open(file, target: SearchTarget(page: 1, charStart: 0, charCount: 0))
        XCTAssertNil(model.highlight)
        XCTAssertEqual(model.start?.page, 1)
        XCTAssertEqual(model.start?.offset, 0)

        await model.open(file, target: SearchTarget(page: 1, charStart: 0, charCount: 4))
        model.close()
        XCTAssertNil(model.highlight)
    }

    /// Eine späte Meldung eines vorigen Dokuments zählt nicht.
    func testLateReportOfOldDocumentIsIgnored() async {
        let store = MemoryReadingStore()
        let model = model(store)
        await model.open(file)
        model.positionChanged(page: 3, offset: 0.5, from: FakeRenderer(pages: 20))
        XCTAssertEqual(model.start?.page, 0)
    }
}
