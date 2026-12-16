import Foundation
import Observation

/// Fehler einer Vorlage oder der Ablage der Vorlagen, wie der Kern ihn meldet (#42,
/// docs/export.md).
enum TemplateIssue: Error, Equatable, Sendable {
    enum Problem: Equatable, Sendable {
        case unknownName
        case unclosed
        case unexpectedClose
        case unterminated
        /// Größer als `maxBytes` Bytes.
        case tooLarge(maxBytes: Int)
    }

    /// Der Name taugt nicht für eine Vorlage.
    case invalidName
    /// Eine andere Vorlage heißt schon so.
    case exists
    /// Ein Fehler im Text, in Zeile `line` (ab 1), mit dem betroffenen Namen.
    case template(line: Int, problem: Problem, name: String)
    /// Lesen oder Schreiben scheiterte.
    case failed(String)

    /// Meldung für den Nutzer.
    var message: String {
        switch self {
        case .invalidName:
            String(localized: "Der Name ist nicht möglich: leer, zu lang, mit / \\ : oder „Standard“.")
        case .exists: String(localized: "Eine Vorlage mit diesem Namen gibt es schon.")
        case .template(let line, let problem, let name):
            switch problem {
            case .unknownName: String(localized: "Zeile \(line): Unbekannter Platzhalter {{\(name)}}")
            case .unclosed: String(localized: "Zeile \(line): Der Abschnitt {{#\(name)}} ist nicht geschlossen.")
            case .unexpectedClose: String(localized: "Zeile \(line): {{/\(name)}} ohne passenden Abschnitt")
            case .unterminated: String(localized: "Zeile \(line): {{ ohne }} in derselben Zeile")
            case .tooLarge(let maxBytes): String(localized: "Die Vorlage ist größer als \(maxBytes / 1024) KB.")
            }
        case .failed(let detail): String(localized: "Die Vorlage ließ sich nicht lesen oder sichern: \(detail)")
        }
    }
}

/// Was der Export eines Dokuments zeigt, einmal gelesen; jede Vorlage schreibt daraus.
protocol MarkdownSource: AnyObject, Sendable {
    func render(template: String) -> Result<String, TemplateIssue>
    /// Dateiname aus dem Titel, mit `.md`.
    var fileName: String { get }
    /// Zahl der Annotationen im Export.
    var count: Int { get }
    /// Alle Annotationen des Dokuments als W3C Annotation Collection (#44); nil, solange die
    /// Datei kein Dokument ist.
    var json: String? { get }
    /// Ob das PDF das Kopieren von Text verbietet; dann fehlen alle Zitate im Export (#44).
    var quotesWithheld: Bool { get }
}

/// Liest, was der Export eines Dokuments zeigt; in der App `CoreMarkupStore`. `today` ist der
/// Tag (`yyyy-mm-dd`), `now` die Zeit des Exports (`yyyy-mm-ddThh:mm:ssZ`).
protocol MarkdownExporter: AnyObject, Sendable {
    func markdownSource(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, file: String, today: String, now: String
    ) async throws(MarkupFailure) -> any MarkdownSource
}

/// Die eigenen Vorlagen dieses Geräts (Datenordner der App, `templates/`); in der App
/// `CoreExportTemplates`, in den Tests eine Attrappe.
protocol ExportTemplateStore: AnyObject {
    /// Die eingebaute Vorlage für einen Notiz-Vault.
    var standardText: String { get }
    /// Alle Platzhalter, die eine Vorlage kennt, für den Hinweis im Editor.
    var placeholders: [String] { get }
    /// Fehler im Text, nil für eine gültige Vorlage.
    func check(_ text: String) -> TemplateIssue?
    func list() throws(TemplateIssue) -> [String]
    func text(_ name: String) throws(TemplateIssue) -> String
    func save(_ name: String, text: String) throws(TemplateIssue)
    func rename(_ old: String, to new: String) throws(TemplateIssue)
    func delete(_ name: String) throws(TemplateIssue)
}

