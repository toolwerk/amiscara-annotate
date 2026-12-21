// Tableiste eines Fensters, auf Mac und iPad gleich (docs/app.md, Abschnitt „Tabs und
// Fenster“).
import SwiftUI

/// Immer sichtbar: ein Eintrag je Tab, umordnen per Ziehen im Fenster, Kontextmenü
/// „Tab in neuem Fenster“ und „Tab schließen“, dazu „+“ für einen neuen Tab.
struct TabStrip: View {
    let window: WindowModel
    let onClose: (UUID) -> Void
    let onDetach: (UUID) -> Void

    var body: some View {
        HStack(spacing: 0) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(window.state.tabs) { tab in
                        TabItem(
                            title: window.title(of: tab),
                            isActive: tab.id == window.state.activeTab,
                            isSplit: tab.isSplit,
                            select: { window.select(tab.id) },
                            close: { onClose(tab.id) }
                        )
                        .draggable(tab.id.uuidString)
                        .dropDestination(for: String.self) { items, _ in
                            // Nur Tabs dieses Fensters; ein fremder Text ändert nichts.
                            guard let first = items.first, let id = UUID(uuidString: first),
                                window.state.tabs.contains(where: { $0.id == id })
                            else { return false }
                            withAnimation(.snappy) { window.moveTab(id, onto: tab.id) }
                            return true
                        }
                        .contextMenu {
                            Button("Tab in neuem Fenster") { onDetach(tab.id) }
                                .disabled(window.state.tabs.count < 2)
                            Button("Tab schließen") { onClose(tab.id) }
                        }
                    }
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 4)
            }
            Button {
                window.newTab()
            } label: {
                Label("Neuer Tab", systemImage: "plus")
                    .labelStyle(.iconOnly)
                    .frame(width: 28, height: 24)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .help("Neuer Tab (⌘T)")
            .padding(.trailing, 6)
        }
        .background(.bar)
    }
}

/// Ein Tab: Titel (zwei Hälften mit „ | “), aktiv hervorgehoben, mit Knopf zum Schließen.
private struct TabItem: View {
    let title: String
    let isActive: Bool
    let isSplit: Bool
    let select: () -> Void
    let close: () -> Void
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 4) {
            if isSplit {
                Image(systemName: "rectangle.split.2x1")
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
                    .accessibilityHidden(true)
            }
            Text(title)
                .lineLimit(1)
                .truncationMode(.middle)
                .font(.callout)
                .foregroundStyle(isActive ? .readablePrimary : .readableSecondary)
            Button(action: close) {
                Label("Tab schließen", systemImage: "xmark")
                    .labelStyle(.iconOnly)
                    .font(.caption2.weight(.semibold))
                    .frame(width: 16, height: 16)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .opacity(isActive || hovering ? 1 : 0)
            // Unsichtbar nimmt er keine Klicks, sonst schlösse ein Tippen ohne Hover den Tab.
            .allowsHitTesting(isActive || hovering)
            .help("Tab schließen")
        }
        .padding(.leading, 10)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .frame(minWidth: 80, maxWidth: 240)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(isActive ? Color.accentColor.opacity(0.15) : Color.primary.opacity(hovering ? 0.06 : 0))
        )
        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(isActive ? Color.accentColor : .clear, lineWidth: 1))
        .contentShape(RoundedRectangle(cornerRadius: 6))
        .focusable(interactions: .activate)
        .onKeyPress(keys: [.return, .space]) { _ in
            select()
            return .handled
        }
        .onTapGesture(perform: select)
        .onHover { hovering = $0 }
        // Nicht zusammengefasst: Sonst hieße der Tab „Skript.pdf, Tab schließen“.
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityAddTraits(isActive ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction(.default, select)
        .accessibilityAction(named: "Tab schließen", close)
    }
}
