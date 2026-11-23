import Foundation
import XCTest

#if os(macOS)
/// Der Dateibeobachter auf dem Mac mit echten Dateiereignissen in einem temporären Ordner.
final class FolderWatcherTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("FolderWatcherTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent("Statistik"), withIntermediateDirectories: true)
        try Data([0x25]).write(to: root.appendingPathComponent("alt.pdf"))
        // Ereignisse vom Anlegen sollen nicht in den Test fallen.
        try await Task.sleep(for: .milliseconds(300))
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    /// Startet einen Beobachter, führt `change` aus und wartet auf einen Rückruf.
    private func expectChange(_ name: String, _ change: () throws -> Void) async throws {
        let called = expectation(description: name)
        called.assertForOverFulfill = false
        let watcher = FolderWatcher(url: root) { called.fulfill() }
        defer { watcher.stop() }
        try await Task.sleep(for: .milliseconds(200))
        try change()
        await fulfillment(of: [called], timeout: 5)
    }

    func testNewFileIsReported() async throws {
        try await expectChange("neu") {
            try Data([0x25]).write(to: root.appendingPathComponent("neu.pdf"))
        }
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
        let watcher = FolderWatcher(url: root) { called.fulfill() }
        try await Task.sleep(for: .milliseconds(200))
        watcher.stop()
        watcher.stop()
        try Data([0x25]).write(to: root.appendingPathComponent("neu.pdf"))
        await fulfillment(of: [called], timeout: 1.5)
    }
}
#endif
