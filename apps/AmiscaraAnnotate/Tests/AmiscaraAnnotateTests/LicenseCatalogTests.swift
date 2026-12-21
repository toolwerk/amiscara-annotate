import Foundation
import XCTest

/// Lizenzen der Bibliotheken unter „Über“ (#54, docs/app.md, Abschnitt „Lizenzen“).
final class LicenseCatalogTests: XCTestCase {
    private func catalog() throws -> LicenseCatalog {
        try LicenseCatalog.load(from: Bundle(for: Self.self))
    }

    private var repo: URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { url.deleteLastPathComponent() }
        return url
    }

    /// Text ohne Leerraum, weil `build.py` Zeilenenden kürzt und die Liste Absätze trennt.
    private func squeezed(_ text: String) -> String {
        String(text.unicodeScalars.filter { !CharacterSet.whitespacesAndNewlines.contains($0) })
    }

    func testEveryLibraryOfPdfiumIsListedWithItsText() throws {
        let folder = repo.appending(path: "third_party/pdfium/licenses")
        let files = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "txt" }
        XCTAssertFalse(files.isEmpty)
        let catalog = try catalog()
        let libraries = catalog.components.filter { $0.group == .pdfium }
        XCTAssertEqual(libraries.count, files.count)
        for file in files {
            let name = file.deletingPathExtension().lastPathComponent
            let library = try XCTUnwrap(libraries.first { $0.name.lowercased() == name.lowercased() }, name)
            let data = try Data(contentsOf: file)
            let text = try XCTUnwrap(String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1))
            let shown = catalog.paragraphs(of: library).flatMap { $0 }.joined()
            XCTAssertEqual(squeezed(shown), squeezed(text), name)
        }
    }

    func testRustAndItsStandardLibraryAreListed() throws {
        let catalog = try catalog()
        let uniffi = try XCTUnwrap(catalog.components.first { $0.name == "uniffi" })
        XCTAssertEqual(uniffi.licenses, ["MPL-2.0"])
        // Die MPL-2.0 verlangt den Hinweis auf den Quelltext.
        XCTAssertEqual(uniffi.url?.host(), "crates.io")
        XCTAssertTrue(catalog.components.contains { $0.group == .std && $0.name == "Rust" })
        XCTAssertEqual(Set(catalog.components.map(\.id)).count, catalog.components.count)
    }

    func testTextsAreComplete() throws {
        let catalog = try catalog()
        for text in catalog.texts {
            XCTAssertFalse(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            for mark in ["<copyright holder", "<owner>", "<year> <", "/Users/"] {
                XCTAssertFalse(text.contains(mark), "\(mark) in: \(text.prefix(80))")
            }
        }
        for component in catalog.components {
            XCTAssertTrue(catalog.paragraphs(of: component).allSatisfy { !$0.isEmpty }, component.name)
        }
    }

    func testSearchCoversNameAndLicense() throws {
        let catalog = try catalog()
        XCTAssertEqual(catalog.sections(matching: " FreeType ").flatMap(\.components).map(\.name), ["freetype"])
        let mozilla = catalog.sections(matching: "mpl-2.0").flatMap(\.components)
        XCTAssertFalse(mozilla.isEmpty)
        XCTAssertTrue(mozilla.allSatisfy { $0.licenses.contains("MPL-2.0") })
        XCTAssertTrue(catalog.sections(matching: "gibt es nicht").isEmpty)
        XCTAssertEqual(catalog.sections().flatMap(\.components).count, catalog.components.count)
        // Ohne Swift-Pakete fehlt die Gruppe.
        XCTAssertEqual(
            catalog.sections().contains { $0.group == .swift }, catalog.components.contains { $0.group == .swift })
    }

    func testBrokenOrMissingFileThrows() throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "licenses-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: file) }
        XCTAssertThrowsError(try LicenseCatalog.load(contentsOf: file))
        let broken = [
            "{", #"{"components":[],"texts":[]}"#,
            #"{"components":[{"name":"a","version":null,"group":"rust","licenses":[],"url":null,"texts":[1]}],"texts":["b"]}"#,
        ]
        for content in broken {
            try Data(content.utf8).write(to: file)
            XCTAssertThrowsError(try LicenseCatalog.load(contentsOf: file), content)
        }
    }
}
