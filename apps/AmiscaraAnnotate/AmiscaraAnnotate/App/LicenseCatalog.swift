import Foundation

/// Lizenzen der Bibliotheken von Dritten (#54): liest `licenses.json`, erzeugt von
/// `scripts/licenses.sh` (docs/app.md, Abschnitt „Lizenzen“).
struct LicenseCatalog: Decodable, Sendable {
    enum Group: String, CaseIterable, Decodable, Sendable {
        case pdfium, rust, std, swift
    }

    struct Component: Decodable, Hashable, Identifiable, Sendable {
        let name: String
        let version: String?
        let group: Group
        /// SPDX-Kennungen, leer bei PDFium und Swift-Paketen.
        let licenses: [String]
        let url: URL?
        /// Stellen in `LicenseCatalog.texts`.
        let texts: [Int]

        var id: String { "\(group.rawValue)/\(name)/\(version ?? "")" }
        var license: String { licenses.joined(separator: ", ") }
        /// Name mit Version, wie ihn die Liste zeigt.
        var title: String { version.map { "\(name) \($0)" } ?? name }
    }

    struct Section: Identifiable, Sendable {
        let group: Group
        let components: [Component]
        var id: Group { group }
    }

    enum Failure: Error {
        case missing
        case invalid
    }

    let components: [Component]
    let texts: [String]

    static func load(from bundle: Bundle) throws -> LicenseCatalog {
        guard let url = bundle.url(forResource: "licenses", withExtension: "json") else { throw Failure.missing }
        return try load(contentsOf: url)
    }

    static func load(contentsOf url: URL) throws -> LicenseCatalog {
        let catalog = try JSONDecoder().decode(LicenseCatalog.self, from: Data(contentsOf: url))
        guard !catalog.components.isEmpty,
            catalog.components.allSatisfy({ component in
                !component.texts.isEmpty && component.texts.allSatisfy(catalog.texts.indices.contains)
            })
        else { throw Failure.invalid }
        return catalog
    }

    /// Gruppen mit Treffern in Name oder Lizenz, ohne Rücksicht auf Groß- und Kleinschreibung;
    /// ohne Suchtext alle. Leere Gruppen fehlen.
    func sections(matching search: String = "") -> [Section] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
        return Group.allCases.compactMap { group in
            let found = components.filter { component in
                component.group == group
                    && (query.isEmpty || component.title.localizedStandardContains(query)
                        || component.license.localizedStandardContains(query))
            }
            return found.isEmpty ? nil : Section(group: group, components: found)
        }
    }

    /// Lizenztexte einer Komponente in Absätzen, damit lange Texte flüssig scrollen.
    func paragraphs(of component: Component) -> [[String]] {
        component.texts.map { index in
            texts[index].components(separatedBy: "\n\n")
                .map { $0.trimmingCharacters(in: .newlines) }
                .filter { !$0.isEmpty }
        }
    }
}
