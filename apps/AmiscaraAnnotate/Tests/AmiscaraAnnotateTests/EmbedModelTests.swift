import Foundation
import XCTest

/// Der Dialog „In PDF schreiben“ mit Attrappen statt des Kerns (#48, docs/app.md, Abschnitt
/// „Einbetten“). Was ins PDF kommt und wer schreiben darf, prüfen die Tests von `annotate-core`.
@MainActor
final class EmbedModelTests: XCTestCase {
    /// Ruft auf, was der Dialog an den Kern gibt.
    private final class Calls {
        var embedded: [(EmbedModel.Target, Bool)] = []
        var switched = 0
    }

    private func model(
        _ info: EmbedInfo, calls: Calls, fail: MarkupFailure? = nil, after: EmbedInfo? = nil,
        nothing: Bool = false
    ) -> EmbedModel {
        EmbedModel(
            info: info, fileName: "Skript Kap. 3.pdf",
            embed: { target, allowSigned throws(MarkupFailure) -> EmbedResult in
                if let fail { throw fail }
                calls.embedded.append((target, allowSigned))
                if nothing { return .nothing }
                return target == .copy ? .copy(Data("%PDF".utf8)) : .original
            },
            switchDevice: { () throws(MarkupFailure) -> EmbedInfo in
                calls.switched += 1
                return after ?? info
            })
    }

    func testTheEmbeddingDeviceWritesTheOriginalByDefault() async {
        let calls = Calls()
        let embed = model(
            EmbedInfo(markups: 31, notes: 7, drawings: 4, writable: true, thisDevice: true, inLibrary: true),
            calls: calls)
        XCTAssertEqual(embed.target, .original)
        XCTAssertEqual(embed.copyName, "Skript Kap. 3 (annotiert).pdf")
        XCTAssertFalse(embed.canBecomeEmbedDevice)
        await embed.run()
        XCTAssertEqual(calls.embedded.map(\.0), [.original])
        XCTAssertTrue(embed.done)
        XCTAssertNil(embed.copy)
    }

    func testAnotherDeviceOffersOnlyTheCopyUntilItSwitches() async {
        let calls = Calls()
        let other = EmbedInfo(markups: 2, inLibrary: true)
        var mine = other
        mine.writable = true
        mine.thisDevice = true
        let embed = model(other, calls: calls, after: mine)
        XCTAssertEqual(embed.target, .copy)
        XCTAssertFalse(embed.canWriteOriginal)
        XCTAssertTrue(embed.canBecomeEmbedDevice)
        // Das Original lässt sich nicht erzwingen.
        embed.target = .original
        XCTAssertFalse(embed.canEmbed)
        embed.target = .copy
        await embed.run()
        XCTAssertEqual(calls.embedded.map(\.0), [.copy])
        XCTAssertEqual(embed.copy, Data("%PDF".utf8))
        XCTAssertFalse(embed.done)

        await embed.becomeEmbedDevice()
        XCTAssertEqual(calls.switched, 1)
        XCTAssertTrue(embed.canWriteOriginal)
        XCTAssertEqual(embed.target, .original)
    }

    func testASignedPDFIsCopiedOnlyOnceConfirmed() async {
        let calls = Calls()
        let embed = model(EmbedInfo(markups: 1, signed: true, inLibrary: true), calls: calls)
        XCTAssertEqual(embed.target, .copy)
        XCTAssertTrue(embed.needsSignedConfirmation)
        await embed.run()
        XCTAssertTrue(calls.embedded.isEmpty, "ohne Bestätigung keine Kopie")
        await embed.run(allowSigned: true)
        XCTAssertEqual(calls.embedded.map(\.1), [true])
    }

