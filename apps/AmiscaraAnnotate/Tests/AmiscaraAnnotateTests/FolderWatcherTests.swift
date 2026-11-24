import Foundation
import XCTest

/// Meldungen aus der Queue des Beobachters, für den Test gesammelt.
final class Changes: @unchecked Sendable {
    private let lock = NSLock()
    private var list: [FolderChange] = []

    var all: [FolderChange] { lock.withLock { list } }
    func add(_ change: FolderChange) { lock.withLock { list.append(change) } }
}

/// Was als Begleitordner zählt, ohne echte Ereignisse.
final class FolderWatcherCompanionTests: XCTestCase {
    private let companion = "Amiscara Annotate/"

    func testPathsBelowTheCompanionFolder() {
        let root = "/Users/x/Studium"
        for path in [
            "/Users/x/Studium/Amiscara Annotate", "/Users/x/Studium/Amiscara Annotate/",
            "/Users/x/Studium/Amiscara Annotate/log/a/2026-11.jsonl",
            "/Users/x/Studium/Amiscara Annotate/devices/a.json",
        ] {
            XCTAssertTrue(FolderWatcher.isCompanion(path: path, root: root, companionFolder: companion), path)
        }
        for path in [
            "/Users/x/Studium", "/Users/x/Studium/Skript.pdf", "/Users/x/Studium/Amiscara Annotate.pdf",
            "/Users/x/Studium/Statistik/Amiscara Annotate/log/a.jsonl", "/Users/x/Anderes/Amiscara Annotate/log",
        ] {
            XCTAssertFalse(FolderWatcher.isCompanion(path: path, root: root, companionFolder: companion), path)
        }
        XCTAssertFalse(FolderWatcher.isCompanion(path: "/Users/x/Studium/a", root: root, companionFolder: ""))
    }

    /// `/private/var` und `/var` sind derselbe Ort, in welcher Richtung auch immer.
    func testPrivatePrefixIsIgnored() {
        XCTAssertTrue(
            FolderWatcher.isCompanion(
                path: "/private/var/mobile/Bib/Amiscara Annotate/log/a.jsonl", root: "/var/mobile/Bib",
                companionFolder: companion))
        XCTAssertTrue(
            FolderWatcher.isCompanion(
                path: "/var/mobile/Bib/Amiscara Annotate/log/a.jsonl", root: "/private/var/mobile/Bib",
                companionFolder: companion))
    }
}

#if os(macOS)
/// Der Dateibeobachter auf dem Mac mit echten Dateiereignissen in einem temporären Ordner.
final class FolderWatcherTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("FolderWatcherTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent("Statistik"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent("Amiscara Annotate/log/gerät"), withIntermediateDirectories: true)
        try Data([0x25]).write(to: root.appendingPathComponent("alt.pdf"))
        // Ereignisse vom Anlegen sollen nicht in den Test fallen.
        try await Task.sleep(for: .milliseconds(300))
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    /// Startet einen Beobachter, führt `change` aus und wartet auf einen Rückruf; die
    /// Meldungen bis dahin.
    @discardableResult
    private func expectChange(_ name: String, _ change: () throws -> Void) async throws -> [FolderChange] {
        let called = expectation(description: name)
        called.assertForOverFulfill = false
        let seen = Changes()
        let watcher = FolderWatcher(url: root, companionFolder: "Amiscara Annotate/") {
            seen.add($0)
            called.fulfill()
        }
        defer { watcher.stop() }
        try await Task.sleep(for: .milliseconds(200))
        try change()
        await fulfillment(of: [called], timeout: 5)
        return seen.all
    }

    func testNewFileIsReported() async throws {
        let changes = try await expectChange("neu") {
            try Data([0x25]).write(to: root.appendingPathComponent("neu.pdf"))
        }
        XCTAssertEqual(changes.first, FolderChange(companionOnly: false), "ein PDF: die ganze Bibliothek")
    }

    /// Ein neuer Logeintrag liegt nur im Begleitordner: Es reicht, die Markierungen zu lesen.
    func testLogLineIsCompanionOnly() async throws {
        let changes = try await expectChange("Log") {
            try Data("{}\n".utf8).write(to: root.appendingPathComponent("Amiscara Annotate/log/gerät/2026-11.jsonl"))
        }
        XCTAssertEqual(changes.first, FolderChange(companionOnly: true))
    }

    func testFileInSubfolderIsReported() async throws {
        try await expectChange("Unterordner") {
            try Data([0x25]).write(to: root.appendingPathComponent("Statistik/neu.pdf"))
        }
    }

    func testRenameIsReported() async throws {
        try await expectChange("umbenannt") {
            try FileManager.default.moveItem(
                at: root.appendingPathComponent("alt.pdf"),
                to: root.appendingPathComponent("Statistik/neu.pdf"))
        }
    }

    func testDeletionIsReported() async throws {
        try await expectChange("gelöscht") {
            try FileManager.default.removeItem(at: root.appendingPathComponent("alt.pdf"))
        }
    }

    /// Nach `stop()` kommt nichts mehr, auch nicht zweimal gestoppt.
    func testNothingAfterStop() async throws {
        let called = expectation(description: "kein Rückruf")
        called.isInverted = true
        let watcher = FolderWatcher(url: root) { _ in called.fulfill() }
        try await Task.sleep(for: .milliseconds(200))
        watcher.stop()
        watcher.stop()
        try Data([0x25]).write(to: root.appendingPathComponent("neu.pdf"))
        await fulfillment(of: [called], timeout: 1.5)
    }
}
#endif
