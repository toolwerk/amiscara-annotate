// Tags einer Annotation setzen und entfernen, mit Vorschlägen aus den Tags des Dokuments
// (docs/app.md, Abschnitt „Annotationsliste und Lesezeichen“). Aus „Tags…“ im Menü einer
// Annotation und im Kontextmenü der Liste.
import SwiftUI

struct TagEditor: View {
    let markups: MarkupModel
    /// Kennung der Annotation, Markierung oder Lesezeichen.
    let id: String

    @State private var input = ""
    @FocusState private var focused: Bool

    /// Höchstens so viele Vorschläge.
    private static let suggestionLimit = 8

    var body: some View {
        let tags = markups.tags(of: id)
        VStack(alignment: .leading, spacing: 8) {
            Text("Tags")
                .font(.headline)
            if tags.isEmpty {
                Text("Noch keine Tags.")
                    .font(.callout)
                    .foregroundStyle(.readableSecondary)
            } else {
                ForEach(tags, id: \.self) { tag in
                    HStack {
                        Text(verbatim: "#\(tag)")
                            .lineLimit(1)
                        Spacer(minLength: 8)
                        Button {
                            Task { await markups.removeTag(tag, from: id) }
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .foregroundStyle(.readableSecondary)
                        }
                        .buttonStyle(.borderless)
                        .help("Tag entfernen")
                        .accessibilityLabel(Text("Tag \(tag) entfernen"))
                    }
                }
            }
            TextField("Tag hinzufügen", text: $input, prompt: Text("Tag hinzufügen").foregroundStyle(.readableSecondary))
                .textFieldStyle(.roundedBorder)
                .focused($focused)
                .onSubmit { add(input) }
                #if os(iOS)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                #endif
            let suggestions = suggestions(excluding: tags)
            if !suggestions.isEmpty {
                Text("Vorschläge")
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
                ForEach(suggestions, id: \.self) { tag in
                    Button {
                        add(tag)
                    } label: {
                        Text(verbatim: "#\(tag)")
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                }
            }
        }
        .padding(14)
        .frame(width: 240)
        .opaquePopover()
        .onAppear { focused = true }
    }

    private func add(_ text: String) {
        input = ""
        Task { await markups.addTag(text, to: id) }
    }

    /// Tags des Dokuments, die die Annotation noch nicht hat und die mit der Eingabe
    /// beginnen (ohne führendes #, Groß- und Kleinschreibung egal).
    private func suggestions(excluding tags: [String]) -> [String] {
        let typed = input.trimmingCharacters(in: .whitespaces).drop { $0 == "#" }.lowercased()
        return Array(
            markups.documentTags
                .filter { !tags.contains($0) && (typed.isEmpty || $0.lowercased().hasPrefix(typed)) }
                .prefix(Self.suggestionLimit))
    }
}
