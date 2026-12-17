// Feld zum Tippen eines Textfelds, über seiner Stelle auf der Seite: Klartext in der Farbe
// und Schriftgröße des Felds mal Zoom, ohne Rahmen und Hintergrund wie später auf der Seite
// (docs/app.md, Abschnitt „Notizen, Textfelder und Formen“). Scrollen, Escape und ein Klick
// daneben schließen es; geschrieben wird mit dem ersten Zeichen, nach der Pause und beim
// Schließen. Läge es unter dem unteren Rand der sichtbaren Fläche (auf dem iPad hinter der
// Bildschirmtastatur), rückt es beim Tippen darüber, mit Hintergrund; die Seite bleibt stehen,
// geschrieben wird die gewählte Stelle (#258). Beim Tippen hält das Feld seinen Text selbst und
// gibt jeden Stand an das Modell weiter, statt ihn bei jedem Neuzeichnen vom Modell zurückzubekommen;
// so kann kein älterer Stand Getipptes überschreiben (#207). Ein anderes geöffnetes Feld bekommt
// über `.id(editor.key)` eine neue Ansicht und nimmt seinen Text neu aus dem Modell.
import SwiftUI

struct TextBoxEditorView: View {
    let model: MarkupModel
    let editor: MarkupModel.TextBoxEditor
    /// Die sichtbare Fläche der Überlagerung; auf dem iPad endet sie über der Tastatur (#241).
    let visible: CGSize
    @FocusState private var focused: Bool
    /// Der getippte Text; das Modell setzt ihn nur beim Öffnen (#207).
    @State private var text: String

    init(model: MarkupModel, editor: MarkupModel.TextBoxEditor, visible: CGSize) {
        self.model = model
        self.editor = editor
        self.visible = visible
        _text = State(initialValue: editor.text)
    }

    var body: some View {
        let height = editor.rect.height * editor.zoom
        let top = TextBoxLayout.editingTop(origin: editor.origin.y, height: height, visibleHeight: visible.height)
        let lifted = top < editor.origin.y
        // Jeder Stand geht sofort an das Modell, nicht erst beim nächsten Neuzeichnen: Escape
        // oder Scrollen gleich nach dem letzten Zeichen schreibt es so mit.
        TextEditor(text: Binding(get: { text }, set: { text = $0; model.editText($0) }))
            .font(.system(size: editor.fontSize * editor.zoom))
            .foregroundStyle(Color(cgColor: MarkupColor.cgColor(hex: editor.color)))
            .scrollContentBackground(.hidden)
            .scrollDisabled(true)
            .padding(.horizontal, -5 + TextBoxLayout.padding * editor.zoom)
            .frame(width: editor.rect.width * editor.zoom, height: height, alignment: .topLeading)
            .background {
                // Angehoben steht das Feld über fremdem Seiteninhalt; der Hintergrund hält den
                // Text lesbar.
                if lifted { Rectangle().fill(.regularMaterial) }
            }
            .overlay {
                // Nur beim Tippen ein feiner Rahmen, damit das Feld zu finden ist.
                Rectangle().strokeBorder(Color.accentColor.opacity(0.5), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            }
            .offset(x: editor.origin.x, y: top)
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
