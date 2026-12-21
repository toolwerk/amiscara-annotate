// Bausteine für Werkzeugleiste (Mac) und Palette (iPad): Werkzeuge, Farben, Breiten,
// Favoriten; Widerrufen und Wiederholen in `UndoButton.swift` (docs/app.md, Abschnitt
// „Werkzeugleiste, Palette und Rückgängig“).
import SwiftUI

/// Name und Symbol der Werkzeuge ohne eigene Art.
@MainActor
enum ToolLabel {
    /// Ob sich das Werkzeug wählen lässt: Auswahl und Hand immer, die übrigen nur an einem
    /// Dokument, das Markierungen annimmt.
    static func isUsable(_ tool: MarkupModel.Tool?, canMark: Bool) -> Bool {
        canMark || tool == nil || tool == .hand
    }

    static func of(_ tool: MarkupModel.Tool?) -> (String, String) {
        switch tool {
        case nil: (String(localized: "Auswahl"), "cursorarrow")
        case .hand: (String(localized: "Hand"), "hand.raised")
        case .eraser: (String(localized: "Radierer"), "eraser")
        case .ink(let tool): MarkupMenu.label(of: tool)
        case .text(let type), .shape(let type): MarkupMenu.label(of: type)
        case .note: MarkupMenu.label(of: .note)
        case .textbox: MarkupMenu.label(of: .textbox)
        }
    }

    /// Name eines Favoriten: Werkzeug und Farbe, etwa „Marker Gelb“.
    static func of(_ preset: ToolPreset) -> String {
        let color = MarkupColor(hex: preset.color).name
        return "\(of(preset.tool.tool).0) \(color)"
    }
}

/// Buchstaben der Werkzeuge. Sie gelten nur, solange die Seite den Fokus hat: Als Kürzel eines
/// Menüs nähme ein Buchstabe ohne ⌘ ihn auch beim Tippen einem Feld weg.
@MainActor
enum ToolKey {
    static let all: [(key: Character, tool: MarkupModel.Tool?)] = {
        var keys: [(key: Character, tool: MarkupModel.Tool?)] = [("V", nil)]
        #if os(macOS)
        keys.append(("H", .hand))
        #endif
        return keys + [
            ("P", .ink(.pen)), ("M", .ink(.marker)), ("F", .ink(.fountainPen)), ("E", .eraser), ("N", .note),
            ("T", .textbox), ("R", .shape(.rect)), ("O", .shape(.ellipse)), ("L", .shape(.line)), ("A", .shape(.arrow)),
        ]
    }()

    /// Name des Werkzeugs, mit seinem Buchstaben, wenn es einen hat: „Radierer (E)“.
    static func help(_ tool: MarkupModel.Tool?) -> String {
        let title = ToolLabel.of(tool).0
        guard let key = all.first(where: { $0.tool == tool })?.key else { return title }
        return "\(title) (\(String(key)))"
    }

    /// Wählt das Werkzeug zu `key`; false, wenn es keins gibt oder das Dokument keine
    /// Markierungen annimmt (Auswahl und Hand gehen immer).
    static func choose(_ key: Character, in markups: MarkupModel) -> Bool {
        guard let entry = all.first(where: { String($0.key) == String(key).uppercased() }),
            ToolLabel.isUsable(entry.tool, canMark: markups.canMark)
        else { return false }
        markups.tool = entry.tool
        Announcer.say(ToolLabel.of(entry.tool).0)
        return true
    }
}

/// Ein Werkzeug zum Ein- und Ausschalten; „Auswahl“ (nil) schaltet alle aus.
struct ToolToggle: View {
    let markups: MarkupModel?
    let tool: MarkupModel.Tool?
    var showsTitle = false

