import Foundation
import XCTest

/// Lesen für den Kern: ab Position, nie wartend auf eine ausgelagerte Datei (#35).
final class LibraryFileReaderTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("LibraryFileReaderTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try Data("eins\nzwei\n".utf8).write(to: root.appendingPathComponent("log.jsonl"))
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    private var log: URL { root.appendingPathComponent("log.jsonl") }

    /// Der Begleitordner vor jedem Schreiben (#238): da, fehlend samt Wurzel, eine Datei an seiner
    /// Stelle, ein Link auf einen Ordner.
    func testFolderExists() throws {
        let companion = root.appendingPathComponent("Amiscara Annotate")
        XCTAssertFalse(LibraryFileReader.folderExists(url: companion))
        try FileManager.default.createDirectory(at: companion, withIntermediateDirectories: true)
        XCTAssertTrue(LibraryFileReader.folderExists(url: companion))
        XCTAssertFalse(LibraryFileReader.folderExists(url: log), "eine Datei ist kein Ordner")
        let link = root.appendingPathComponent("Link")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: companion)
        XCTAssertTrue(LibraryFileReader.folderExists(url: link))
        let gone = root.appendingPathComponent("weg").appendingPathComponent("Amiscara Annotate")
        XCTAssertFalse(LibraryFileReader.folderExists(url: gone), "fehlende Wurzel")
    }

    func testReadsFromTheMiddle() throws {
        XCTAssertEqual(try LibraryFileReader.read(url: log, from: 5), Data("zwei\n".utf8))
        XCTAssertEqual(try LibraryFileReader.read(url: log, from: 0), Data("eins\nzwei\n".utf8))
    }

    func testAtAndPastTheEndIsEmpty() throws {
        XCTAssertEqual(try LibraryFileReader.read(url: log, from: 10), Data())
        XCTAssertEqual(try LibraryFileReader.read(url: log, from: 99), Data())
    }

    func testMissingFile() {
        XCTAssertThrowsError(try LibraryFileReader.read(url: root.appendingPathComponent("fehlt"), from: 0)) {
            XCTAssertEqual($0 as? LibraryReadError, .notFound)
        }
    }

    /// Nur der Platzhalter aus iCloud liegt da: nicht geladen, nicht fehlend.
    func testPlaceholderIsNotDownloaded() throws {
        try Data().write(to: root.appendingPathComponent(".fern.jsonl.icloud"))
        XCTAssertThrowsError(try LibraryFileReader.read(url: root.appendingPathComponent("fern.jsonl"), from: 0)) {
            XCTAssertEqual($0 as? LibraryReadError, .notDownloaded)
        }
    }

    /// Meldet das System die Datei als ausgelagert, wird sie nicht gelesen.
    func testEvictedFileIsNotRead() {
        XCTAssertThrowsError(try LibraryFileReader.read(url: log, from: 0, status: { _ in .notDownloaded })) {
            XCTAssertEqual($0 as? LibraryReadError, .notDownloaded)
        }
        XCTAssertEqual(try LibraryFileReader.read(url: log, from: 5, status: { _ in .current }), Data("zwei\n".utf8))
        XCTAssertEqual(try LibraryFileReader.read(url: log, from: 5, status: { _ in .downloaded }), Data("zwei\n".utf8))
    }

    /// Außerhalb von iCloud gibt es keinen Ladezustand; die Datei ist lokal.
    func testFileOutsideICloudHasNoStatus() {
        XCTAssertNil(LibraryFileReader.systemStatus(log))
    }
}