/// Das Sheet „Exportieren“ (#42, #44, docs/app.md, Abschnitt „Export“): Format Markdown
/// oder JSON, bei Markdown Auswahl der Vorlage und eigene Vorlagen, Vorschau als Quelltext.
/// Geschrieben wird erst über den Dialog zum Sichern; was er schreibt, ist genau die Vorschau.
@MainActor
@Observable
final class MarkdownExportModel {
    enum Choice: Hashable {
        case standard
        case own(String)
    }

    /// Format der Datei; der Rohwert steht in den UserDefaults.
    enum Format: String, CaseIterable, Hashable {
        /// Markdown über eine Vorlage (#42).
        case markdown
        /// W3C Annotation Collection mit allen Annotationen (#44).
        case json

        /// Endung der Datei.
        var fileExtension: String {
            switch self {
            case .markdown: "md"
            case .json: "json"
            }
        }
    }

    /// Eine Vorlage in Arbeit: neu (ohne `original`) oder eine eigene unter `original`.
    struct Editor: Equatable {
        let original: String?
        var name: String
        var text: String
        /// Fehler beim Sichern (Name), der Fehler im Text kommt aus `issue(of:)`.
        var saveIssue: TemplateIssue?
    }

    /// Schlüssel der zuletzt gewählten Vorlage in den UserDefaults; ohne Wert die eingebaute.
    static let defaultsKey = "markdownExportTemplate"
    /// Schlüssel des zuletzt gewählten Formats in den UserDefaults; ohne Wert Markdown.
    static let formatKey = "exportFormat"

    let source: any MarkdownSource
    @ObservationIgnored private let templates: any ExportTemplateStore
    @ObservationIgnored private let defaults: UserDefaults

    /// Die eigenen Vorlagen.
    private(set) var names: [String] = []
    private(set) var format: Format = .markdown
    private(set) var choice: Choice = .standard
    /// Text der gewählten Vorlage.
    private(set) var templateText = ""
    /// Die Datei, wie sie geschrieben würde; leer bei einem Fehler der Vorlage.
    private(set) var preview = ""
    /// Fehler der gewählten Vorlage.
    private(set) var issue: TemplateIssue?
    /// Meldung nach einem gescheiterten Lesen, Sichern oder Löschen.
    var message: String?
    var editor: Editor?

    init(source: any MarkdownSource, templates: any ExportTemplateStore, defaults: UserDefaults) {
        self.source = source
        self.templates = templates
        self.defaults = defaults
        reloadNames()
        if let stored = defaults.string(forKey: Self.defaultsKey), names.contains(stored) {
            choice = .own(stored)
        }
        if let stored = defaults.string(forKey: Self.formatKey).flatMap(Format.init(rawValue:)) {
            format = stored
        }
        refresh()
    }

    /// Hinweis unter der Vorschau, wenn das PDF das Kopieren verbietet; sonst nil.
    var rightsHint: String? {
        source.quotesWithheld
            ? String(localized: "Dieses PDF erlaubt kein Kopieren von Text. Zitate fehlen im Export, Notizen sind dabei.")
            : nil
    }

    /// Die Vorschau im gewählten Format.
    var shownText: String {
        switch format {
        case .markdown: preview
        case .json: source.json ?? ""
        }
    }

    /// Hinweis unter dem Editor: alle Platzhalter, wie der Kern sie kennt.
    var placeholderHint: String {
        String(localized: "Platzhalter: \(templates.placeholders.joined(separator: ", "))")
    }

    /// Der Text, den „Exportieren…“ schreibt; nil bei einem Fehler der Vorlage oder ohne
    /// JSON.
    var exportText: String? {
        switch format {
        case .markdown: issue == nil ? preview : nil
        case .json: source.json
        }
    }

    /// Dateiname ohne Endung, für den Dialog zum Sichern; die Endung kommt aus dem Format.
    var fileStem: String {
        let name = source.fileName
        return name.hasSuffix(".md") ? String(name.dropLast(3)) : name
    }

