// Menü an einer Auswahl, Markierung, Notiz, einem Textfeld, einer Form oder Freihand, Hinweis für
// Kopien und mehrdeutige Dateien samt „Dokument wählen…“ (#164), das Fenster der Notiz und das Feld zum Tippen eines
// Textfelds, als Überlagerung der Kachelansicht (docs/app.md, Abschnitte „Markierungen“
// und „Notizen, Textfelder und Formen“).
import SwiftUI

/// Alles, was über der Kachelansicht einer Hälfte zu den Markierungen steht.
struct MarkupOverlay: View {
    let model: MarkupModel

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .topLeading) {
                Color.clear
                if let menu = model.menu {
                    MarkupMenu(model: model)
                        .fixedSize()
                        .modifier(Placed(at: menu.location, in: proxy.size, above: true))
                }
                if let note = model.note {
                    NotePopover(model: model, editor: note)
                        .modifier(Placed(at: note.location, in: proxy.size, above: false))
                }
                if let editor = model.textBox {
                    // Ein anderes Feld bekommt eine neue Ansicht mit seinem Text (#207).
                    TextBoxEditorView(model: model, editor: editor, visible: proxy.size)
                        .id(editor.key)
                }
            }
        }
        .overlay(alignment: .top) { notice }
        // Menü, Notiz oder Textfeld ist zu: Die Tasten gehören wieder der Seite.
        .onChange(of: model.hasOverlay) { _, open in
            if !open { model.canvas.source?.takeFocusBack() }
        }
        .alert(
            "Markierung", isPresented: Binding(get: { model.message != nil }, set: { if !$0 { model.message = nil } })
        ) {
            Button("OK", role: .cancel) { model.message = nil }
        } message: {
            Text(model.message ?? "")
        }
    }

    /// Hinweis für eine Kopie und eine mehrdeutige Datei, beim Setzen einer verwaisten
    /// Markierung, nach dem Neu-Verankern und zur Lesestelle eines anderen Geräts (#40).
    @ViewBuilder private var notice: some View {
        switch model.availability {
        case .copy:
            HStack(spacing: 10) {
                Text("Diese Datei ist eine Kopie eines Dokuments der Bibliothek.")
                Button("Als eigenes Dokument übernehmen") { Task { await model.adoptCopy() } }
                    .prominentButton()
                    .controlSize(.small)
            }
            .modifier(NoticeStyle())
        case .ambiguous:
            AmbiguousNotice(model: model)
                .modifier(NoticeStyle())
        default:
            if let placing = model.placing {
                PlacingBar(model: model, orphan: placing)
                    .modifier(NoticeStyle())
            } else if let summary = model.reanchorNotice {
                ReanchorNotice(model: model, summary: summary)
            } else if let offer = model.readingOffer {
                ReadingOfferBar(model: model, offer: offer)
                    .modifier(NoticeStyle())
            }
        }
    }
}

/// Angebot, an der Lesestelle eines anderen Geräts weiterzulesen (#40, docs/app.md, Abschnitt
/// „Lesestelle“): „Weiterlesen“ springt dorthin, „x“ blendet es aus, bis eine neuere kommt.
private struct ReadingOfferBar: View {
    let model: MarkupModel
    let offer: SyncedReadingPlace

    var body: some View {
        HStack(spacing: 10) {
            Text("Auf dem \(offer.deviceName) zuletzt Seite \(offer.page + 1) · \(SyncSnapshot.when(offer.timeMs))")
                .monospacedDigit()
            Button("Weiterlesen auf Seite \(offer.page + 1)") { model.continueReading() }
                .prominentButton()
                .controlSize(.small)
            Button {
                model.dismissReadingOffer()
            } label: {
                Image(systemName: "xmark")
            }
            .buttonStyle(.borderless)
            .controlSize(.small)
            .accessibilityLabel(Text("Ausblenden"))
            .help(Text("Ausblenden"))
        }
    }
}

/// Setzt eine Überlagerung an `location`, über oder unter ihr, in den Grenzen der Ansicht.
private struct Placed: ViewModifier {
    let at: CGPoint
    let size: CGSize
    let above: Bool
    @State private var measured: CGSize = .zero

    init(at: CGPoint, in size: CGSize, above: Bool) {
        self.at = at
        self.size = size
        self.above = above
    }

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGSize.self) { $0.size } action: { measured = $0 }
            .offset(x: x, y: y)
    }

    private var x: CGFloat {
        min(max(8, at.x - measured.width / 2), max(8, size.width - measured.width - 8))
    }

    private var y: CGFloat {
        let gap: CGFloat = 12
        let wanted = above ? at.y - measured.height - gap : at.y + gap
        // Passt es oben nicht hin, steht es darunter, und umgekehrt.
        let flipped = above ? at.y + gap : at.y - measured.height - gap
        let fits = wanted >= 8 && wanted + measured.height <= size.height - 8
        return min(max(8, fits ? wanted : flipped), max(8, size.height - measured.height - 8))
    }
}

