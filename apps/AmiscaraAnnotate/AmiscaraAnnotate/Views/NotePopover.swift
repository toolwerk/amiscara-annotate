// Fenster der Notiz einer Markierung: Kopf mit Autor und Zeit, beim Tippen Klartext, sonst
// die Notiz in Markdown, und andere Fassungen eines anderen Geräts zum Übernehmen oder
// Verwerfen (docs/app.md, Abschnitt „Markierungen“).
import SwiftUI

struct NotePopover: View {
    let model: MarkupModel
    let editor: MarkupModel.NoteEditor
    @FocusState private var focused: Bool

    private var item: MarkupItem? { model.markups.first { $0.id == editor.markup } }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(header)
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
                Spacer()
                Button {
                    model.closeNote()
                } label: {
                    Label("Notiz schließen", systemImage: "xmark")
                        .labelStyle(.iconOnly)
                }
                .buttonStyle(.borderless)
                .keyboardShortcut(.cancelAction)
            }
            if editor.editing {
                TextEditor(text: Binding(get: { editor.text }, set: { model.editNote($0) }))
                    .font(.body)
                    .scrollContentBackground(.hidden)
                    .frame(minHeight: 90, maxHeight: 200)
                    .focused($focused)
                    .onAppear { focused = true }
                    .reportsRemovedTyping()
                Button("Fertig") { model.setNoteEditing(false) }
                    .controlSize(.small)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            } else {
                Text(rendered)
                    .font(.body)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, minHeight: 40, alignment: .topLeading)
                    .contentShape(Rectangle())
                    .onTapGesture { model.setNoteEditing(true) }
                    .help("Zum Bearbeiten klicken")
                Button("Bearbeiten") { model.setNoteEditing(true) }
                    .controlSize(.small)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            ForEach(item?.otherNotes ?? [], id: \.self) { version in
                VStack(alignment: .leading, spacing: 4) {
                    Divider()
                    Text("Andere Fassung")
                        .font(.caption.bold())
                    Text(version.text ?? String(localized: "(ohne Notiz)"))
                        .font(.callout)
                        .foregroundStyle(.readableSecondary)
                    HStack {
                        Button("Übernehmen") { Task { await model.takeVersion(version) } }
                        Button("Verwerfen") { Task { await model.discardVersion(version) } }
                    }
                    .controlSize(.small)
                }
            }
        }
        .padding(12)
        .frame(width: 300)
        .overlaySurface(RoundedRectangle(cornerRadius: 10))
        .shadow(radius: 8, y: 3)
    }

    /// „Notiz · Ich · 10:41“: ohne Autorname „Ich“ für eigene, sonst „Anderes Gerät“.
    private var header: String {
        let author = item?.author ?? (item?.own == false ? String(localized: "Anderes Gerät") : String(localized: "Ich"))
        guard let time = item?.time else { return String(localized: "Notiz · \(author)") }
        return String(localized: "Notiz · \(author) · \(time.formatted(date: .omitted, time: .shortened))")
    }

    /// Die Notiz in Markdown; was sich nicht lesen lässt, als Klartext. Links bleiben als
    /// Text stehen, öffnen aber nichts: Notizen kommen auch von anderen Geräten, und eine
    /// Adresse öffnet die App nur nach der Rückfrage „Link öffnen?“ (Abschnitt „Links“).
    private var rendered: AttributedString {
        let text = editor.text
        guard !text.isEmpty else { return AttributedString(String(localized: "Notiz schreiben…")) }
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        guard var parsed = try? AttributedString(markdown: text, options: options) else {
            return AttributedString(text)
        }
        for run in parsed.runs where run.link != nil {
            parsed[run.range].link = nil
        }
        return parsed
    }
}
