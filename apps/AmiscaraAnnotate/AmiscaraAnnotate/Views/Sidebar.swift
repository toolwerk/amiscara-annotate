// Seitenleiste eines Fensters mit Dokument: Miniaturen aller Seiten, das
// Inhaltsverzeichnis aus der Gliederung des PDFs, die Annotationen und die Lesezeichen;
// ein Klick springt dorthin (docs/app.md, Abschnitte „Seitenleiste“ und
// „Annotationsliste und Lesezeichen“).
import SwiftUI

struct Sidebar: View {
    let model: DocumentModel
    let document: any TileRenderer
    let style: TileStyle

    @State private var section: Section

    /// `section` ist der Reiter zu Beginn; die Tests setzen ihn, die App beginnt mit den Miniaturen.
    init(model: DocumentModel, document: any TileRenderer, style: TileStyle, section: Section = .thumbnails) {
        self.model = model
        self.document = document
        self.style = style
        _section = State(initialValue: section)
    }

    enum Section: Hashable, CaseIterable {
        case thumbnails
        case contents
        case annotations
        case bookmarks

        var title: LocalizedStringKey {
            switch self {
            case .thumbnails: "Miniaturen"
            case .contents: "Inhalt"
            case .annotations: "Annotationen"
            case .bookmarks: "Lesezeichen"
            }
        }

        var symbol: String {
            switch self {
            case .thumbnails: "square.grid.2x2"
            case .contents: "list.bullet.indent"
            case .annotations: "highlighter"
            case .bookmarks: "bookmark"
            }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            // Vier Reiter als Symbole, der Name als Hilfetext und für die Bedienung ohne Sicht.
            // Eigene Knöpfe statt eines segmentierten Pickers: dessen Segmente zeigen auf dem
            // Mac keinen Hilfetext.
            HStack(spacing: 2) {
                ForEach(Section.allCases, id: \.self) { item in
                    let chosen = item == section
                    Button {
                        section = item
                    } label: {
                        Image(systemName: item.symbol)
                            .frame(maxWidth: .infinity, minHeight: 22)
                            .contentShape(Rectangle())
                            .background(
                                chosen ? Color.accentColor.opacity(0.2) : .clear,
                                in: RoundedRectangle(cornerRadius: 5))
                            .foregroundStyle(chosen ? Color.accentColor : Color.secondary)
                    }
                    .buttonStyle(.plain)
                    .help(Text(item.title))
                    .accessibilityLabel(Text(item.title))
                    .accessibilityAddTraits(chosen ? [.isSelected] : [])
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            Divider()
            // Der Reiter füllt den Rest und beginnt oben: Ein Inhalt, der kleiner ist (etwa
            // ein Hinweis ohne Inhaltsverzeichnis), schiebt sonst die Reiter in die Mitte.
            Group {
                switch section {
                case .thumbnails:
                    ThumbnailList(
                        document: document, store: model.thumbnails, style: style,
                        currentPage: model.currentPage
                    ) { page in
                        model.jump(page: page)
                    }
                    // Neues Dokument, neue Zellen: sonst meldet keine ihr Erscheinen und es
                    // würde keine Miniatur angefragt.
                    .id(ObjectIdentifier(document))
                case .contents:
                    // Je Dokument neu, damit das Laden für ein neues Dokument wieder startet.
                    OutlinePane(model: model)
                        .id(ObjectIdentifier(document))
                case .annotations:
                    AnnotationPane(model: model)
                case .bookmarks:
                    BookmarkPane(model: model)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
    }
}

// MARK: Miniaturen

/// Sichtbare Zellen der Liste; ändert sich bei jedem Scrollen und löst deshalb kein
/// neues Zeichnen aus.
@MainActor
private final class VisibleCells {
    var pages: Set<Int> = []
}

private struct ThumbnailList: View {
    let document: any TileRenderer
    let store: ThumbnailStore
    let style: TileStyle
    let currentPage: Int
    let onSelect: (Int) -> Void

    @State private var visible = VisibleCells()

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 14) {
                    ForEach(document.pageSizes.indices, id: \.self) { page in
                        Button {
                            onSelect(page)
                        } label: {
                            ThumbnailCell(
                                page: page, size: document.pageSizes[page],
                                image: store.images[page], style: style,
                                isCurrent: page == currentPage)
                        }
                        .buttonStyle(.plain)
                        .id(page)
                        .onAppear {
                            visible.pages.insert(page)
                            store.request(page, of: document)
                        }
                        .onDisappear {
                            visible.pages.remove(page)
                            store.release(page, of: document)
                        }
                    }
                }
                .padding(.vertical, 12)
                .padding(.horizontal, 16)
            }
            .onAppear { proxy.scrollTo(currentPage, anchor: .center) }
            .onChange(of: currentPage) { _, page in
                // Mitscrollen nur, wenn die Zelle der aktuellen Seite nicht zu sehen ist.
                guard !visible.pages.contains(page) else { return }
                withAnimation { proxy.scrollTo(page, anchor: .center) }
            }
        }
    }
}

private struct ThumbnailCell: View {
    let page: Int
    let size: CGSize
    let image: CGImage?
    let style: TileStyle
    let isCurrent: Bool

