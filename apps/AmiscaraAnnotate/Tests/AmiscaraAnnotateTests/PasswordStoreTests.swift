import Foundation
import XCTest

final class PasswordStoreTests: XCTestCase {
    private var dir: URL!
    /// Eigener Dienst je Lauf, damit kein Eintrag der App berührt wird.
    private var store: KeychainPasswordStore!
    private let fingerprints = ["a", "b"].map { "test-\($0)-\(UUID().uuidString)" }

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("PasswordStoreTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        store = KeychainPasswordStore(service: "net.staude.amiscara.annotate.tests.\(UUID().uuidString)")
    }

    override func tearDownWithError() throws {
        for fingerprint in fingerprints { store.remove(for: fingerprint) }
        try FileManager.default.removeItem(at: dir)
    }

    private func file(_ name: String, _ contents: Data) throws -> URL {
        let url = dir.appendingPathComponent(name)
        try contents.write(to: url)
        return url
    }

    func testSHA256OfKnownContents() throws {
        XCTAssertEqual(
            try FileFingerprint.sha256(of: file("abc.pdf", Data("abc".utf8))),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        XCTAssertEqual(
            try FileFingerprint.sha256(of: file("leer.pdf", Data())),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
    }

    /// Über mehrere Blöcke von 1 MiB gleich wie in einem Stück.
    func testSHA256AcrossBlocks() throws {
        let contents = Data((0..<(3 << 20) + 17).map { UInt8(truncatingIfNeeded: $0 * 31) })
        let first = try FileFingerprint.sha256(of: file("gross.pdf", contents))
        let copy = try FileFingerprint.sha256(of: file("kopie.pdf", contents))
        XCTAssertEqual(first, copy)
        XCTAssertEqual(first.count, 64)
        var changed = contents
        changed[changed.count - 1] ^= 1
        XCTAssertNotEqual(first, try FileFingerprint.sha256(of: file("anders.pdf", changed)))
    }

    func testMissingFileThrows() {
        XCTAssertThrowsError(try FileFingerprint.sha256(of: dir.appendingPathComponent("fehlt.pdf")))
    }

    /// Merken, Lesen, Überschreiben und Löschen, je Prüfsumme getrennt.
    func testKeychainRoundTrip() {
        let (a, b) = (fingerprints[0], fingerprints[1])
        XCTAssertNil(store.password(for: a))

        store.save("geheim", for: a, label: "Amiscara Annotate: a.pdf")
        XCTAssertEqual(store.password(for: a), "geheim")
        XCTAssertNil(store.password(for: b))

        store.save("Schlüssel", for: a, label: "Amiscara Annotate: a.pdf")
        XCTAssertEqual(store.password(for: a), "Schlüssel")

        store.save("anders", for: b, label: "Amiscara Annotate: b.pdf")
        store.remove(for: a)
        XCTAssertNil(store.password(for: a))
        XCTAssertEqual(store.password(for: b), "anders")

        // Löschen eines fehlenden Eintrags ist kein Fehler.
        store.remove(for: a)
    }

    /// „Alle vergessen“ löscht jeden Eintrag des Diensts und keinen eines anderen.
    func testRemoveAll() {
        let other = KeychainPasswordStore(service: "net.staude.amiscara.annotate.tests.\(UUID().uuidString)")
        defer { other.remove(for: fingerprints[0]) }
        XCTAssertEqual(store.count(), 0)
        XCTAssertTrue(store.removeAll())
        for fingerprint in fingerprints { store.save("geheim", for: fingerprint, label: "Amiscara Annotate: x.pdf") }
        other.save("bleibt", for: fingerprints[0], label: "Amiscara Annotate: y.pdf")
        XCTAssertEqual(store.count(), 2)
        XCTAssertTrue(store.removeAll())
        XCTAssertEqual(store.count(), 0)
        XCTAssertNil(store.password(for: fingerprints[1]))
        XCTAssertEqual(other.password(for: fingerprints[0]), "bleibt")
    }
}