/// Hinweis für eine mehrdeutige Datei mit „Dokument wählen…“ und dem Blatt dazu (#164).
private struct AmbiguousNotice: View {
    let model: MarkupModel

    var body: some View {
        @Bindable var model = model
        HStack(spacing: 10) {
            Text("Diese Datei passt zu mehreren Dokumenten der Bibliothek.")
            Button("Dokument wählen…") { Task { await model.showCandidates() } }
                .prominentButton()
                .controlSize(.small)
        }
        .sheet(isPresented: $model.showsCandidates) {
            CandidateSheet(model: model)
        }
    }
}

/// „Welches Dokument ist diese Datei?“: die Kandidaten und „Neues Dokument ohne Annotationen“.
private struct CandidateSheet: View {
    let model: MarkupModel
    /// Die Wahl; `newDocument` für ein neues Dokument, nil, solange nichts gewählt ist.
    @State private var chosen: String?
    @Environment(\.dismiss) private var dismiss

    private static let newDocument = "neu"

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Welches Dokument ist diese Datei?")
                .font(.headline)
            ForEach(model.candidates) { candidate in
                option(candidate.id) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(candidate.path)
                        Text(Self.detail(candidate))
                            .font(.caption)
                            .foregroundStyle(.readableSecondary)
                            .monospacedDigit()
                    }
                }
            }
            option(Self.newDocument) {
                Text("Neues Dokument ohne Annotationen")
            }
            HStack {
                Spacer()
                Button("Abbrechen", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Übernehmen") {
                    let choice = chosen
                    dismiss()
                    Task { await model.chooseCandidate(choice == Self.newDocument ? nil : choice) }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(chosen == nil)
            }
        }
        .padding(20)
        .frame(minWidth: 420)
    }

    /// Eine Zeile zum Wählen, mit Kreis wie ein Auswahlknopf.
    private func option(_ id: String, @ViewBuilder label: () -> some View) -> some View {
        Button {
            chosen = id
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: chosen == id ? "largecircle.fill.circle" : "circle")
                    .foregroundStyle(chosen == id ? AnyShapeStyle(.tint) : AnyShapeStyle(.readableSecondary))
                label()
                Spacer(minLength: 0)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen == id ? .isSelected : [])
    }

    /// Seiten, Annotationen und ob das Dokument noch an seinem Ort liegt.
    private static func detail(_ candidate: MarkupCandidate) -> String {
        let place =
            candidate.present ? String(localized: "vorhanden") : String(localized: "fehlt")
        let annotations = String(localized: "\(candidate.annotations) Annotationen")
        guard let pages = candidate.pages else { return "\(annotations) · \(place)" }
        return "\(String(localized: "\(pages) Seiten")) · \(annotations) · \(place)"
    }
}

private struct NoticeStyle: ViewModifier {
    func body(content: Content) -> some View {
        content
            .font(.callout)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .overlaySurface(Capsule())
            .shadow(radius: 3, y: 1)
            .padding(.top, 10)
    }
}

/// Deckender Hintergrund in der Farbe des Erscheinungsbilds mit feinem Rand, für Menü, Notiz
/// und Hinweise über der Seite (#260). Ein halb durchsichtiges Material wurde über einer weißen
/// Seite hell, im dunklen Modus aber blieb die Schrift hell: Menü und Hinweis waren kaum zu
/// lesen. Deckend hängt die Lesbarkeit nicht mehr von der Seite darunter ab.
struct OverlaySurface<S: InsettableShape>: ViewModifier {
    let shape: S

    func body(content: Content) -> some View {
        content
            .background(.background, in: shape)
            .overlay(shape.strokeBorder(.separator, lineWidth: 1))
    }
}

extension View {
    /// Deckender Hintergrund für Überlagerungen der Seite (`OverlaySurface`).
    func overlaySurface<S: InsettableShape>(_ shape: S) -> some View {
        modifier(OverlaySurface(shape: shape))
    }

    /// Derselbe deckende Hintergrund für ein Popover über der Seite auf dem iPad (#322): Das
    /// durchscheinende Glas des Systems wurde im dunklen Modus über einer weißen Seite
    /// mittelgrau, Knöpfe in Akzentfarbe und Rot waren kaum zu lesen. Die Farbe steht
    /// ausdrücklich da, weil `.background` im Popover wieder das Glas ergibt. Nebentexte darin
    /// nehmen `.readableSecondary`: Das System mischt `.secondary` dort weiter für Glas. Auf dem
    /// Mac bleibt der Hintergrund des Systems.
    @ViewBuilder func opaquePopover() -> some View {
        #if os(iOS)
        presentationBackground(Color(uiColor: .systemBackground))
        #else
        self
        #endif
    }
}