    var body: some View {
        let (title, symbol) = ToolLabel.of(tool)
        Toggle(
            isOn: Binding(
                get: { markups.map { $0.tool == tool } ?? (tool == nil) },
                set: { on in
                    guard let markups else { return }
                    markups.tool = on ? tool : nil
                })
        ) {
            if showsTitle {
                Label(title, systemImage: symbol)
            } else {
                Label(title, systemImage: symbol).labelStyle(.iconOnly)
            }
        }
        .toggleStyle(.button)
        .help(ToolKey.help(tool))
        .disabled(!ToolLabel.isUsable(tool, canMark: markups?.canMark ?? false))
    }
}

/// Die Farben der Bibliothek; die gewählte gilt für das nächste Werkzeug.
struct ColorSwatches: View {
    let markups: MarkupModel?
    var size: CGFloat = 16

    var body: some View {
        ForEach(markups?.colors ?? MarkupColor.defaults) { color in
            let chosen = markups?.toolBox.color.uppercased() == color.id
            let label = color.meaning.map { "\(color.name): \($0)" } ?? color.name
            Button {
                markups?.toolBox.color = color.hex
            } label: {
                Circle()
                    .fill(Color(cgColor: color.cgColor))
                    .frame(width: size, height: size)
                    .overlay(Circle().strokeBorder(.primary.opacity(chosen ? 0.9 : 0.5), lineWidth: chosen ? 2 : 1))
                    .padding(2)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .help(label)
            .accessibilityLabel(label)
            .accessibilityAddTraits(chosen ? .isSelected : [])
            .disabled(markups == nil)
        }
    }
}

/// Fein, mittel, kräftig für das Werkzeug der Hälfte; aus für Werkzeuge ohne Breite.
struct WeightPicker: View {
    let markups: MarkupModel?

    private var choice: ToolChoice? {
        markups?.tool.flatMap(ToolChoice.init).flatMap { $0.baseWidth == nil ? nil : $0 }
    }

    var body: some View {
        ForEach(LineWeight.allCases, id: \.self) { weight in
            let chosen = choice.map { markups?.toolBox.weight(for: $0) == weight } ?? false
            Button {
                if let choice { markups?.toolBox.setWeight(weight, for: choice) }
            } label: {
                Circle()
                    .frame(width: weight.dotSize, height: weight.dotSize)
                    .frame(width: 28, height: 28)
                    .chosenBackground(chosen, cornerRadius: 6)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(weight.title)
            .accessibilityLabel(weight.title)
            .accessibilityAddTraits(chosen ? .isSelected : [])
            .disabled(choice == nil)
        }
    }
}

/// Die Breite des Werkzeugs als Auswahl in einem Menü.
struct WeightMenuSection: View {
    let markups: MarkupModel?
    let choice: ToolChoice

    var body: some View {
        if let markups {
            Picker(
                "Breite",
                selection: Binding(
                    get: { markups.toolBox.weight(for: choice) },
                    set: { markups.toolBox.setWeight($0, for: choice) })
            ) {
                ForEach(LineWeight.allCases, id: \.self) { weight in Text(weight.title).tag(weight) }
            }
            .pickerStyle(.inline)
        }
    }
}

/// Inhalt des Menüs der Favoriten: anwenden, sichern, entfernen.
struct PresetMenuItems: View {
    let markups: MarkupModel?

    var body: some View {
        if let markups {
            let presets = markups.toolBox.presets
            ForEach(presets) { preset in
                Button(ToolLabel.of(preset)) { markups.apply(preset) }
                    .disabled(!markups.canMark)
            }
            if presets.isEmpty {
                Text("Keine Favoriten")
            }
            Divider()
            if let choice = markups.tool.flatMap(ToolChoice.init) {
                Button("Werkzeug als Favorit sichern") { markups.toolBox.addPreset(tool: choice) }
                    .disabled(presets.count >= ToolBox.maxPresets)
            }
            if !presets.isEmpty {
                Menu("Favorit entfernen") {
                    ForEach(presets) { preset in
                        Button(ToolLabel.of(preset), role: .destructive) { markups.toolBox.removePreset(preset) }
                    }
                }
            }
        }
    }
}
