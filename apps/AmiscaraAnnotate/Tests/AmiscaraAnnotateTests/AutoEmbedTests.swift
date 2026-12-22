import Foundation
import XCTest

/// Was die Attrappe des Stores vom Einbetten nicht braucht.
extension FakeMarkupStore: PDFEmbedder {
    func embedInfo(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, source: String, inLibrary: Bool
    ) async throws(MarkupFailure) -> EmbedInfo {
        EmbedInfo(writable: true, thisDevice: true, hasEmbedDevice: true, inLibrary: inLibrary, autoEmbed: autoEmbedOn ?? false)
    }
    func embedCopy(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, source: String, target: String,
        allowSigned: Bool
    ) async throws(MarkupFailure) -> Int { throw .notMarkable }
    func embedOriginal(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> Int
    { throw .notMarkable }
    func undoEmbedding(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> EmbedUndone { .nothing }
    func canUndoEmbedding(of ref: any MarkupDocumentRef) async -> Bool { false }
}

/// Der Schalter „Beim Schließen automatisch einbetten“ im Dialog (#49).
@MainActor
final class AutoEmbedSwitchTests: XCTestCase {
    private func model(
        _ info: EmbedInfo, switchAutoEmbed: @escaping @MainActor (Bool) async throws(MarkupFailure) -> Void
    ) -> EmbedModel {
        EmbedModel(
            info: info, fileName: "Skript.pdf",
            embed: { _, _ throws(MarkupFailure) -> EmbedResult in .nothing },
            switchDevice: { () throws(MarkupFailure) -> EmbedInfo in info }, switchAutoEmbed: switchAutoEmbed)
    }

    func testOnlyTheEmbeddingDeviceOffersTheSwitch() async {
        var set: [Bool] = []
        let mine = model(EmbedInfo(thisDevice: true, inLibrary: true)) { on throws(MarkupFailure) in set.append(on) }
        XCTAssertTrue(mine.canSetAutoEmbed)
        XCTAssertFalse(mine.info.autoEmbed, "Standard ist aus")
        await mine.setAutoEmbed(true)
        XCTAssertTrue(mine.info.autoEmbed)
        await mine.setAutoEmbed(true)
        XCTAssertEqual(set, [true], "derselbe Wert schreibt nichts")

        for info in [EmbedInfo(inLibrary: true), EmbedInfo(), EmbedInfo(thisDevice: true)] {
            let other = model(info) { on throws(MarkupFailure) in set.append(on) }
            XCTAssertFalse(other.canSetAutoEmbed)
            await other.setAutoEmbed(true)
        }
        XCTAssertEqual(set, [true])
    }

    func testAFailureKeepsTheOldValue() async {
        let failing = model(EmbedInfo(thisDevice: true, inLibrary: true)) { _ throws(MarkupFailure) in
            throw .failed("voll")
        }
        await failing.setAutoEmbed(true)
        XCTAssertFalse(failing.info.autoEmbed)
        XCTAssertEqual(failing.message, MarkupFailure.failed("voll").settingMessage)
        XCTAssertFalse(failing.busy)
    }
}

/// Wann das Schließen eines Dokuments einbettet (#49); ob die Bibliothek es verlangt und was ins
/// PDF kommt, prüfen die Tests von `annotate-core`.
@MainActor
final class AutoEmbedTests: XCTestCase {
    private var folder: URL!
    private var opener: FakeOpener!
    private var libraries: AnyFolderLibraries!
    private var embedder: AutoEmbedder!
    private var store: FakeMarkupStore { libraries.store }

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for name in ["a.pdf", "b.pdf"] { try Data("%PDF".utf8).write(to: url(name)) }
        opener = FakeOpener()
        libraries = AnyFolderLibraries()
        libraries.store.state = .document
        embedder = AutoEmbedder()
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func url(_ name: String) -> URL { folder.appendingPathComponent(name) }

    private func half(_ name: String = "a.pdf") async -> DocumentModel {
        let model = DocumentModel(
            session: .success(opener), passwordStore: MemoryPasswordStore(), readingStore: MemoryReadingStore(),
            markupLibraries: libraries, autoEmbedder: embedder)
        await model.open(url(name))
        await loaded(model)
        return model
    }

    private func loaded(_ model: DocumentModel) async {
        for _ in 0..<200 where !model.canEmbed { try? await Task.sleep(for: .milliseconds(5)) }
        XCTAssertTrue(model.canEmbed)
    }

    /// Wartet, bis kein Lauf mehr offen ist.
    private func settle() async {
        for _ in 0..<400 where embedder.isRunning { try? await Task.sleep(for: .milliseconds(5)) }
        XCTAssertFalse(embedder.isRunning)
    }

    func testOnlyTheLastHalfShowingTheFileEmbeds() async {
        let left = await half()
        let right = await half()
        left.close()
        XCTAssertFalse(embedder.isRunning, "die andere Hälfte zeigt sie noch")
        right.close()
        XCTAssertTrue(embedder.isRunning)
        await settle()
        XCTAssertEqual(store.autoEmbeds.count, 1)
        right.close()
        XCTAssertFalse(embedder.isRunning, "schon geschlossen")
    }

    func testAnotherFileInTheHalfEmbedsButOpeningAgainDoesNot() async {
        let model = await half()
        await model.reopen()
        await loaded(model)
        XCTAssertFalse(embedder.isRunning)
        await model.open(url("b.pdf"))
        await settle()
        XCTAssertEqual(store.autoEmbeds.count, 1)
        await loaded(model)
        // Umziehen in ein anderes Fenster ist kein Schließen.
        model.close(moving: true)
        XCTAssertFalse(embedder.isRunning)
    }

    func testAFileOutsideTheDocumentsIsLeftAlone() async {
        store.state = .unknown
        let model = DocumentModel(
            session: .success(opener), passwordStore: MemoryPasswordStore(), readingStore: MemoryReadingStore(),
            markupLibraries: libraries, autoEmbedder: embedder)
        await model.open(url("a.pdf"))
        await model.markups.whenLoaded()
        model.close()
        XCTAssertFalse(embedder.isRunning)
    }

    func testOneRunPerFileAndTheOpenFileLoadsAgain() async throws {
        store.pauseAutoEmbed(.milliseconds(150))
        let first = await half()
        first.close()
        // Wieder geöffnet und geschlossen, während der erste Lauf noch schreibt.
        let second = await half()
        second.close()
        let third = await half()
        let before = await opener.opened.count
        await settle()
        XCTAssertEqual(store.autoEmbeds.count, 1)
        for _ in 0..<200 where await opener.opened.count == before { try await Task.sleep(for: .milliseconds(5)) }
        let after = await opener.opened.count
        XCTAssertEqual(after, before + 1, "die offene Hälfte lädt die neue Fassung")
        third.close(moving: true)
    }

    func testAFileRewrittenWhileItOpensLoadsAgain() async throws {
        let model = DocumentModel(
            session: .success(opener), passwordStore: MemoryPasswordStore(), readingStore: MemoryReadingStore(),
            autoEmbedder: embedder)
        await opener.hold()
        let opening = Task { await model.open(url("a.pdf")) }
        await opener.waitForHeld()
        NotificationCenter.default.post(
            name: DocumentModel.fileRewritten, object: url("a.pdf").standardizedFileURL.path)
        await opener.release()
        _ = await opening.value
        for _ in 0..<200 where await opener.opened.count < 2 { try await Task.sleep(for: .milliseconds(5)) }
        try await Task.sleep(for: .milliseconds(50))
        let opened = await opener.opened
        XCTAssertEqual(opened, ["a.pdf", "a.pdf"], "genau einmal neu")
    }

    func testQuittingEmbedsEachOpenFileOnceAndThenNoMore() async {
        let left = await half()
        let right = await half()
        let other = await half("b.pdf")
        NotificationCenter.default.post(name: AutoEmbedder.appWillQuit, object: nil)
        XCTAssertTrue(embedder.isRunning)
        XCTAssertNotNil(left.document, "die Hälften bleiben offen")
        await embedder.finishAll(timeout: .seconds(5))
        XCTAssertFalse(embedder.isRunning)
        XCTAssertEqual(store.autoEmbeds.count, 2)
        for model in [left, right, other] { model.close() }
        XCTAssertFalse(embedder.isRunning, "nach dem Warten beginnt keiner mehr")
    }

    func testQuittingWaitsOnlySoLong() async {
        store.pauseAutoEmbed(.milliseconds(500))
        let model = await half()
        model.close()
        await embedder.finishAll(timeout: .milliseconds(50))
        XCTAssertTrue(embedder.isRunning)
        await settle()
    }

    /// Eine Hälfte mit einer offenen Pop-up-Notiz, die schon im Log steht.
    private func halfWithNote() async throws -> DocumentModel {
        let model = await half()
        let markups = model.markups
        markups.tool = .note
        XCTAssertTrue(markups.tapped(page: 1, point: CGPoint(x: 300, y: 200), tolerance: 1, location: .zero))
        for _ in 0..<200 where markups.note == nil { try await Task.sleep(for: .milliseconds(5)) }
        markups.editNote("Kurz")
        for _ in 0..<200 where markups.markups.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        store.pauseWrites(Self.slowWrite)
        return model
    }

    /// Lang genug, dass ein Lauf, der nicht auf das Schreiben wartet, davor einbettet.
    private static let slowWrite: Duration = .milliseconds(150)

    /// Eine Hälfte mit einem offenen Textfeld, das schon im Log steht.
    private func halfWithTextBox() async throws -> DocumentModel {
        let model = await half()
        let markups = model.markups
        markups.tool = .textbox
        XCTAssertTrue(markups.tapped(page: 1, point: CGPoint(x: 100, y: 200), tolerance: 1, location: .zero))
        for _ in 0..<200 where markups.textBox == nil { try await Task.sleep(for: .milliseconds(5)) }
        markups.editText("Kurz")
        for _ in 0..<200 where markups.textBox?.markup == nil { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertNotNil(markups.textBox?.markup)
        store.pauseWrites(Self.slowWrite)
        return model
    }

    func testTheTextTypedLastIsWrittenBefore() async throws {
        let model = try await halfWithTextBox()
        model.markups.editText("Kurz vor dem Schließen")
        model.close()
        await settle()
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertTrue(before.contains("Kurz vor dem Schließen"), before)
        XCTAssertFalse(before.contains("textNow"), "über die Reihe, nicht an ihr vorbei: \(before)")
    }

    func testQuittingWritesTheOpenTextBoxBefore() async throws {
        let model = try await halfWithTextBox()
        model.markups.editText("Kurz vor dem Beenden")
        NotificationCenter.default.post(name: AutoEmbedder.appWillQuit, object: nil)
        await embedder.finishAll(timeout: .seconds(5))
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertTrue(before.contains("Kurz vor dem Beenden"), before)
        withExtendedLifetime(model) {}
    }

    /// Zeichnet `count` Striche, deren erster beim Schreiben angehalten wird.
    private func drawHeld(_ count: Int, in model: DocumentModel) async throws {
        model.markups.tool = .ink(.pen)
        store.holdInk()
        for index in 1...count {
            let points = [CGPoint(x: 100, y: 100 * index), CGPoint(x: 140, y: 100 * index)]
            model.markups.addInk(
                page: 0,
                stroke: InkStroke(
                    points: points.map { InkPoint(location: $0, pressure: 1, time: 0) }, width: 2, height: 2))
        }
        for _ in 0..<200 where store.inkWaitingCount == 0 { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(store.inkWaitingCount, 1)
    }

    /// Der Strich, der beim Schließen gerade geschrieben wird, und die dahinter (#328).
    func testEveryStrokeDrawnBeforeClosingIsEmbedded() async throws {
        let model = await half()
        try await drawHeld(3, in: model)
        model.close()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(store.autoEmbeds, [], "der Lauf wartet auf die Striche")
        store.releaseInk()
        await settle()
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertEqual(before.components(separatedBy: "ink 0").count - 1, 3, before)
    }

    /// Das Beenden wartet auch dann auf die Striche, wenn es nichts einzubetten gibt: hier ist
    /// die Datei noch kein Dokument (#328).
    func testQuittingWaitsForTheStrokesOfAFileWithoutEmbedding() async throws {
        store.state = .unknown
        let model = DocumentModel(
            session: .success(opener), passwordStore: MemoryPasswordStore(), readingStore: MemoryReadingStore(),
            markupLibraries: libraries, autoEmbedder: embedder)
        await model.open(url("a.pdf"))
        await model.markups.whenLoaded()
        try await drawHeld(2, in: model)
        NotificationCenter.default.post(name: AutoEmbedder.appWillQuit, object: nil)
        XCTAssertTrue(embedder.isRunning)
        store.releaseInk()
        await embedder.finishAll(timeout: .seconds(5))
        XCTAssertEqual(store.current.count, 2)
        XCTAssertEqual(store.autoEmbeds, [])
        withExtendedLifetime(model) {}
    }

    /// Ändert den wartenden ersten Strich (Farbe) und gibt ihn erst nach `finish` frei, das
    /// schließt oder beendet; das Einbetten wartet auf die Änderung (#337).
    private func changeWaitingStroke(_ finish: @MainActor (DocumentModel) -> Void) async throws {
        let model = await half()
        try await drawHeld(1, in: model)
        model.markups.tool = nil
        XCTAssertTrue(
            model.markups.openMenu(page: 0, point: CGPoint(x: 120, y: 100), tolerance: 2, location: .zero))
        let changed = Task { await model.markups.choose(color: MarkupColor.defaults[3]) }
        for _ in 0..<20 { await Task.yield() }
        store.pauseWrites(Self.slowWrite)
        finish(model)
        store.releaseInk()
        await embedder.finishAll(timeout: .seconds(5))
        await changed.value
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertTrue(before.contains("style "), before)
        withExtendedLifetime(model) {}
    }

    func testAChangeToAWaitingStrokeBeforeClosingIsEmbedded() async throws {
        try await changeWaitingStroke { $0.close() }
    }

    func testQuittingWaitsForAChangeToAWaitingStroke() async throws {
        try await changeWaitingStroke { _ in NotificationCenter.default.post(name: AutoEmbedder.appWillQuit, object: nil) }
    }

    /// Das Einbetten wartet auch auf eine Form, die beim Schließen noch geschrieben wird (#353).
    func testAShapeBeingWrittenBeforeClosingIsAwaited() async throws {
        let model = await half()
        store.holdAnswers()
        model.markups.tool = .shape(.arrow)
        XCTAssertTrue(
            model.markups.tapped(page: 0, point: CGPoint(x: 100, y: 100), tolerance: 1, location: .zero))
        for _ in 0..<200 where store.answersWaitingCount == 0 { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(store.answersWaitingCount, 1)
        model.close()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(store.autoEmbeds, [], "der Lauf wartet auf die Form")
        store.releaseAnswers()
        await settle()
        XCTAssertEqual(store.autoEmbeds.count, 1)
    }

    /// Wartet beim Schließen oder Beenden eine Form auf das Schreiben einer anderen, bettet der
    /// Lauf erst nach beiden ein (#355).
    private func embedTwoShapes(_ finish: @MainActor (DocumentModel) -> Void) async throws {
        let model = await half()
        store.holdAnswers()
        model.markups.tool = .shape(.arrow)
        XCTAssertTrue(
            model.markups.tapped(page: 0, point: CGPoint(x: 100, y: 100), tolerance: 1, location: .zero))
        for _ in 0..<200 where store.answersWaitingCount == 0 { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(store.answersWaitingCount, 1)
        model.markups.tool = .shape(.rect)
        XCTAssertTrue(
            model.markups.tapped(page: 0, point: CGPoint(x: 100, y: 300), tolerance: 1, location: .zero))
        for _ in 0..<200 where model.markups.tool != nil { try await Task.sleep(for: .milliseconds(5)) }
        finish(model)
        store.releaseAnswers()
        await embedder.finishAll(timeout: .seconds(5))
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertEqual(before.components(separatedBy: "shape 0").count - 1, 2, before)
        withExtendedLifetime(model) {}
    }

    func testAShapeWaitingBehindAnotherBeforeClosingIsEmbedded() async throws {
        try await embedTwoShapes { $0.close() }
    }

    func testQuittingWaitsForAShapeWaitingBehindAnother() async throws {
        try await embedTwoShapes { _ in NotificationCenter.default.post(name: AutoEmbedder.appWillQuit, object: nil) }
    }

    /// Radiert man einen Strich, der noch auf das Schreiben wartet, wartet das Einbetten auch auf
    /// das Löschen; sonst stünde er noch im PDF (#328).
    func testAWaitingStrokeErasedBeforeClosingIsNotEmbedded() async throws {
        let model = await half()
        try await drawHeld(2, in: model)
        model.markups.tool = .eraser
        model.markups.beginErase(page: 0, point: CGPoint(x: 120, y: 200), zoom: 1)
        let erased = Task { await model.markups.endErase() }
        for _ in 0..<20 { await Task.yield() }
        store.pauseWrites(Self.slowWrite)
        model.close()
        store.releaseInk()
        await settle()
        await erased.value
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertTrue(before.contains("deleteAll"), before)
        XCTAssertEqual(store.current.count, 1)
    }

    /// Eben geschlossen, dann beendet: auch auf diese Striche wartet das Beenden (#328).
    func testQuittingWaitsForTheStrokesOfAClosedHalf() async throws {
        let left = await half()
        let right = await half()
        try await drawHeld(2, in: left)
        left.close()
        XCTAssertTrue(embedder.isRunning, "die andere Hälfte zeigt die Datei, die Striche warten trotzdem")
        store.releaseInk()
        await settle()
        XCTAssertEqual(store.current.count, 2)
        XCTAssertEqual(store.autoEmbeds, [])
        withExtendedLifetime(right) {}
    }

    /// „Tab in neuem Fenster“ nimmt das Dokument mit, statt es zu schließen.
    func testMovingATabToAnotherWindowDoesNotEmbed() async throws {
        let window = WindowModel(
            stored: nil, initialTab: nil, session: .success(opener), passwordStore: MemoryPasswordStore(),
            readingStore: MemoryReadingStore(), markupLibraries: libraries)
        for name in ["a.pdf", "b.pdf"] {
            await window.open(url(name))
            await loaded(try XCTUnwrap(window.activeModel))
        }
        XCTAssertNotNil(window.detachTab(window.state.activeTab))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(store.autoEmbeds, [])
        // Gegenprobe: Schließen bettet ein.
        _ = window.closeTab(window.state.activeTab)
        for _ in 0..<200 where store.autoEmbeds.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(store.autoEmbeds.count, 1)
    }

    func testTheNoteTypedLastIsWrittenBefore() async throws {
        let model = try await halfWithNote()
        model.markups.editNote("Kurz vor dem Schließen")
        model.close()
        await settle()
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertTrue(before.contains("Kurz vor dem Schließen"), before)
        XCTAssertFalse(before.contains("noteNow"), "über die Reihe, nicht an ihr vorbei: \(before)")
    }

    /// Beim Beenden wartet der eine Lauf je Datei auf die Notizen aller Hälften.
    func testQuittingWritesTheNotesOfEveryHalfBefore() async throws {
        let left = await half()
        let right = try await halfWithNote()
        right.markups.editNote("Kurz vor dem Beenden")
        NotificationCenter.default.post(name: AutoEmbedder.appWillQuit, object: nil)
        await embedder.finishAll(timeout: .seconds(5))
        XCTAssertEqual(store.autoEmbeds.count, 1)
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertTrue(before.contains("Kurz vor dem Beenden"), before)
        XCTAssertFalse(before.contains("noteNow"), "über die Reihe, nicht an ihr vorbei: \(before)")
        withExtendedLifetime(left) {}
    }

    /// Geleert geht die Notiz erst beim Schließen in den Papierkorb: vor dem Einbetten.
    func testAnEmptiedNoteIsDeletedBefore() async throws {
        let model = try await halfWithNote()
        model.markups.editNote("")
        model.close()
        await settle()
        let before = try XCTUnwrap(store.autoEmbeds.first)
        XCTAssertTrue(before.contains("delete "), before)
    }
}
