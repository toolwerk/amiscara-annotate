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

    /// Eine späte Meldung eines vorigen Dokuments zählt nicht.
    func testLateReportOfOldDocumentIsIgnored() async {
        let store = MemoryReadingStore()
        let model = model(store)
        await model.open(file)
        model.positionChanged(page: 3, offset: 0.5, from: FakeRenderer(pages: 20))
        XCTAssertEqual(model.start?.page, 0)
    }
}
