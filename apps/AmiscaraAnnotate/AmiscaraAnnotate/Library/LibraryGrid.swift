// Raster der Bibliothek mit Tastatur: ein Halt für den Fokus, die Pfeile wandern durch die
// Titelseiten, die Eingabetaste öffnet (docs/barrierefreiheit.md, Abschnitt „Tastatur“).
import SwiftUI

struct LibraryGrid<ItemMenu: View>: View {
    let items: [CatalogItem]
    let request: (CatalogItem) -> ThumbnailRequest?
    let open: (CatalogItem) -> Void
    @ViewBuilder let menu: (CatalogItem) -> ItemMenu
    @State private var chosen: CatalogItem.ID?
    @State private var columns = 1
    @FocusState private var focused: Bool

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: GridMove.minimumWidth), spacing: GridMove.spacing)], spacing: 24
                ) {
                    ForEach(items) { item in cell(item) }
                }
                .padding(GridMove.padding)
                // Am Inhalt gemessen: Rollbalken nehmen der Ansicht Breite.
                .onGeometryChange(for: Int.self) { GridMove.columns(width: $0.size.width) } action: { columns = $0 }
            }
            .focusable()
            .focused($focused)
            .focusEffectDisabled()
            .onKeyPress(keys: [.leftArrow, .rightArrow, .upArrow, .downArrow]) { press in
                move(Self.direction(press.key), proxy)
            }
            .onKeyPress(.return) {
                guard let item = items.first(where: { $0.id == chosen }), item.isOpenable else { return .ignored }
                open(item)
                return .handled
            }
            .onChange(of: focused) { _, focused in
                // Mit der Tabulatortaste steht die Wahl gleich auf einem Dokument.
                if focused, !items.contains(where: { $0.id == chosen }) { chosen = items.first?.id }
            }
        }
    }

    private func cell(_ item: CatalogItem) -> some View {
        LibraryGridCell(item: item, request: request(item))
            .padding(6)
            .overlay {
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(focused && chosen == item.id ? Color.accentColor : .clear, lineWidth: 3)
            }
            .padding(-6)
            #if os(macOS)
            .onTapGesture(count: 2) { open(item) }
            .simultaneousGesture(
                TapGesture().onEnded {
                    chosen = item.id
                    focused = true
                })
            #else
            .onTapGesture { open(item) }
            #endif
            .contextMenu { menu(item) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(verbatim: item.name))
            .accessibilityValue(Text(verbatim: Self.state(of: item)))
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { if item.isOpenable { open(item) } }
            .accessibilityActions { menu(item) }
            .id(item.id)
    }

    private func move(_ direction: GridMove, _ proxy: ScrollViewProxy) -> KeyPress.Result {
        let current = items.firstIndex { $0.id == chosen }
        guard let next = direction.index(from: current, columns: columns, count: items.count) else { return .ignored }
        chosen = items[next].id
        proxy.scrollTo(items[next].id)
        return .handled
    }

    private static func direction(_ key: KeyEquivalent) -> GridMove {
        switch key {
        case .leftArrow: .left
        case .rightArrow: .right
        case .upArrow: .up
        default: .down
        }
    }

    /// Favorit und warum sich ein Dokument nicht gleich öffnen lässt.
    private static func state(of item: CatalogItem) -> String {
        var parts: [String] = []
        if item.isFavorite { parts.append(String(localized: "Favorit")) }
        if item.isMissing {
            parts.append(String(localized: "Fehlt"))
        } else if item.source == .unavailable {
            parts.append(String(localized: "Nicht erreichbar"))
        } else if item.document.availability == .downloading {
            parts.append(String(localized: "Wird geladen"))
        } else if !item.document.isLocal {
            parts.append(String(localized: "Nicht geladen"))
        }
        return parts.joined(separator: ", ")
    }
}
