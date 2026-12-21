import Foundation
import XCTest

/// Erster Start mit Attrappen für Bibliotheken und Standardprogramm (#50, docs/app.md,
/// Abschnitt „Erster Start“).
@MainActor
final class WelcomeModelTests: XCTestCase {
    private var suiteName = ""
    private var defaults = UserDefaults.standard
    private var root: URL!
    /// Hinzugefügte Ordner nach Kennung.
    private var added: [String: URL] = [:]
    private var opened: [String] = []
    private var failure: WelcomeFailure?
    /// Ob sich eine Bibliothek aus dem Regal nehmen lässt.
    private var removable = true

    override func setUp() async throws {
        suiteName = "WelcomeModelTests-\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        root = FileManager.default.temporaryDirectory.appending(path: suiteName, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suiteName)
        try? FileManager.default.removeItem(at: root)
    }

    private var drive: URL { root.appending(path: "Drive", directoryHint: .isDirectory) }
    private var documents: URL { root.appending(path: "Dokumente", directoryHint: .isDirectory) }

    private func model(hasLibraries: Bool? = false, cloud: WelcomeModel.CloudAccess? = nil) -> WelcomeModel {
        WelcomeModel(
            hasLibraries: hasLibraries, cloud: cloud ?? .folder(drive), documents: documents, defaults: defaults,
            add: { [unowned self] folder in
                if let failure { return .failure(failure) }
                // Wie das Regal: keine Bibliothek in einer anderen.
                let path = folder.standardizedFileURL.path + "/"
                if added.values.contains(where: {
                    let other = $0.standardizedFileURL.path + "/"
                    return path.hasPrefix(other) || other.hasPrefix(path)
                }) { return .failure(WelcomeFailure(message: "verschachtelt")) }
                let id = "b\(added.count + 1)"
                added[id] = folder
                return .success(id)
            },
            remove: { [unowned self] in
                guard removable else { return false }
                added[$0] = nil
                return true
            },
            open: { [unowned self] in opened.append($0) })
    }