/// Farben, Arten (an der Freihand Stiftarten), Notiz, Kopieren und (an einer Markierung)
/// Löschen.
struct MarkupMenu: View {
    let model: MarkupModel
    /// Farbe, deren Bedeutung gerade geändert wird.
    @State private var editing: MarkupColor?
    /// Ob die Tags der Annotation offen sind.
    @State private var tagging = false
    @State private var meaning = ""
    /// Mit der Tastatur geöffnet steht der Fokus auf der ersten Farbe.
    @FocusState private var firstFocused: Bool
    /// Ebenso VoiceOver: Das Menü liegt über der Seite, durch Wischen käme man kaum hinein.
    @AccessibilityFocusState private var firstSpoken: Bool

    var body: some View {
        HStack(spacing: 10) {
            if model.canMark {
                HStack(spacing: 6) {
                    ForEach(model.colors) { color in
                        if color.id == model.colors.first?.id {
                            colorButton(color)
                                .focused($firstFocused)
                                .accessibilityFocused($firstSpoken)
                        } else {
                            colorButton(color)
                        }
                    }
                }
                if current?.type == .ink {
                    // Stift, Marker und Füller wechseln untereinander.
                    Divider().frame(height: 22)
                    HStack(spacing: 2) {
                        ForEach(InkTool.choices, id: \.self) { tool in inkToolButton(tool) }
                    }
                    Divider().frame(height: 22)
                    Button("Notiz") { Task { await model.openNote() } }
                } else {
                switch current?.type.shapeClass {
                case .area, .stroke:
                    // Rechteck und Ellipse, Linie und Pfeil wechseln untereinander.
                    Divider().frame(height: 22)
                    HStack(spacing: 2) {
                        ForEach(current?.type.siblings ?? [], id: \.self) { type in typeButton(type) }
                    }
                    Divider().frame(height: 22)
                    HStack(spacing: 2) {
                        ForEach(LineWeight.allCases, id: \.self) { weight in weightButton(weight) }
                    }
                    Divider().frame(height: 22)
                    Button("Notiz") { Task { await model.openNote() } }
                case .textbox:
                    Divider().frame(height: 22)
                    Button("Text bearbeiten") { model.editTextBox() }
                case .point:
                    EmptyView()
                case nil:
                    Divider().frame(height: 22)
                    HStack(spacing: 2) {
                        ForEach(MarkupType.choices, id: \.self) { type in typeButton(type) }
                    }
                    Divider().frame(height: 22)
                    Button("Notiz") { Task { await model.openNote() } }
                }
                }
            } else {
                Text(hint)
                    .font(.callout)
                    .foregroundStyle(.readableSecondary)
            }
            if current?.type.isShape != true, current?.type != .ink {
                // Verbietet das PDF das Kopieren, bleibt der Knopf sichtbar, aber grau (#284).
                Button("Kopieren") { Task { await model.copy() } }
                    .disabled(!model.canCopy)
                    .help(model.canCopy ? "" : String(localized: "Dieses PDF erlaubt kein Kopieren."))
            }
            // Ein Strich, den der Kern noch schreibt, bekommt Tags erst mit seiner Kennung.
            if let markup = model.menuMarkup, model.canMark, !markup.id.hasPrefix(MarkupItem.inkDraftPrefix) {
                Button("Tags…") { tagging = true }
                    .popover(isPresented: $tagging, arrowEdge: PopoverEdge.freeOnPad) {
                        TagEditor(markups: model, id: markup.id)
                    }
            }
            if model.menuMarkup != nil {
                DestructiveButton("Löschen") { Task { await model.deleteMarkup() } }
            }
        }
        .buttonStyle(.borderless)
        .onAppear {
            guard model.menu?.fromKeyboard == true else { return }
            firstFocused = true
            firstSpoken = true
        }
        .onKeyPress(.escape) {
            model.clearSelection()
            return .handled
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Menü der Markierung")
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .overlaySurface(RoundedRectangle(cornerRadius: 10))
        .shadow(radius: 6, y: 2)
        .alert(
            editing.map { String(localized: "Bedeutung von \($0.name)") } ?? "",
            isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })
        ) {
            TextField("Bedeutung", text: $meaning, prompt: Text("Bedeutung").foregroundStyle(.readableSecondary))
            Button("Sichern") {
                if let color = editing { Task { await model.setMeaning(meaning, for: color) } }
                editing = nil
            }
            Button("Abbrechen", role: .cancel) { editing = nil }
        } message: {
            if model.isSingleFile {
                Text("Gilt für alle Einzeldateien auf diesem Gerät. Leer entfernt die Bedeutung.")
            } else {
                Text("Gilt für alle Geräte dieser Bibliothek. Leer entfernt die Bedeutung.")
            }
        }
    }

    /// Warum es hier nichts zu markieren gibt.
    private var hint: String {
        switch model.availability {
        case .outsideLibrary: String(localized: "Markieren geht nur in Dokumenten einer Bibliothek.")
        case .unreachable: String(localized: "Die Bibliothek dieser Datei ist nicht erreichbar.")
        case .loading: String(localized: "Die Datei wird noch erkannt.")
        case .copy: String(localized: "Erst als eigenes Dokument übernehmen.")
        case .ambiguous: String(localized: "Erst das Dokument wählen.")
        case .failed(let message): message
        case .none, .ready: ""
        }
    }

    private var current: MarkupItem? { model.menuMarkup }

    private func colorButton(_ color: MarkupColor) -> some View {
        let chosen = current.map { $0.color.uppercased() == color.id } ?? false
        let label = color.meaning.map { "\(color.name): \($0)" } ?? color.name
        return Button {
            Task { await model.choose(color: color) }
        } label: {
            Circle()
                .fill(Color(cgColor: color.cgColor))
                .frame(width: 20, height: 20)
                .overlay(Circle().strokeBorder(.primary.opacity(chosen ? 0.9 : 0.5), lineWidth: chosen ? 2 : 1))
                .contentShape(Circle())
        }
        .help(label)
        .accessibilityLabel(label)
        .accessibilityAddTraits(chosen ? .isSelected : [])
        .contextMenu {
            Button("Bedeutung ändern…") {
                meaning = color.meaning ?? ""
                editing = color
            }
        }
    }

    private func typeButton(_ type: MarkupType) -> some View {
        let chosen = current?.type == type
        let (title, symbol) = Self.label(of: type)
        return Button {
            Task { await model.choose(type: type) }
        } label: {
            Image(systemName: symbol)
                .frame(width: 26, height: 22)
                .chosenBackground(chosen, cornerRadius: 5)
        }
        .help(title)
        .accessibilityLabel(title)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    /// Fein, mittel, kräftig: Linienbreite 1, 2 oder 4 Punkte.
    private func weightButton(_ weight: LineWeight) -> some View {
        let chosen = current?.lineWidth.map { LineWeight.nearest(to: $0, base: 2) == weight } ?? false
        return Button {
            Task { await model.choose(weight: weight) }
        } label: {
            Circle()
                .frame(width: weight.dotSize, height: weight.dotSize)
                .frame(width: 26, height: 22)
                .chosenBackground(chosen, cornerRadius: 5)
        }
        .help(weight.title)
        .accessibilityLabel(weight.title)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    private func inkToolButton(_ tool: InkTool) -> some View {
        let chosen = current?.inkTool == tool
        let (title, symbol) = Self.label(of: tool)
        return Button {
            Task { await model.choose(inkTool: tool) }
        } label: {
            Image(systemName: symbol)
                .frame(width: 26, height: 22)
                .chosenBackground(chosen, cornerRadius: 5)
        }
        .help(title)
        .accessibilityLabel(title)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    /// Name und Symbol einer Stiftart, für Menü und Werkzeugleiste.
    static func label(of tool: InkTool) -> (String, String) {
        switch tool {
        case .pen: (String(localized: "Stift"), "pencil.tip")
        case .marker: (String(localized: "Marker"), "highlighter")
        case .fountainPen: (String(localized: "Füller"), "signature")
        case .other(let name): (name, "scribble")
        }
    }

    /// Name und Symbol einer Art, für Menü und Werkzeugleiste.
    static func label(of type: MarkupType) -> (String, String) {
        switch type {
        case .highlight: (String(localized: "Hervorheben"), "highlighter")
        case .underline: (String(localized: "Unterstreichen"), "underline")
        case .strikeout: (String(localized: "Durchstreichen"), "strikethrough")
        case .squiggly: (String(localized: "Wellenlinie"), "water.waves")
        case .note: (String(localized: "Notiz"), "note.text")
        case .textbox: (String(localized: "Textfeld"), "character.textbox")
        case .rect: (String(localized: "Rechteck"), "rectangle")
        case .ellipse: (String(localized: "Ellipse"), "circle")
        case .line: (String(localized: "Linie"), "line.diagonal")
        case .arrow: (String(localized: "Pfeil"), "arrow.up.right")
        case .ink: (String(localized: "Freihand"), "scribble")
        case .other: ("", "")
        }
    }
}