    func testErrorsWriteNothing() async {
        let calls = Calls()
        // Ohne Neues bleibt es möglich: Das Einbetten nimmt gelöschte Originale heraus.
        let unchanged = model(EmbedInfo(skipped: 3, writable: true), calls: calls, nothing: true)
        XCTAssertTrue(unchanged.canEmbed)
        await unchanged.run()
        XCTAssertNotNil(unchanged.message, "nichts zu schreiben")
        XCTAssertFalse(unchanged.done)
        XCTAssertNil(unchanged.copy)
        calls.embedded.removeAll()
        XCTAssertFalse(model(EmbedInfo(markups: 1, encrypted: true), calls: calls).canEmbed)
        let failing = model(EmbedInfo(markups: 1, writable: true), calls: calls, fail: .notEmbedDevice)
        await failing.run()
        XCTAssertEqual(failing.message, MarkupFailure.notEmbedDevice.message)
        let broken = model(EmbedInfo(markups: 1, writable: true), calls: calls, fail: .failed("kaputt"))
        await broken.run()
        XCTAssertEqual(broken.message, MarkupFailure.failed("kaputt").embedMessage)
        XCTAssertNotEqual(broken.message, MarkupFailure.failed("kaputt").message, "kein Text über eine Markierung")
        XCTAssertFalse(failing.done)
        XCTAssertTrue(calls.embedded.isEmpty)
    }

    func testTheSheetTakesTheLastEmbeddingBack() async {
        var results: [EmbedUndone] = [.nothing, .cut]
        let info = EmbedInfo(markups: 1, writable: true, undoable: true, thisDevice: true, hasEmbedDevice: true)
        let embed = EmbedModel(
            info: info, fileName: "Skript.pdf",
            embed: { _, _ throws(MarkupFailure) -> EmbedResult in .nothing },
            switchDevice: { () throws(MarkupFailure) -> EmbedInfo in info },
            undo: { () throws(MarkupFailure) -> EmbedUndone in results.removeFirst() })
        XCTAssertTrue(embed.canUndo)
        await embed.undoEmbedding()
        XCTAssertEqual(embed.message, EmbedUndone.nothingMessage, "nichts zurückzunehmen")
        XCTAssertFalse(embed.done)
        embed.message = nil
        await embed.undoEmbedding()
        XCTAssertTrue(embed.done)
        // Ohne Einbettung oder auf einem anderen Gerät steht der Knopf nicht da, auch mit
        // einer Funktion zum Zurücknehmen.
        func offered(_ info: EmbedInfo) -> Bool {
            EmbedModel(
                info: info, fileName: "Skript.pdf",
                embed: { _, _ throws(MarkupFailure) -> EmbedResult in .nothing },
                switchDevice: { () throws(MarkupFailure) -> EmbedInfo in info },
                undo: { () throws(MarkupFailure) -> EmbedUndone in .cut }
            ).canUndo
        }
        var notWritable = info
        notWritable.writable = false
        var notEmbedded = info
        notEmbedded.undoable = false
        XCTAssertFalse(offered(notWritable))
        XCTAssertFalse(offered(notEmbedded))
        XCTAssertTrue(offered(info))
    }
}

/// Nach dem Schreiben ins Original oder dem Zurücknehmen öffnet jede Hälfte mit der Datei sie
/// neu, an derselben Seite; eine Hälfte mit einer anderen Datei bleibt (#48).
@MainActor
final class EmbedReopenTests: XCTestCase {
    private var folder: URL!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for name in ["a.pdf", "b.pdf"] {
            try Data("%PDF".utf8).write(to: folder.appendingPathComponent(name))
        }
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    func testARewrittenFileOpensAgainInEveryHalfShowingIt() async throws {
        let opener = FakeOpener()
        func half() -> DocumentModel {
            DocumentModel(
                session: .success(opener), passwordStore: MemoryPasswordStore(), readingStore: MemoryReadingStore())
        }
        let left = half()
        let right = half()
        let other = half()
        _ = await left.open(folder.appendingPathComponent("a.pdf"), page: 5)
        _ = await right.open(folder.appendingPathComponent("a.pdf"), page: 2)
        _ = await other.open(folder.appendingPathComponent("b.pdf"))
        let before = await opener.opened
        let path = try XCTUnwrap(left.filePath)

        NotificationCenter.default.post(name: DocumentModel.fileRewritten, object: path)
        for _ in 0..<200 where await opener.opened.count < before.count + 2 {
            try await Task.sleep(for: .milliseconds(10))
        }
        try await Task.sleep(for: .milliseconds(100))
        let after = await opener.opened
        XCTAssertEqual(Array(after.dropFirst(before.count)), ["a.pdf", "a.pdf"], "nur die Hälften mit a.pdf")
        XCTAssertEqual(left.currentPage, 5)
        XCTAssertEqual(right.currentPage, 2)
    }
}
