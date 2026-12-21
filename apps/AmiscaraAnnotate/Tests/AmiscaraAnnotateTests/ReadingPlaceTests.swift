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

/// Eine Bibliothek, in der jede Datei liegt; ihr Store entsteht ohne Begleitordner erst mit
/// `create`, wie bei `FakeLibraries`.
@MainActor
final class AnyFolderLibraries: MarkupLibraries {
    let store = FakeMarkupStore()
    var exists = true
    private(set) var opened: [Bool] = []

    func markupPlace(of url: URL) -> MarkupPlace {
        .library(id: "lib", path: url.lastPathComponent)
    }

    func markupStore(for place: MarkupPlace, create: Bool) async throws(MarkupFailure) -> (any MarkupStore)? {
        guard case .library = place else { throw .notMarkable }
        opened.append(create)
        guard exists || create else { return nil }
        exists = true
        return store
    }

    func markupsChanged() {}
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

    // MARK: Lesestelle über alle Geräte (#40)

    private func model(_ store: MemoryReadingStore, libraries: AnyFolderLibraries) -> DocumentModel {
        DocumentModel(
            session: .success(FakeOpener()), passwordStore: MemoryPasswordStore(), readingStore: store,
            markupLibraries: libraries)
    }

    private func news(page: Int, offset: CGFloat = 0.5, own: Bool = false, time: UInt64 = 1) -> SyncedReadingPlace {
        SyncedReadingPlace(
            page: page, offset: offset, mode: .continuous, device: own ? "dieses" : "mac", own: own,
            deviceName: "Mac", timeMs: time)
    }

    /// Wartet, bis `condition` gilt, höchstens drei Sekunden.
    private func eventually(
        _ condition: @autoclosure () -> Bool, file: StaticString = #filePath, line: UInt = #line
    ) async {
        let deadline = ContinuousClock.now + .seconds(3)
        while ContinuousClock.now < deadline {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(2))
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }

    /// Die Stelle eines anderen Geräts wird angeboten; „Weiterlesen“ springt auf ihre Seite
    /// an die Stelle in der Seite, danach kommt sie nicht wieder.
    func testOfferOfAnotherDeviceJumpsThere() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        libraries.store.reading = news(page: 16, offset: 0.5)
        let model = model(MemoryReadingStore(), libraries: libraries)
        await model.open(file)
        await eventually(model.markups.readingOffer != nil)
        XCTAssertEqual(model.markups.readingOffer?.page, 16)
        XCTAssertEqual(model.currentPage, 0, "das Dokument bleibt an der eigenen Stelle")

