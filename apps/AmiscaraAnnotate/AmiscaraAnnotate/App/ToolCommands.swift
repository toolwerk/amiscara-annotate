// Menüs „Werkzeuge“ und „Markieren“ und die Frage nach einer Seite: damit geht alles, was sonst
// Maus oder Finger brauchen, auch mit der Tastatur (docs/barrierefreiheit.md, Abschnitt
// „Tastatur“).
import SwiftUI

/// Stand und Befehle der Markierungen für das Fenster im Vordergrund.
struct MarkActions {
    let tool: MarkupModel.Tool?
    let canMark: Bool
    let colors: [MarkupColor]
    /// Farbe für die nächste Markierung (`#RRGGBB`).
    let color: String
    /// Ob „Notiz“ einer Auswahl oder Annotation gilt, statt auf der Seite zu entstehen.
    let hasNoteTarget: Bool
    let choose: (MarkupModel.Tool?) -> Void
    let mark: (MarkupType) -> Void
    let chooseColor: (Int) -> Void
    let writeNote: () -> Void
    let writeTextBox: () -> Void
}

/// Menü „Werkzeuge“: alle Werkzeuge ohne Kürzel. Ihre Buchstaben (`ToolKey`) nimmt nur die
/// Seite, weil ein Menükürzel ohne ⌘ sie auch beim Tippen einem Feld wegnähme.
struct ToolCommands: Commands {
    @FocusedValue(\.markCommands) private var actions

    var body: some Commands {
        CommandMenu("Werkzeuge") {
            toggle(nil)
            #if os(macOS)
            toggle(.hand)
            #endif
            Divider()
            ForEach(InkTool.choices, id: \.self) { toggle(.ink($0)) }
            toggle(.eraser)
            Divider()
            toggle(.note)
            toggle(.textbox)
            ForEach(MarkupType.shapes, id: \.self) { toggle(.shape($0)) }
        }
    }

    private func toggle(_ tool: MarkupModel.Tool?) -> some View {
        Toggle(
            ToolLabel.of(tool).0,
            isOn: Binding(get: { actions != nil && actions?.tool == tool }, set: { actions?.choose($0 ? tool : nil) })
        )
        .disabled(actions == nil || (actions?.canMark != true && tool != nil && tool != .hand))
    }
}

/// Menü „Markieren“: Arten und Farben für die Auswahl, Notiz und Textfeld.
struct MarkCommands: Commands {
    @FocusedValue(\.markCommands) private var actions

    var body: some Commands {
        CommandMenu("Markieren") {
            Group {
                button(.highlight).keyboardShortcut("h", modifiers: [.command, .shift])
                button(.underline).keyboardShortcut("u", modifiers: [.command, .shift])
                button(.strikeout)
                button(.squiggly)
                Divider()
                Menu("Farbe") {
                    ForEach(Array((actions?.colors ?? MarkupColor.defaults).enumerated()), id: \.element.id) { index, color in
                        Toggle(
                            color.meaning.map { "\(color.name): \($0)" } ?? color.name,
                            isOn: Binding(
                                get: { actions?.color.uppercased() == color.id }, set: { _ in actions?.chooseColor(index) }))
                            .keyboardShortcut(Self.shortcut(index))
                    }
                }
                Divider()
                Button {
                    actions?.writeNote()
                } label: {
                    actions?.hasNoteTarget == true ? Text("Notiz zur Auswahl") : Text("Notiz auf der Seite")
                }
                .keyboardShortcut("n", modifiers: [.command, .option])
                Button("Textfeld auf der Seite") { actions?.writeTextBox() }
                    .keyboardShortcut("t", modifiers: [.command, .option, .shift])
            }
            .disabled(actions?.canMark != true)
        }
    }

    private func button(_ type: MarkupType) -> some View {
        Button(MarkupMenu.label(of: type).0) { actions?.mark(type) }
    }

    /// ⌃1 bis ⌃9 nach der Reihenfolge der Farben.
    private static func shortcut(_ index: Int) -> KeyboardShortcut? {
        guard (0..<9).contains(index), let digit = "\(index + 1)".first else { return nil }
        return KeyboardShortcut(KeyEquivalent(digit), modifiers: .control)
    }
}

/// „Gehe zu“ › „Seite…“: fragt nach der Nummer und springt hin, mit Eintrag für Zurück.
struct PageNumberAlert: ViewModifier {
    @Binding var isShown: Bool
    let model: DocumentModel?
    @State private var input = ""

    func body(content: Content) -> some View {
        content
            .alert("Gehe zu Seite", isPresented: $isShown) {
                TextField("Seite", text: $input)
                    #if os(iOS)
                    .keyboardType(.numberPad)
                    #endif
                Button("Abbrechen", role: .cancel) {}
                Button("Gehe zu") {
                    if let model, let page = PageNumber.page(input, count: model.pageCount) { model.jump(page: page) }
                }
                .keyboardShortcut(.defaultAction)
            } message: {
                Text("1 bis \(model?.pageCount ?? 1)")
            }
            .onChange(of: isShown) { _, shown in
                if shown { input = "" }
            }
    }
}
