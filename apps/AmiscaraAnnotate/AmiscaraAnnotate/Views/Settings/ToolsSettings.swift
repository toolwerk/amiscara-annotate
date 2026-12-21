import SwiftUI

/// „Werkzeuge“: Favoriten, Breite je Werkzeug und auf dem iPad die Palette; alles nur für dieses
/// Gerät.
struct ToolsSettings: View {
    let toolBox: ToolBox
    #if os(iOS)
    @AppStorage(PaletteEdge.storageKey) private var paletteEdge = PaletteEdge.leading.rawValue
    @AppStorage(PaletteEdge.collapsedKey) private var paletteCollapsed = false
    #endif

    var body: some View {
        Form {
            Section {
                if toolBox.presets.isEmpty {
                    Text("Keine Favoriten").foregroundStyle(.readableSecondary)
                }
                ForEach(toolBox.presets) { preset in favorite(preset) }
            } header: {
                Text("Favoriten").foregroundStyle(.readableSecondary)
            } footer: {
                Text("Neue Favoriten sicherst du mit dem Werkzeug im Menü „Favoriten“ eines Dokuments.")
                    .foregroundStyle(.readableSecondary)
            }
            TitledSection("Breite") {
                ForEach(ToolChoice.allCases.filter { $0.baseWidth != nil }, id: \.self) { tool in
                    let (title, symbol) = ToolLabel.of(tool.tool)
                    Picker(
                        selection: Binding(
                            get: { toolBox.weight(for: tool) }, set: { toolBox.setWeight($0, for: tool) })
                    ) {
                        ForEach(LineWeight.allCases, id: \.self) { weight in Text(weight.title).tag(weight) }
                    } label: {
                        Label(title, systemImage: symbol)
                    }
                    .readablePicker()
                }
            }
            #if os(iOS)
            TitledSection("Palette") {
                Picker("Lage", selection: $paletteEdge) {
                    ForEach(PaletteEdge.allCases, id: \.rawValue) { edge in
                        Text(edge.title).tag(edge.rawValue)
                    }
                }
                .readablePicker()
                Toggle("Eingeklappt", isOn: $paletteCollapsed)
            }
            #endif
        }
    }

    private func favorite(_ preset: ToolPreset) -> some View {
        HStack {
            Image(systemName: ToolLabel.of(preset.tool.tool).1)
                .foregroundStyle(Color(cgColor: MarkupColor.cgColor(hex: preset.color)))
                .frame(width: 24)
            Text(verbatim: ToolLabel.of(preset))
            if preset.tool.baseWidth != nil {
                Text(verbatim: preset.weight.title).foregroundStyle(.readableSecondary)
            }
            Spacer()
            button("Nach oben", "chevron.up") { toolBox.movePreset(preset, by: -1) }
                .disabled(!toolBox.canMove(preset, by: -1))
            button("Nach unten", "chevron.down") { toolBox.movePreset(preset, by: 1) }
                .disabled(!toolBox.canMove(preset, by: 1))
            button("Favorit entfernen", "trash") { toolBox.removePreset(preset) }
        }
        .buttonStyle(.borderless)
    }

    private func button(_ title: LocalizedStringKey, _ symbol: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: symbol)
                .labelStyle(.iconOnly)
                .frame(minWidth: 28, minHeight: 28)
                .contentShape(Rectangle())
        }
        .help(title)
    }
}

#if os(iOS)
extension PaletteEdge {
    fileprivate var title: LocalizedStringResource {
        switch self {
        case .leading: "Links"
        case .trailing: "Rechts"
        case .top: "Oben"
        case .bottom: "Unten"
        }
    }
}
#endif