    var body: some View {
        VStack(spacing: 4) {
            picture
                .aspectRatio(size.width / max(size.height, 1), contentMode: .fit)
                .frame(maxWidth: 140, maxHeight: 180)
                .overlay {
                    Rectangle()
                        .strokeBorder(
                            isCurrent ? Color.accentColor : Color.secondary.opacity(0.35),
                            lineWidth: isCurrent ? 3 : 0.5)
                }
                .shadow(color: .black.opacity(0.12), radius: 1, y: 1)
            Text(verbatim: "\(page + 1)")
                .font(.caption)
                .monospacedDigit()
                .foregroundStyle(isCurrent ? Color.accentColor : Color.secondary)
        }
        .frame(maxWidth: .infinity)
        .contentShape(Rectangle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text("Seite \(page + 1)"))
        .accessibilityAddTraits(isCurrent ? [.isButton, .isSelected] : .isButton)
    }

    /// Die Miniatur, solange sie fehlt ein Platzhalter in der Farbe des Papiers.
    @ViewBuilder private var picture: some View {
        if let image {
            Image(decorative: image, scale: 1)
                .resizable()
                .interpolation(.medium)
        } else {
            Rectangle().fill(Color(cgColor: style.pageColor))
        }
    }
}

// MARK: Inhalt

private struct OutlinePane: View {
    let model: DocumentModel

    var body: some View {
        switch model.outline {
        case .idle, .loading:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .task { await model.loadOutline() }
        case .failed(let message):
            ContentUnavailableView {
                Label("Inhalt nicht lesbar", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .loaded(let outline) where outline.isEmpty:
            ContentUnavailableView("Kein Inhaltsverzeichnis", systemImage: "list.bullet.indent")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .loaded(let outline):
            OutlineTree(outline: outline, currentPage: model.currentPage) { item in
                guard let page = item.page else { return }
                model.jump(page: page, top: item.top)
            }
        }
    }
}

private struct OutlineTree: View {
    let outline: Outline
    let currentPage: Int
    let onSelect: (OutlineItem) -> Void

    @State private var expanded: Set<Int> = []

    var body: some View {
        let current = outline.current(page: currentPage)?.id
        List {
            ForEach(outline.roots) { node in
                OutlineRow(
                    node: node, current: current, expanded: $expanded, onSelect: onSelect)
            }
        }
        .listStyle(.sidebar)
        // Zu Beginn ist der Weg zum aktuellen Abschnitt aufgeklappt.
        .onAppear {
            if let current { expanded.formUnion(outline.ancestors(of: current)) }
        }
    }
}

private struct OutlineRow: View {
    let node: OutlineNode
    let current: Int?
    @Binding var expanded: Set<Int>
    let onSelect: (OutlineItem) -> Void

    var body: some View {
        if let children = node.children {
            DisclosureGroup(isExpanded: isExpanded) {
                ForEach(children) { child in
                    // Rekursion über AnyView, sonst hätte der Typ sich selbst als Teil.
                    AnyView(
                        OutlineRow(
                            node: child, current: current, expanded: $expanded,
                            onSelect: onSelect))
                }
            } label: {
                label
            }
        } else {
            label
        }
    }

    private var isExpanded: Binding<Bool> {
        let id = node.id
        return Binding(
            get: { expanded.contains(id) },
            set: { open in
                if open { expanded.insert(id) } else { expanded.remove(id) }
            })
    }

    private var label: some View {
        let item = node.item
        let isCurrent = item.id == current
        return Button {
            onSelect(item)
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(item.title.isEmpty ? String(localized: "Ohne Titel") : item.title)
                    .fontWeight(isCurrent ? .semibold : .regular)
                    .lineLimit(2)
                Spacer(minLength: 4)
                if let page = item.page {
                    Text(verbatim: "\(page + 1)")
                        .font(.caption)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.leading, 6)
            .overlay(alignment: .leading) {
                if isCurrent {
                    Capsule().fill(Color.accentColor).frame(width: 3)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        // Ohne Ziel grau und ohne Sprung.
        .foregroundStyle(item.page == nil ? Color.secondary : Color.primary)
        .disabled(item.page == nil)
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
    }
}
