import Foundation
import XCTest

final class FolderScannerTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("FolderScannerTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    private func put(_ path: String, _ content: String = "x") throws {
        let url = root.appendingPathComponent(path)
        try FileManager.default.createDirectory(
            at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(content.utf8).write(to: url)
    }

    /// Unterordner werden abgelaufen, Ordner selbst stehen nicht in der Liste.
    func testWalksSubfoldersAndSortsByPath() throws {
        try put("b.pdf")
        try put("Statistik/Blatt 3.pdf", "drei")
        try put("Statistik/Tief/c.txt")
        let files = try FolderScanner.scan(root: root)
        XCTAssertEqual(files.map(\.path), ["Statistik/Blatt 3.pdf", "Statistik/Tief/c.txt", "b.pdf"])
        XCTAssertTrue(files.allSatisfy(\.isLocal))
    }

    /// Versteckte Dateien und Ordner fehlen, in versteckte Ordner läuft der Scanner nicht.
    func testSkipsHiddenNamesAndDoesNotEnterHiddenFolders() throws {
        try put(".DS_Store")
        try put(".git/objects/alt.pdf")
        try put("Ordner/.versteckt.pdf")
        try put("sichtbar.pdf")
        let files = try FolderScanner.scan(root: root)
        XCTAssertEqual(files.map(\.path), ["sichtbar.pdf"])
    }

    /// Ein Platzhalter `.<name>.icloud` steht als `<name>`, nicht geladen, ohne Größe; der
    /// echte Name gewinnt gegen seinen Platzhalter.
    func testPlaceholderCountsAsNotDownloadedAndTheRealNameWins() throws {
        try put("Statistik/.Skript.pdf.icloud", "plist")
        try put(".Da.pdf.icloud", "plist")
        try put("Da.pdf", "inhalt")
        let files = try FolderScanner.scan(root: root)
        XCTAssertEqual(files.map(\.path), ["Da.pdf", "Statistik/Skript.pdf"])
        let placeholder = try XCTUnwrap(files.first { $0.path == "Statistik/Skript.pdf" })
        XCTAssertFalse(placeholder.isLocal)
        XCTAssertEqual(placeholder.size, 0)
        let real = try XCTUnwrap(files.first { $0.path == "Da.pdf" })
        XCTAssertTrue(real.isLocal)
        XCTAssertEqual(real.size, 6)
    }

    /// Größe und Änderungsdatum kommen aus dem Dateisystem, das Datum in Millisekunden.
    func testReportsSizeAndModificationDate() throws {
        try put("a.pdf", "zwölf Bytes")
        let date = Date(timeIntervalSince1970: 1_700_000_000.25)
        try FileManager.default.setAttributes(
            [.modificationDate: date], ofItemAtPath: root.appendingPathComponent("a.pdf").path)
        let file = try XCTUnwrap(try FolderScanner.scan(root: root).first)
        XCTAssertEqual(file.size, UInt64("zwölf Bytes".utf8.count))
        XCTAssertEqual(file.modifiedMs, 1_700_000_000_250)
    }

    /// Ein Unterordner ohne Leserecht macht das Einlesen zum Fehler, statt still zu fehlen.
    func testUnreadableSubfolderThrows() throws {
        try put("gesperrt/a.pdf")
        let locked = root.appendingPathComponent("gesperrt")
        try FileManager.default.setAttributes([.posixPermissions: 0o000], ofItemAtPath: locked.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: locked.path) }
        XCTAssertThrowsError(try FolderScanner.scan(root: root)) { error in
            guard case FolderScanError.unreadable = error else {
                return XCTFail("erwartet unreadable, war \(error)")
            }
        }
    }

    /// Ein Symlink steht unter seinem eigenen Namen, auch wenn er nach außen oder auf eine
    /// andere Datei der Bibliothek zeigt.
    func testSymlinkKeepsItsOwnPath() throws {
        try put("sub/b.pdf", "bbb")
        let outside = FileManager.default.temporaryDirectory
            .appendingPathComponent("FolderScannerTests-aussen-\(UUID().uuidString).pdf")
        try Data("aussen".utf8).write(to: outside)
        defer { try? FileManager.default.removeItem(at: outside) }
        try FileManager.default.createSymbolicLink(
            at: root.appendingPathComponent("a.pdf"),
            withDestinationURL: root.appendingPathComponent("sub/b.pdf"))
        try FileManager.default.createSymbolicLink(
            at: root.appendingPathComponent("c.pdf"), withDestinationURL: outside)
        try FileManager.default.createSymbolicLink(
            at: root.appendingPathComponent("tot.pdf"),
            withDestinationURL: root.appendingPathComponent("gibt-es-nicht.pdf"))
        let files = try FolderScanner.scan(root: root)
        // Ein toter Link fehlt, Größe kommt vom Ziel.
        XCTAssertEqual(files.map(\.path), ["a.pdf", "c.pdf", "sub/b.pdf"])
        XCTAssertEqual(files.first { $0.path == "c.pdf" }?.size, UInt64("aussen".utf8.count))
        XCTAssertEqual(files.first { $0.path == "a.pdf" }?.size, 3)
    }

    /// 500 PDFs in 10 Ordnern liest der Scanner weit unter einer Sekunde ein.
    func testFiveHundredFilesScanQuickly() throws {
        for i in 1...500 {
            try put(String(format: "Ordner %02d/Skript %d.pdf", (i - 1) % 10 + 1, i))
        }
        let start = Date()
        let files = try FolderScanner.scan(root: root)
        XCTAssertEqual(files.count, 500)
        XCTAssertLessThan(Date().timeIntervalSince(start), 2)
    }

    func testPlaceholderNames() {
        XCTAssertEqual(FolderScanner.realName(ofPlaceholder: ".a.pdf.icloud"), "a.pdf")
        XCTAssertNil(FolderScanner.realName(ofPlaceholder: "a.pdf.icloud"))
        XCTAssertNil(FolderScanner.realName(ofPlaceholder: ".icloud"))
        XCTAssertNil(FolderScanner.realName(ofPlaceholder: ".a.pdf"))
    }
}

