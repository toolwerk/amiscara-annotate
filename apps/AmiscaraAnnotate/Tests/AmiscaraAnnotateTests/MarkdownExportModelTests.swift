import Foundation
import XCTest

/// Das Sheet „Exportieren“ mit Attrappen für Quelle und Vorlagen (#42, #44, docs/app.md,
/// Abschnitt „Export“). Die Vorlagensprache und das Ablegen der Vorlagen prüfen die Tests
/// von `annotate-export`.
@MainActor
final class MarkdownExportModelTests: XCTestCase {
    /// Schreibt jede Vorlage als „<Vorlage>|<Titel>“; `{{titel}}` ist ein Fehler.
    private final class FakeSource: MarkdownSource, @unchecked Sendable {
        let fileName = "Skript.md"
        let count = 2
        let json: String? = "{\"type\": \"AnnotationCollection\"}"
        let quotesWithheld: Bool

        init(quotesWithheld: Bool = false) {
            self.quotesWithheld = quotesWithheld
        }

        func render(template: String) -> Result<String, TemplateIssue> {
            if let issue = FakeTemplates.issue(template) { return .failure(issue) }
            return .success("\(template)|Skript")
        }
    }

    private final class FakeTemplates: ExportTemplateStore {
        var stored: [String: String] = [:]
        var failDelete = false
        var failSave = false
        let standardText = "STANDARD"
        let placeholders = ["title", "quote"]

        static func issue(_ text: String) -> TemplateIssue? {
            text.contains("{{titel}}") ? .template(line: 1, problem: .unknownName, name: "titel") : nil
        }

        func check(_ text: String) -> TemplateIssue? { Self.issue(text) }

        func list() throws(TemplateIssue) -> [String] {
            stored.keys.sorted { $0.lowercased() < $1.lowercased() }
        }

        func text(_ name: String) throws(TemplateIssue) -> String {
            guard let text = stored[name] else { throw .failed("fehlt") }
            return text
        }

        func save(_ name: String, text: String) throws(TemplateIssue) {
            guard name.lowercased() != "standard" else { throw .invalidName }
            if failSave { throw .failed("voll") }
            if let issue = Self.issue(text) { throw issue }
            stored[name] = text
        }

        func rename(_ old: String, to new: String) throws(TemplateIssue) {
            if old.lowercased() != new.lowercased(), stored.keys.contains(where: { $0.lowercased() == new.lowercased() }) {
                throw .exists
            }
            guard let text = stored.removeValue(forKey: old) else { throw .failed("fehlt") }
            stored[new] = text
        }

        func delete(_ name: String) throws(TemplateIssue) {
            if failDelete { throw .failed("gesperrt") }
            stored[name] = nil
        }
    }

    private let suiteName = "MarkdownExportModelTests"
    private var defaults: UserDefaults!
    private var templates: FakeTemplates!