        model.markups.continueReading()
        XCTAssertEqual(model.navigation?.action, .follow(CanvasLocation(page: 16, top: 0.5 * 792)))
        XCTAssertNil(model.markups.readingOffer)
    }

    /// Kein Angebot auf derselben Seite und für die eigene Stelle, wenn dieses Gerät die
    /// Datei am Pfad kannte; ohne gemerkte Stelle (umbenannt) wird die eigene angeboten.
    func testNoOfferOnTheSamePageOrForTheOwnKnownPlace() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        let store = MemoryReadingStore()
        let path = file.standardizedFileURL.path
        store.save(ReadingPlace(page: 7, offset: 0, settings: ViewSettings()), for: path, wait: true)

        libraries.store.reading = news(page: 7)
        let same = model(store, libraries: libraries)
        await same.open(file)
        await eventually(same.markups.readingNews != nil)
        XCTAssertNil(same.markups.readingOffer, "dieselbe Seite")
        same.currentPage = 9
        XCTAssertEqual(same.markups.readingOffer?.page, 7, "auf einer anderen Seite schon")

        libraries.store.reading = news(page: 15, own: true)
        let own = model(store, libraries: libraries)
        await own.open(file)
        await eventually(own.markups.readingNews != nil)
        XCTAssertNil(own.markups.readingOffer)

        let renamed = model(MemoryReadingStore(), libraries: libraries)
        await renamed.open(file)
        await eventually(renamed.markups.readingOffer != nil)
        XCTAssertEqual(renamed.markups.readingOffer?.page, 15)
    }

    /// Ausgeblendet bleibt die Stelle weg, bis eine neuere kommt.
    func testDismissedOfferComesBackOnlyWhenNewer() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        libraries.store.reading = news(page: 12)
        let model = model(MemoryReadingStore(), libraries: libraries)
        await model.open(file)
        await eventually(model.markups.readingOffer != nil)
        model.markups.dismissReadingOffer()
        XCTAssertNil(model.markups.readingOffer)

        model.markups.reload()
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertNil(model.markups.readingOffer, "dieselbe Stelle")

        libraries.store.reading = news(page: 14, time: 2)
        model.markups.reload()
        await eventually(model.markups.readingOffer?.page == 14)
    }

    /// Die erste Meldung nach dem Öffnen, an der Stelle, an der das Dokument steht, schreibt
    /// nichts: Ein umbenanntes Dokument behält das Angebot seiner eigenen Stelle, bis der
    /// Nutzer sich bewegt (#40).
    func testOpeningAloneWritesNothing() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        libraries.store.reading = news(page: 15, own: true)
        let model = model(MemoryReadingStore(), libraries: libraries)
        await model.open(file)
        await eventually(model.markups.readingOffer != nil)
        guard let document = model.document else { return XCTFail("kein Dokument") }
        model.positionChanged(page: 0, offset: 0, from: document)
        try? await Task.sleep(for: DocumentModel.saveDelay + .milliseconds(200))
        model.flush()
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(libraries.store.readingCalls.isEmpty)
        XCTAssertEqual(model.markups.readingOffer?.page, 15)

        // Erst eine Bewegung schreibt, danach ist die eigene Stelle bekannt.
        model.positionChanged(page: 2, offset: 0, from: document)
        model.flush()
        await eventually(libraries.store.readingCalls == ["reading 2 final"])
    }

    /// Eine Stelle, die vor dem Abgleich nur in `reading.json` stand, kommt beim Verlassen
    /// einmal ins Log, auch ohne Bewegung; aber nicht, wenn schon ein Gerät eine Lesestelle hat.
    func testAnUnmovedStoredPlaceIsPublishedOnlyWithoutAnyPosition() async {
        let path = file.standardizedFileURL.path
        for foreign in [false, true] {
            let libraries = AnyFolderLibraries()
            libraries.store.state = .document
            libraries.store.reading = foreign ? news(page: 30) : nil
            let store = MemoryReadingStore()
            store.save(ReadingPlace(page: 7, offset: 0, settings: ViewSettings()), for: path, wait: true)
            let model = model(store, libraries: libraries)
            await model.open(file)
            await eventually(model.markups.availability == .ready)
            if foreign { await eventually(model.markups.readingNews != nil) }
            guard let document = model.document else { return XCTFail("kein Dokument") }
            model.positionChanged(page: 7, offset: 0, from: document)
            model.flush()
            try? await Task.sleep(for: .milliseconds(100))
            XCTAssertEqual(libraries.store.readingCalls, ["reading 7 final unmoved"], "fremd: \(foreign)")
            XCTAssertEqual(libraries.store.reading?.page, foreign ? 30 : 7, "der Kern entscheidet")
        }
    }

    /// Begrenzt die Scroll-Ansicht die gemerkte Stelle (am Ende des Dokuments), gilt die erste
    /// Meldung als Stelle beim Öffnen: Sie ist keine Bewegung.
    func testTheFirstReportIsThePlaceOfOpening() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        let store = MemoryReadingStore()
        store.save(ReadingPlace(page: 19, offset: 0.9, settings: ViewSettings()), for: file.standardizedFileURL.path, wait: true)
        let model = model(store, libraries: libraries)
        await model.open(file)
        await eventually(model.markups.availability == .ready)
        guard let document = model.document else { return XCTFail("kein Dokument") }
        model.positionChanged(page: 19, offset: 0.4, from: document)
        model.flush()
        await eventually(libraries.store.readingCalls == ["reading 19 final unmoved"])

        // Beim Wechsel in den Hintergrund nach einer Bewegung sofort im Thread des Aufrufers.
        model.positionChanged(page: 18, offset: 0, from: document)
        model.flush(wait: true)
        XCTAssertEqual(libraries.store.readingCalls.last, "readingNow 18")
    }

    /// In der Doppelseite zählt die Seite daneben als gezeigt: kein Angebot für sie.
    func testTheOtherPageOfTheSpreadCountsAsShown() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        libraries.store.reading = news(page: 13)
        let model = DocumentModel(
            session: .success(FakeOpener()), settings: ViewSettings(mode: .twoPages, coverAlone: false),
            passwordStore: MemoryPasswordStore(), readingStore: MemoryReadingStore(), markupLibraries: libraries)
        await model.open(file, page: 12, settings: ViewSettings(mode: .twoPages, coverAlone: false))
        await eventually(model.markups.readingNews != nil)
        XCTAssertEqual(model.currentPage, 12)
        XCTAssertNil(model.markups.readingOffer)
        model.currentPage = 14
        XCTAssertEqual(model.markups.readingOffer?.page, 13)

        // Der Wechsel der Ansicht zählt ebenso: fortlaufend auf Seite 12 ist 13 nicht zu sehen.
        model.currentPage = 12
        XCTAssertNil(model.markups.readingOffer)
        model.settings.mode = .continuous
        XCTAssertEqual(model.markups.readingOffer?.page, 13)
        model.settings.mode = .twoPages
        XCTAssertNil(model.markups.readingOffer)
    }

    /// Weitergeblättert ist die Auswahl weg, damit keine Taste einer Seite gilt, die nicht zu
    /// sehen ist; fortlaufend bleibt sie.
    func testFlippingDropsTheSelection() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        for (mode, keeps) in [(ViewSettings(mode: .singlePage), false), (ViewSettings(mode: .continuous), true)] {
            let model = DocumentModel(
                session: .success(FakeOpener()), settings: mode, passwordStore: MemoryPasswordStore(),
                readingStore: MemoryReadingStore(), markupLibraries: libraries)
            await model.open(file, page: 0, settings: mode)
            await eventually(model.markups.availability == .ready)
            model.markups.perform(.select(page: 0, range: 2..<5))
            XCTAssertEqual(model.markups.selection?.range, 2..<5)
            model.currentPage = 1
            XCTAssertEqual(model.markups.selection != nil, keeps)
            // Ein Schritt, der beim Blättern noch läuft, kommt nicht mehr auf der alten Seite an.
            model.markups.clearSelection()
            model.markups.extendSelection(.character(forward: true))
            model.currentPage = 0
            await model.markups.finishCaretSteps()
            XCTAssertEqual(model.markups.selection != nil, keeps)
        }
    }

    /// Öffnet das Dokument an einem Treffer, ist die Stelle beim Öffnen keine Lesestelle:
    /// unbewegt verlassen schreibt nichts (#40).
    func testOpeningAtASearchHitWritesNothingUnmoved() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        let store = MemoryReadingStore()
        store.save(ReadingPlace(page: 2, offset: 0, settings: ViewSettings()), for: file.standardizedFileURL.path, wait: true)
        let model = model(store, libraries: libraries)
        await model.open(file, target: SearchTarget(page: 9, charStart: 0, charCount: 4))
        await eventually(model.markups.availability == .ready)
        guard let document = model.document else { return XCTFail("kein Dokument") }
        model.positionChanged(page: 9, offset: 0, from: document)
        model.flush()
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(libraries.store.readingCalls.isEmpty)
    }

    /// Eine Ansicht einer neueren Version: der Sprung geht nur auf die Seite.
    func testUnknownViewJumpsToThePageOnly() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        var unknown = news(page: 5, offset: 0.6)
        unknown.mode = nil
        libraries.store.reading = unknown
        let model = model(MemoryReadingStore(), libraries: libraries)
        await model.open(file)
        await eventually(model.markups.readingOffer != nil)
        model.markups.continueReading()
        XCTAssertEqual(model.navigation?.action, .follow(CanvasLocation(page: 5, top: nil)))
    }

    /// Ausgeblendet zählt Gerät und Zeit, nicht der Name: kommt der Name des Geräts später
    /// an, bleibt dieselbe Stelle ausgeblendet.
    func testDismissedOfferStaysHiddenWhenTheDeviceGetsItsName() async {
        let libraries = AnyFolderLibraries()
        libraries.store.state = .document
        var unnamed = news(page: 12)
        unnamed.deviceName = "Gerät"
        libraries.store.reading = unnamed
        let model = model(MemoryReadingStore(), libraries: libraries)
        await model.open(file)
        await eventually(model.markups.readingOffer != nil)
        model.markups.dismissReadingOffer()
        libraries.store.reading = news(page: 12)
        model.markups.reload()
        await eventually(model.markups.readingNews?.deviceName == "Mac")
        XCTAssertNil(model.markups.readingOffer)
    }

    /// Die gemeldete Stelle geht nach der Pause an die Markierungen, beim Schließen als
    /// letzte; die erste Seite allein legt keinen Begleitordner an, eine spätere schon.
    func testSavingPassesThePlaceToTheMarkups() async {
        let libraries = AnyFolderLibraries()
        libraries.exists = false
        let model = model(MemoryReadingStore(), libraries: libraries)
        await model.open(file)
        guard let document = model.document else { return XCTFail("kein Dokument") }
        // Die erste Meldung ist die Stelle beim Öffnen, die zweite eine Bewegung auf Seite 1.
        model.positionChanged(page: 0, offset: 0, from: document)
        model.positionChanged(page: 0, offset: 0.3, from: document)
        try? await Task.sleep(for: DocumentModel.saveDelay + .milliseconds(200))
        model.flush()
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(libraries.opened.contains(true), "Seite 1 legt nichts an")
        XCTAssertTrue(libraries.store.readingCalls.isEmpty)

        model.positionChanged(page: 3, offset: 0.25, from: document)
        await eventually(libraries.store.readingCalls == ["reading 3 on"])
        XCTAssertTrue(libraries.opened.contains(true))
        // Die eigene Stelle ist jetzt die jüngste: kein Angebot.
        await eventually(model.markups.readingNews?.page == 3)
        XCTAssertNil(model.markups.readingOffer)

        model.close()
        await eventually(libraries.store.readingCalls == ["reading 3 on", "reading 3 final"])
    }

    /// Eine späte Meldung eines vorigen Dokuments zählt nicht.
    func testLateReportOfOldDocumentIsIgnored() async {
        let store = MemoryReadingStore()
        let model = model(store)
        await model.open(file)
        model.positionChanged(page: 3, offset: 0.5, from: FakeRenderer(pages: 20))
        XCTAssertEqual(model.start?.page, 0)
    }

    /// „Erste Seite scharf“ schreibt einmal je Öffnen, nur für das offene Dokument und nicht
    /// nach dem Schließen (#52).
    func testFirstPageSharpOnlyForTheOpenDocument() async {
        let model = model(MemoryReadingStore())
        await model.open(file)
        guard let document = model.document else { return XCTFail("kein Dokument") }
        XCTAssertFalse(model.firstPageSharp(from: FakeRenderer(pages: 1)), "Meldung eines anderen Dokuments")
        XCTAssertTrue(model.firstPageSharp(from: document))
        XCTAssertFalse(model.firstPageSharp(from: document), "nur einmal je Öffnen")

        await model.open(file)
        guard let again = model.document else { return XCTFail("kein Dokument") }
        model.close()
        XCTAssertFalse(model.firstPageSharp(from: again), "nach dem Schließen")
    }
}
