import Foundation
import XCTest

extension FakeMarkupStore: LibraryEmbeddingStore {
    func embedding() async throws(MarkupFailure) -> LibraryEmbedding {
        LibraryEmbedding(thisDevice: isEmbedDevice, hasEmbedDevice: true, autoEmbed: autoEmbedOn ?? false)
    }
}

/// Einstellungen einer Bibliothek mit einer Attrappe der Markierungen (#50, docs/app.md,
/// Abschnitt „Einstellungen“).
@MainActor
final class LibrarySettingsModelTests: XCTestCase {
    private var changes = 0

    private func model(_ store: FakeMarkupStore?) -> LibrarySettingsModel {
        LibrarySettingsModel(
            open: { () throws(MarkupFailure) in store }, changed: { [unowned self] in changes += 1 })
    }

    /// Zwei Bedeutungen direkt nacheinander stehen beide da; dieselbe schreibt nichts.
    func testMeaningsAreWrittenOneAfterTheOther() async {
        let store = FakeMarkupStore()
        let model = model(store)
        await model.load()
        XCTAssertEqual(model.state, .ready)
        let (yellow, violet) = (MarkupColor.defaults[0].id, MarkupColor.defaults[4].id)
        model.setMeaning("  Klausur ", for: yellow)
        model.setMeaning("Beispiel", for: violet)
        await model.finishWriting()
        let stored = await store.colors()
        XCTAssertEqual(stored[0].meaning, "Klausur")
        XCTAssertEqual(stored[4].meaning, "Beispiel")
        XCTAssertEqual(model.colors, stored)
        XCTAssertEqual(changes, 2)

        model.setMeaning("Klausur", for: yellow)
        await model.finishWriting()
        XCTAssertEqual(changes, 2)
        model.setMeaning(" ", for: yellow)
        await model.finishWriting()
        let cleared = await store.colors()
        XCTAssertNil(cleared[0].meaning)
    }

    /// Ohne Begleitordner gibt es nichts zu ändern.
    func testWithoutCompanionFolder() async {
        let model = model(nil)
        await model.load()
        XCTAssertEqual(model.state, .noCompanion)
        XCTAssertNil(model.embedding)
        model.setMeaning("Klausur", for: MarkupColor.defaults[0].id)
        await model.finishWriting()
        XCTAssertEqual(changes, 0)
        XCTAssertNil(model.message)
    }

    /// Lassen sich die Markierungen nicht öffnen, steht der Grund da.
    func testUnreadableLibrary() async {
        let model = LibrarySettingsModel(
            open: { () throws(MarkupFailure) in throw .notDownloaded }, changed: {})
        await model.load()
        XCTAssertEqual(model.state, .failed(MarkupFailure.notDownloaded.message))
    }

    /// Ein Feld ohne Eingabe sichert nie: Was ein anderes Gerät inzwischen geändert hat, bliebe
    /// sonst nicht stehen. Eine eigene Eingabe bleibt, bis sie gesichert ist.
    func testMeaningDraft() {
        var draft = MeaningDraft("Wichtig")
        draft.take("Klausur")
        XCTAssertEqual(draft.text, "Klausur")
        XCTAssertFalse(draft.isChanged)
        draft.text = " Prüfung "
        XCTAssertTrue(draft.isChanged)
        draft.take("Anderes")
        XCTAssertEqual(draft.text, " Prüfung ")
        XCTAssertTrue(draft.isChanged)
        draft.take("Prüfung")
        XCTAssertEqual(draft.text, "Prüfung")
        XCTAssertFalse(draft.isChanged)
        draft.text = ""
        XCTAssertTrue(draft.isChanged)
        draft.take(nil)
        XCTAssertFalse(draft.isChanged)

        // Beim Verlassen: gleich wie gespeichert oder zurückgetippt heißt nichts zu sichern.
        draft.text = "Neu"
        XCTAssertEqual(draft.finish(stored: nil), "Neu")
        XCTAssertNil(draft.finish(stored: "Neu"))
        XCTAssertFalse(draft.isChanged)
        draft.text = "Neu "
        XCTAssertNil(draft.finish(stored: "Klausur"))
        XCTAssertEqual(draft.text, "Klausur")
    }

    /// Lassen sich die Farben nicht lesen, wird keine geschrieben.
    func testUnreadableColorsAreNotReplaced() async {
        let store = FakeMarkupStore()
        let model = model(store)
        await model.load()
        store.colorsFailure = .notDownloaded
        model.setMeaning("Klausur", for: MarkupColor.defaults[0].id)
        await model.finishWriting()
        XCTAssertNotNil(model.message)
        XCTAssertEqual(changes, 0)
        let stored = await store.colors()
        XCTAssertEqual(stored, MarkupColor.defaults)
    }

    func testAutoEmbedSwitches() async {
        let store = FakeMarkupStore()
        let model = model(store)
        await model.load()
        XCTAssertEqual(model.embedding?.autoEmbed, false)
        await model.setAutoEmbed(true)
        XCTAssertEqual(store.autoEmbedOn, true)
        XCTAssertEqual(model.embedding?.autoEmbed, true)
        XCTAssertFalse(model.busy)

        store.failure = .failed("Platte voll")
        await model.setAutoEmbed(false)
        XCTAssertNotNil(model.message)
        XCTAssertEqual(model.embedding?.autoEmbed, true)
        XCTAssertFalse(model.busy)
    }

    /// Ein anderes Gerät schaltet nichts um, bis es das Einbett-Gerät ist.
    func testBecomingTheEmbedDevice() async {
        let store = FakeMarkupStore()
        store.isEmbedDevice = false
        let model = model(store)
        await model.load()
        XCTAssertEqual(model.embedding?.thisDevice, false)
        await model.setAutoEmbed(true)
        XCTAssertNil(store.autoEmbedOn)

        await model.becomeEmbedDevice()
        XCTAssertEqual(model.embedding?.thisDevice, true)
        await model.setAutoEmbed(true)
        XCTAssertEqual(store.autoEmbedOn, true)
        // Schon das Einbett-Gerät: nichts zu schreiben.
        await model.becomeEmbedDevice()
        XCTAssertEqual(store.calls.filter { $0 == "embedDevice" }.count, 1)
    }
}