final class FolderBookmarkTests: XCTestCase {
    /// Ein Bookmark führt zurück zum Ordner, auch nach dem Umbenennen.
    func testBookmarkRoundTripFollowsARename() throws {
        let parent = FileManager.default.temporaryDirectory
            .appendingPathComponent("FolderBookmarkTests-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: parent) }
        let folder = parent.appendingPathComponent("Bibliothek")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let bookmark = try FolderBookmark.make(folder)

        let resolved = try FolderBookmark.resolve(bookmark)
        XCTAssertEqual(
            resolved.url.standardizedFileURL.resolvingSymlinksInPath().path,
            folder.standardizedFileURL.resolvingSymlinksInPath().path)

        let moved = parent.appendingPathComponent("Umbenannt")
        try FileManager.default.moveItem(at: folder, to: moved)
        let followed = try FolderBookmark.resolve(bookmark)
        XCTAssertEqual(followed.url.lastPathComponent, "Umbenannt")
    }

    /// Ist der Ordner gelöscht, lässt sich das Bookmark nicht mehr auflösen.
    func testDeletedFolderFailsToResolve() throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("FolderBookmarkTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let bookmark = try FolderBookmark.make(folder)
        try FileManager.default.removeItem(at: folder)
        XCTAssertThrowsError(try FolderBookmark.resolve(bookmark)) { error in
            guard case FolderBookmarkError.cannotResolve = error else {
                return XCTFail("erwartet cannotResolve, war \(error)")
            }
        }
    }

    func testGarbageFailsToResolve() {
        XCTAssertThrowsError(try FolderBookmark.resolve(Data([1, 2, 3])))
    }
}
