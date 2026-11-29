// Feld zum Tippen eines Textfelds, über seiner Stelle auf der Seite: Klartext in der Farbe
// und Schriftgröße des Felds mal Zoom, ohne Rahmen und Hintergrund wie später auf der Seite
// (docs/app.md, Abschnitt „Notizen, Textfelder und Formen“). Scrollen, Escape und ein Klick
// daneben schließen es; geschrieben wird mit dem ersten Zeichen, nach der Pause und beim
// Schließen.
import SwiftUI

struct TextBoxEditorView: View {
    let model: MarkupModel
    let editor: MarkupModel.TextBoxEditor
    @FocusState private var focused: Bool

    var body: some View {
        TextEditor(text: Binding(get: { editor.text }, set: { model.editText($0) }))
            .font(.system(size: editor.fontSize * editor.zoom))
            .foregroundStyle(Color(cgColor: MarkupColor.cgColor(hex: editor.color)))
            .scrollContentBackground(.hidden)
            .scrollDisabled(true)
            .padding(.horizontal, -5 + TextBoxLayout.padding * editor.zoom)
            .frame(width: editor.rect.width * editor.zoom, height: editor.rect.height * editor.zoom, alignment: .topLeading)
            .overlay {
                // Nur beim Tippen ein feiner Rahmen, damit das Feld zu finden ist.
                Rectangle().strokeBorder(Color.accentColor.opacity(0.5), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            }
            .offset(x: editor.origin.x, y: editor.origin.y)
            .focused($focused)
            .onAppear { focused = true }
            .reportsRemovedTyping()
            .onKeyPress(.escape) {
                model.closeTextBox()
                return .handled
            }
            .accessibilityLabel("Textfeld")
    }
}