    override func setUp() async throws {
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defaults.removePersistentDomain(forName: suiteName)
        templates = FakeTemplates()
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suiteName)
    }

    private func model(quotesWithheld: Bool = false) -> MarkdownExportModel {
        MarkdownExportModel(source: FakeSource(quotesWithheld: quotesWithheld), templates: templates, defaults: defaults)
    }

    func testStartsWithTheStandardTemplateAndItsPreview() {
        let model = model()
        XCTAssertEqual(model.choice, .standard)
        XCTAssertEqual(model.preview, "STANDARD|Skript")
        XCTAssertEqual(model.exportText, "STANDARD|Skript")
        XCTAssertNil(model.issue)
        XCTAssertEqual(model.fileStem, "Skript")
        XCTAssertEqual(model.placeholderHint, "Platzhalter: title, quote")
        XCTAssertEqual(
            TemplateIssue.template(line: 1, problem: .tooLarge(maxBytes: 65536), name: "").message,
            "Die Vorlage ist größer als 64 KB.")
    }

    func testANewTemplateIsSavedChosenAndRemembered() {
        let model = model()
        model.startNew()
        XCTAssertEqual(model.editor?.name, "Eigene Vorlage")
        XCTAssertEqual(model.editor?.text, "STANDARD")
        model.editor?.text = "# {{title}}"
        XCTAssertTrue(model.saveEditor())
        XCTAssertNil(model.editor)
        XCTAssertEqual(model.names, ["Eigene Vorlage"])
        XCTAssertEqual(model.choice, .own("Eigene Vorlage"))
        XCTAssertEqual(model.preview, "# {{title}}|Skript")
        XCTAssertEqual(defaults.string(forKey: MarkdownExportModel.defaultsKey), "Eigene Vorlage")

        // Der nächste Export beginnt mit derselben Vorlage; ein Duplikat bekommt eine Zahl.
        let again = self.model()
        XCTAssertEqual(again.choice, .own("Eigene Vorlage"))
        again.choose(.standard)
        again.startNew()
        XCTAssertEqual(again.editor?.name, "Eigene Vorlage 2")
        again.choose(.own("Eigene Vorlage"))
        again.startNew()
        XCTAssertEqual(again.editor?.name, "Eigene Vorlage Kopie")
    }

    func testAnErrorInTheTemplateBlocksSavingAndExport() throws {
        let model = model()
        model.startNew()
        model.editor?.text = "{{titel}}"
        let editor = try XCTUnwrap(model.editor)
        XCTAssertEqual(model.issue(of: editor), .template(line: 1, problem: .unknownName, name: "titel"))
        XCTAssertFalse(model.canSave(editor))
        XCTAssertEqual(
            TemplateIssue.template(line: 3, problem: .unknownName, name: "titel").message,
            "Zeile 3: Unbekannter Platzhalter {{titel}}")

        // Eine Vorlage mit Fehler, die von außen kam, zeigt den Fehler und exportiert nichts.
        templates.stored["Kaputt"] = "{{titel}}"
        let broken = self.model()
        broken.choose(.own("Kaputt"))
        XCTAssertNotNil(broken.issue)
        XCTAssertNil(broken.exportText)
        XCTAssertEqual(broken.preview, "")
    }

    func testANameTakenOrInvalidStaysInTheEditor() throws {
        templates.stored["Zettel"] = "z"
        let model = model()
        model.startNew()
        model.editor?.name = "zettel"
        XCTAssertFalse(model.saveEditor())
        XCTAssertEqual(model.editor?.saveIssue, .exists)
        model.editor?.name = "Standard"
        XCTAssertFalse(model.saveEditor())
        XCTAssertEqual(model.editor?.saveIssue, .invalidName)
        model.editor?.name = "   "
        XCTAssertFalse(model.canSave(try XCTUnwrap(model.editor)))
    }

    func testEditingRenamesAndDeletingGoesBackToTheStandard() {
        templates.stored["Zettel"] = "z"
        let model = model()
        model.choose(.own("Zettel"))
        model.startEdit()
        XCTAssertEqual(model.editor?.original, "Zettel")
        model.editor?.name = "Karten"
        model.editor?.text = "k"
        XCTAssertTrue(model.saveEditor())
        XCTAssertEqual(templates.stored, ["Karten": "k"])
        XCTAssertEqual(model.choice, .own("Karten"))

        templates.failDelete = true
        model.deleteChosen()
        XCTAssertNotNil(model.message)
        XCTAssertEqual(model.choice, .own("Karten"))

        templates.failDelete = false
        model.deleteChosen()
        XCTAssertEqual(model.choice, .standard)
        XCTAssertEqual(model.names, [])
        XCTAssertNil(defaults.string(forKey: MarkdownExportModel.defaultsKey))
    }

    func testARenameStaysWhenSavingFailsAfterwards() {
        templates.stored["A"] = "a"
        let model = model()
        model.choose(.own("A"))
        model.startEdit()
        model.editor?.name = "B"
        model.editor?.text = "b"
        templates.failSave = true
        XCTAssertFalse(model.saveEditor())
        XCTAssertEqual(model.editor?.original, "B")
        XCTAssertEqual(model.editor?.saveIssue, .failed("voll"))
        XCTAssertEqual(model.names, ["B"])
        XCTAssertEqual(model.choice, .own("B"))
        templates.failSave = false
        XCTAssertTrue(model.saveEditor())
        XCTAssertEqual(templates.stored, ["B": "b"])
    }

    func testTheStandardTemplateCannotBeEdited() {
        let model = model()
        model.startEdit()
        XCTAssertNil(model.editor)
    }

    func testJSONShowsAndWritesTheCollectionAndIsRemembered() {
        let model = model()
        XCTAssertEqual(model.format, .markdown)
        XCTAssertEqual(model.shownText, "STANDARD|Skript")
        model.choose(format: .json)
        XCTAssertEqual(model.shownText, "{\"type\": \"AnnotationCollection\"}")
        XCTAssertEqual(model.exportText, "{\"type\": \"AnnotationCollection\"}")
        XCTAssertEqual(model.format.fileExtension, "json")
        XCTAssertEqual(model.fileStem, "Skript")
        XCTAssertEqual(defaults.string(forKey: MarkdownExportModel.formatKey), "json")

        // Der nächste Export beginnt im selben Format; die Vorlage bleibt für Markdown gewählt.
        let again = self.model()
        XCTAssertEqual(again.format, .json)
        again.choose(format: .markdown)
        XCTAssertEqual(again.exportText, "STANDARD|Skript")
        XCTAssertEqual(again.format.fileExtension, "md")
    }

    func testAnErrorInTheTemplateDoesNotBlockJSON() {
        templates.stored["Kaputt"] = "{{titel}}"
        let model = model()
        model.choose(.own("Kaputt"))
        XCTAssertNil(model.exportText)
        model.choose(format: .json)
        XCTAssertNotNil(model.exportText)
    }

    func testAPDFThatDeniesCopyingShowsTheHint() {
        XCTAssertNil(model().rightsHint)
        XCTAssertEqual(
            model(quotesWithheld: true).rightsHint,
            "Dieses PDF erlaubt kein Kopieren von Text. Zitate fehlen im Export, Notizen sind dabei.")
    }

    func testAnUnknownRememberedFormatFallsBackToMarkdown() {
        defaults.set("xfdf", forKey: MarkdownExportModel.formatKey)
        XCTAssertEqual(model().format, .markdown)
    }

    func testARememberedTemplateThatIsGoneFallsBackToTheStandard() {
        defaults.set("Weg", forKey: MarkdownExportModel.defaultsKey)
        let model = model()
        XCTAssertEqual(model.choice, .standard)
        XCTAssertEqual(model.preview, "STANDARD|Skript")
    }
}
