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

    func testReplaceKeepsPermissionsAndLeavesAReadOnlyFile() throws {
        let pdf = root.appendingPathComponent("Skript.pdf")
        try LibraryFileWriter.replace(url: pdf, data: Data("eins".utf8))
        XCTAssertEqual(chmod(pdf.path, 0o600), 0)
        try LibraryFileWriter.replace(url: pdf, data: Data("zwei".utf8))
        var info = stat()
        XCTAssertEqual(stat(pdf.path, &info), 0)
        XCTAssertEqual(info.st_mode & 0o777, 0o600)
        XCTAssertEqual(try Data(contentsOf: pdf), Data("zwei".utf8))
        XCTAssertEqual(chmod(pdf.path, 0o444), 0)
        XCTAssertThrowsError(try LibraryFileWriter.replace(url: pdf, data: Data("drei".utf8)))
        XCTAssertEqual(try Data(contentsOf: pdf), Data("zwei".utf8))
        XCTAssertEqual(chmod(pdf.path, 0o600), 0)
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

    /// Nur innerhalb der Bibliothek und nie hinter einem Link auf einen Ordner.
    func testRemovableURLStaysInsideTheLibrary() throws {
        XCTAssertEqual(try LibraryFileWriter.removableURL(root: root, path: "log/a/kopie.jsonl"), file("kopie.jsonl"))
        for path in ["", "/etc/hosts", "../x", "log/../../x", "./log/x", "log//x"] {
            XCTAssertThrowsError(try LibraryFileWriter.removableURL(root: root, path: path), path)
        }
        let outside = FileManager.default.temporaryDirectory
            .appendingPathComponent("LibraryFileRemovalTests-draussen-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: outside) }
        try Data("fremd".utf8).write(to: outside.appendingPathComponent("x.jsonl"))
        try FileManager.default.createSymbolicLink(at: root.appendingPathComponent("link"), withDestinationURL: outside)
        XCTAssertThrowsError(try LibraryFileWriter.removableURL(root: root, path: "link/x.jsonl"))
        // Auch ein Ordner, den es hinter dem Link noch nicht gibt, liegt dahinter (#58).
        XCTAssertThrowsError(try LibraryFileWriter.removableURL(root: root, path: "link/neu/x.jsonl"))
        XCTAssertTrue(FileManager.default.fileExists(atPath: outside.appendingPathComponent("x.jsonl").path))
        // Der Link selbst liegt in der Bibliothek.
        XCTAssertNoThrow(try LibraryFileWriter.removableURL(root: root, path: "link"))
    }
}
