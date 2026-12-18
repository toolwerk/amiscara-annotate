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
        await embed.run(allowSigned: true)
        XCTAssertEqual(calls.embedded.first?.1, true)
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
        XCTAssertNotNil(embed.message, "nichts zurückzunehmen")
        XCTAssertFalse(embed.done)
        embed.message = nil
        await embed.undoEmbedding()
        XCTAssertTrue(embed.done)
        // Ohne Einbettung oder auf einem anderen Gerät steht der Knopf nicht da.
        var other = info
        other.writable = false
        XCTAssertFalse(model(other, calls: Calls()).canUndo)
    }
}
