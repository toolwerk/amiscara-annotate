import SwiftUI
import UniformTypeIdentifiers

extension UTType {
    /// Markdown-Datei (`.md`); ohne bekannten Typ einfacher Text.
    static let markdownFile = UTType(filenameExtension: "md", conformingTo: .plainText) ?? .plainText
}

extension MarkdownExportModel.Format {
    /// Dateityp für den Dialog zum Sichern.
    var contentType: UTType {
        switch self {
        case .markdown: .markdownFile
        case .json: .json
        }
    }
}

/// Die Datei, die „Exportieren…“ schreibt: der Text der Vorschau in UTF-8, als Markdown
/// oder JSON.
struct MarkdownFile: FileDocument {
    static let readableContentTypes: [UTType] = [.markdownFile, .json]

    var text: String

    init(text: String) {
        self.text = text
    }

    init(configuration: ReadConfiguration) throws {
        text = configuration.file.regularFileContents.flatMap { String(data: $0, encoding: .utf8) } ?? ""
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: Data(text.utf8))
    }
}

/// „Exportieren“ (#42, #44, docs/app.md, Abschnitt „Export“): Format wählen, bei Markdown
/// die Vorlage, die Datei als Quelltext ansehen, dann an einen frei gewählten Ort sichern.
struct MarkdownExportSheet: View {
    @Bindable var model: MarkdownExportModel
    @Environment(\.dismiss) private var dismiss
    @State private var exporting = false
    @State private var confirmDelete = false

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 12) {
                Picker(
                    "Format",
                    selection: Binding(get: { model.format }, set: { model.choose(format: $0) })
                ) {
                    Text("Markdown").tag(MarkdownExportModel.Format.markdown)
                    Text("JSON (W3C)").tag(MarkdownExportModel.Format.json)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                if model.format == .markdown {
                    templateRow
                }
                ScrollView {
                    Text(verbatim: model.shownText)
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                        .padding(8)
                }
                .background(.background.secondary, in: RoundedRectangle(cornerRadius: 6))
                .accessibilityLabel(Text("Vorschau"))
                if let hint = model.rightsHint {
                    Label(hint, systemImage: "lock")
                        .foregroundStyle(.readableSecondary)
                }
                if model.format == .markdown, let issue = model.issue {
                    Label(issue.message, systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.readableRed)
                }
            }
            .padding()
            .navigationTitle(Text("Exportieren"))
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Abbrechen") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Exportieren…") { exporting = true }
                        .disabled(model.exportText == nil)
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 620, minHeight: 520)
        #endif
        .fileExporter(
            isPresented: $exporting, document: MarkdownFile(text: model.exportText ?? ""),
            contentType: model.format.contentType, defaultFilename: model.fileStem
        ) { result in
            switch result {
            case .success: dismiss()
            case .failure(let error):
                model.message = String(localized: "Die Datei ließ sich nicht sichern: \(error.localizedDescription)")
            }
        }
        .sheet(
            isPresented: Binding(get: { model.editor != nil }, set: { if !$0 { model.editor = nil } })
        ) {
            TemplateEditorSheet(model: model)
        }
        .alert(
            "Vorlage löschen?", isPresented: $confirmDelete
        ) {
            Button("Abbrechen", role: .cancel) {}
            Button("Löschen", role: .destructive) { model.deleteChosen() }
        } message: {
            Text("Die Vorlage wird von diesem Gerät gelöscht.")
        }
        .alert(
            "Export",
            isPresented: Binding(get: { model.message != nil }, set: { if !$0 { model.message = nil } }),
            presenting: model.message
        ) { _ in
            Button("OK") { model.message = nil }
        } message: { message in
            Text(message)
        }
    }

    private var isOwn: Bool {
        if case .own = model.choice { true } else { false }
    }

    private var templateRow: some View {
        HStack {
            Picker(
                "Vorlage",
                selection: Binding(get: { model.choice }, set: { model.choose($0) })
            ) {
                Text("Standard (Obsidian)").tag(MarkdownExportModel.Choice.standard)
                ForEach(model.names, id: \.self) { name in
                    Text(verbatim: name).tag(MarkdownExportModel.Choice.own(name))
                }
            }
            .readablePicker()
            .fixedSize()
            Spacer()
            Button("Neue Vorlage") { model.startNew() }
            Button("Bearbeiten") { model.startEdit() }
                .disabled(!isOwn)
            DestructiveButton("Löschen") { confirmDelete = true }
                .disabled(!isOwn)
        }
    }
}

/// Name und Text einer eigenen Vorlage, mit dem Fehler im Text, bevor sie gesichert wird.
private struct TemplateEditorSheet: View {
    @Bindable var model: MarkdownExportModel

    var body: some View {
        NavigationStack {
            if let editor = model.editor {
                form(editor)
            }
        }
        #if os(macOS)
        .frame(minWidth: 620, minHeight: 520)
        #endif
    }

    private func form(_ editor: MarkdownExportModel.Editor) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            TextField("Name", text: binding(\.name))
                .textFieldStyle(.roundedBorder)
            TextEditor(text: binding(\.text))
                .font(.system(.callout, design: .monospaced))
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .border(.separator)
            Text(verbatim: model.placeholderHint)
                .font(.caption)
                .foregroundStyle(.readableSecondary)
            if let issue = editor.saveIssue ?? model.issue(of: editor) {
                Label(issue.message, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.readableRed)
            }
        }
        .padding()
        .navigationTitle(editor.original == nil ? Text("Neue Vorlage") : Text("Vorlage bearbeiten"))
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Abbrechen") { model.editor = nil }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Sichern") { model.saveEditor() }
                    .disabled(!model.canSave(editor))
            }
        }
    }

    /// Bindung an ein Feld der Vorlage in Arbeit; jede Änderung löscht den Fehler beim Sichern.
    private func binding(_ field: WritableKeyPath<MarkdownExportModel.Editor, String>) -> Binding<String> {
        Binding(
            get: { model.editor?[keyPath: field] ?? "" },
            set: { value in
                guard var editor = model.editor else { return }
                editor[keyPath: field] = value
                editor.saveIssue = nil
                model.editor = editor
            })
    }
}