    func choose(format: Format) {
        self.format = format
        defaults.set(format.rawValue, forKey: Self.formatKey)
    }

    func choose(_ choice: Choice) {
        self.choice = choice
        switch choice {
        case .standard: defaults.removeObject(forKey: Self.defaultsKey)
        case .own(let name): defaults.set(name, forKey: Self.defaultsKey)
        }
        refresh()
    }

    /// Neue Vorlage als Kopie der gewählten.
    func startNew() {
        let base: String
        switch choice {
        case .standard: base = String(localized: "Eigene Vorlage")
        case .own(let name): base = String(localized: "\(name) Kopie")
        }
        editor = Editor(original: nil, name: uniqueName(base), text: templateText)
    }

    /// Bearbeitet die gewählte eigene Vorlage; die eingebaute bleibt, wie sie ist.
    func startEdit() {
        guard case .own(let name) = choice else { return }
        editor = Editor(original: name, name: name, text: templateText)
    }

    /// Fehler im Text der Vorlage in Arbeit.
    func issue(of editor: Editor) -> TemplateIssue? {
        templates.check(editor.text)
    }

    /// Ob die Vorlage in Arbeit gesichert werden kann.
    func canSave(_ editor: Editor) -> Bool {
        !editor.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && issue(of: editor) == nil
    }

    /// Sichert die Vorlage in Arbeit und wählt sie; true, wenn gesichert.
    @discardableResult
    func saveEditor() -> Bool {
        guard var editor else { return false }
        let name = editor.name.trimmingCharacters(in: .whitespacesAndNewlines)
        do throws(TemplateIssue) {
            if let original = editor.original, original != name {
                try templates.rename(original, to: name)
                // Umbenannt ist umbenannt, auch wenn das Sichern danach scheitert.
                editor = Editor(original: name, name: editor.name, text: editor.text)
                reloadNames()
                choice = .own(name)
                defaults.set(name, forKey: Self.defaultsKey)
            } else if editor.original == nil, names.contains(where: { $0.lowercased() == name.lowercased() }) {
                throw .exists
            }
            try templates.save(name, text: editor.text)
        } catch {
            editor.saveIssue = error
            self.editor = editor
            return false
        }
        self.editor = nil
        reloadNames()
        choose(.own(name))
        return true
    }

    /// Löscht die gewählte eigene Vorlage; danach gilt die eingebaute.
    func deleteChosen() {
        guard case .own(let name) = choice else { return }
        do throws(TemplateIssue) {
            try templates.delete(name)
        } catch {
            message = error.message
            return
        }
        reloadNames()
        choose(.standard)
    }

    private func reloadNames() {
        do throws(TemplateIssue) {
            names = try templates.list()
        } catch {
            names = []
            message = error.message
        }
    }

    /// Liest die gewählte Vorlage und schreibt die Vorschau neu. Lässt sich eine eigene nicht
    /// lesen, gilt die eingebaute.
    private func refresh() {
        switch choice {
        case .standard:
            templateText = templates.standardText
        case .own(let name):
            do throws(TemplateIssue) {
                templateText = try templates.text(name)
            } catch {
                message = error.message
                choice = .standard
                defaults.removeObject(forKey: Self.defaultsKey)
                templateText = templates.standardText
            }
        }
        switch source.render(template: templateText) {
        case .success(let text):
            preview = text
            issue = nil
        case .failure(let error):
            preview = ""
            issue = error
        }
    }

    /// `base`, bei einer vorhandenen Vorlage dieses Namens mit Zahl dahinter.
    private func uniqueName(_ base: String) -> String {
        let taken = Set(names.map { $0.lowercased() })
        guard taken.contains(base.lowercased()) else { return base }
        var number = 2
        while taken.contains("\(base) \(number)".lowercased()) { number += 1 }
        return "\(base) \(number)"
    }
}