    private func isFolder(_ url: URL) -> Bool {
        (try? url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true
    }

    /// Frisch: durch alle Schritte bis zur offenen Bibliothek, danach nie wieder.
    func testFreshStartEndsInTheLibrary() {
        let model = model()
        XCTAssertTrue(model.isShown)
        XCTAssertEqual(model.step, .start)
        model.skipDefaultApp()
        XCTAssertEqual(model.step, .library)
        XCTAssertEqual(model.place, .cloud)
        XCTAssertFalse(model.needsPicker)
        model.useDefaultFolder()
        XCTAssertEqual(model.step, .author)
        let folder = drive.appending(path: "Amiscara Annotate", directoryHint: .isDirectory)
        XCTAssertTrue(isFolder(folder))
        XCTAssertEqual(added["b1"]?.path, folder.path)
        model.authorEntered()
        XCTAssertEqual(model.step, .done)
        XCTAssertTrue(self.model().isShown, "erst „Zur Bibliothek“ beendet den ersten Start")
        model.finish()
        XCTAssertFalse(model.isShown)
        XCTAssertEqual(opened, ["b1"])
        XCTAssertFalse(self.model().isShown)
    }

    /// Mit einer Bibliothek im Regal zeigt er sich nicht, auch später nicht, wenn sie weg ist.
    func testSkippedWithALibrary() {
        XCTAssertFalse(model(hasLibraries: true).isShown)
        XCTAssertFalse(model(hasLibraries: false).isShown)
    }

    /// Ein nicht lesbares Regal zeigt seinen Fehler im Fenster und merkt sich nichts.
    func testUnreadableShelf() {
        XCTAssertFalse(model(hasLibraries: nil).isShown)
        XCTAssertTrue(model(hasLibraries: false).isShown)
    }

    /// Ein Fehler beim Standardprogramm steht als Hinweis im nächsten Schritt.
    func testDefaultAppFailureGoesOn() async {
        let model = model()
        await model.useAsDefaultApp { "geht nicht" }
        XCTAssertEqual(model.step, .library)
        XCTAssertEqual(model.message, "geht nicht")
        model.place = .local
        XCTAssertNil(model.message)
    }

    /// Lässt sich der Ordner nicht anlegen oder nicht nehmen, bleibt der Schritt stehen.
    func testFailuresStayInTheStep() throws {
        // Eine Datei liegt, wo der Ordner hin soll.
        try Data().write(to: root.appending(path: "Dokumente", directoryHint: .notDirectory))
        let model = model()
        model.skipDefaultApp()
        model.place = .local
        model.useDefaultFolder()
        XCTAssertEqual(model.step, .library)
        XCTAssertNotNil(model.message)

        failure = WelcomeFailure(message: "schon da")
        model.place = .cloud
        model.useDefaultFolder()
        XCTAssertEqual(model.step, .library)
        XCTAssertEqual(model.message, "schon da")
        failure = nil
        model.useDefaultFolder()
        XCTAssertEqual(model.step, .author)
        XCTAssertNil(model.message)
    }

    /// Zurück und ein anderer Ordner ersetzt den ersten, derselbe fügt keinen zweiten hinzu.
    func testChoosingAgainReplacesTheFolder() {
        let model = model()
        model.skipDefaultApp()
        model.useDefaultFolder()
        model.back()
        XCTAssertEqual(model.step, .library)
        model.useDefaultFolder()
        XCTAssertEqual(model.step, .author)
        XCTAssertEqual(added.count, 1)
        model.back()
        model.place = .existing
        XCTAssertTrue(model.needsPicker)
        model.use(root)
        XCTAssertEqual(added.values.map(\.path), [root.path])
        model.authorEntered()
        model.finish()
        XCTAssertEqual(opened, Array(added.keys))
    }

    /// Lässt sich der andere Ordner gar nicht nehmen, bleibt der erste gewählt.
    func testFailedReplacementKeepsTheFirstFolder() {
        let refused = root.appending(path: "Gesperrt", directoryHint: .isDirectory)
        var added: [String: URL] = [:]
        var opened: [String] = []
        var count = 0
        let model = WelcomeModel(
            hasLibraries: false, cloud: .off, documents: documents, defaults: defaults,
            add: { folder in
                if folder == refused { return .failure(WelcomeFailure(message: "geht nicht")) }
                count += 1
                added["b\(count)"] = folder
                return .success("b\(count)")
            },
            remove: { added.removeValue(forKey: $0) != nil }, open: { opened.append($0) })
        model.skipDefaultApp()
        model.place = .local
        model.useDefaultFolder()
        let first = Array(added.values)
        model.back()
        model.use(refused)
        XCTAssertEqual(model.step, .library)
        XCTAssertEqual(model.message, "geht nicht")
        XCTAssertEqual(Array(added.values), first)
        model.useDefaultFolder()
        model.authorEntered()
        model.finish()
        XCTAssertEqual(opened, Array(added.keys))
    }

    /// Lässt sich das Regal nicht ändern, bleibt die erste Bibliothek gewählt.
    func testUnwritableShelfKeepsTheFirstFolder() {
        let model = model()
        model.skipDefaultApp()
        model.useDefaultFolder()
        model.back()
        failure = WelcomeFailure(message: "voll")
        removable = false
        model.use(root)
        XCTAssertEqual(model.message, "voll")
        XCTAssertEqual(added.count, 1)
        model.useDefaultFolder()
        XCTAssertEqual(model.step, .author)
        model.authorEntered()
        model.finish()
        XCTAssertEqual(opened, Array(added.keys))
    }

    /// iPad: iCloud Drive geht nur über die Ordnerauswahl; ohne iCloud Drive ist es nicht gewählt.
    func testCloudAccess() {
        let pad = model(cloud: .picker)
        XCTAssertEqual(pad.place, .cloud)
        XCTAssertTrue(pad.needsPicker)
        pad.place = .local
        XCTAssertFalse(pad.needsPicker)
        XCTAssertEqual(model(cloud: .off).place, .existing)
    }
}
