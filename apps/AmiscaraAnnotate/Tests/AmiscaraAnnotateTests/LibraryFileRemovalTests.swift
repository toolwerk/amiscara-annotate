import Foundation
import XCTest

/// Löschen für den Kern: eigene Konfliktkopien und der Stand einer früheren Kennung (#186).
final class LibraryFileRemovalTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("LibraryFileRemovalTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    private func file(_ name: String) -> URL { root.appendingPathComponent("log/a/\(name)") }

    func testRemovesAFileAndKeepsTheFolder() throws {
        try LibraryFileWriter.append(url: file("kopie.jsonl"), data: Data("eins\n".utf8))
        try LibraryFileWriter.append(url: file("2026-11.jsonl"), data: Data("zwei\n".utf8))
        XCTAssertTrue(try LibraryFileWriter.remove(url: file("kopie.jsonl")))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file("kopie.jsonl").path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: file("2026-11.jsonl").path))
        XCTAssertTrue(try LibraryFileWriter.remove(url: file("2026-11.jsonl")))
        var isFolder: ObjCBool = false
        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appendingPathComponent("log/a").path, isDirectory: &isFolder))
        XCTAssertTrue(isFolder.boolValue)
    }

    func testMissingFileIsNoError() throws {
        XCTAssertFalse(try LibraryFileWriter.remove(url: file("fehlt.jsonl")))
        XCTAssertFalse(try LibraryFileWriter.remove(url: root.appendingPathComponent("gibt/es/nicht.jsonl")))
    }

    /// Eine ausgelagerte iCloud-Datei liegt nur als Platzhalter da: Er geht mit.
    func testRemovesThePlaceholderOfAnEvictedFile() throws {
        try FileManager.default.createDirectory(at: root.appendingPathComponent("log/a"), withIntermediateDirectories: true)
        let placeholder = file(".fern.jsonl.icloud")
        try Data().write(to: placeholder)
        XCTAssertTrue(try LibraryFileWriter.remove(url: file("fern.jsonl")))
        XCTAssertFalse(FileManager.default.fileExists(atPath: placeholder.path))
    }

    func testAFolderIsNotRemoved() throws {
        try FileManager.default.createDirectory(at: file("ordner.jsonl"), withIntermediateDirectories: true)
        XCTAssertThrowsError(try LibraryFileWriter.remove(url: file("ordner.jsonl")))
        XCTAssertTrue(FileManager.default.fileExists(atPath: file("ordner.jsonl").path))
    }
}
