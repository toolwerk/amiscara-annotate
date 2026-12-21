// Reiter „Annotationen“ und „Lesezeichen“ der Seitenleiste: alle Annotationen des
// Dokuments mit Filtern nach Art, Farbe, Tag und Autor, die Lesezeichen mit „+“; ein Klick
// springt an die Stelle (docs/app.md, Abschnitt „Annotationsliste und Lesezeichen“).
import SwiftUI

// MARK: Annotationen

/// Warum die Datei (noch) keine Annotationen haben kann; nil, wenn sie welche haben kann.
private struct AnnotationHint: View {
    let availability: MarkupModel.Availability

    init?(_ availability: MarkupModel.Availability) {
        switch availability {
        case .ready, .none: return nil
        default: self.availability = availability
        }
    }

    var body: some View {
        switch availability {
        case .loading:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        default:
            ContentUnavailableView {
                Label("Keine Annotationen", systemImage: "highlighter")
            } description: {
                Text(text).foregroundStyle(.readableSecondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var text: String {
        switch availability {
        case .copy: String(localized: "Diese Datei ist eine Kopie. Annotationen gibt es, sobald sie als eigenes Dokument übernommen ist.")
        case .ambiguous:
            String(localized: "Diese Datei passt zu mehreren Dokumenten der Bibliothek. Annotationen gibt es, sobald das Dokument gewählt ist.")
        case .unreachable: String(localized: "Die Bibliothek dieser Datei ist nicht erreichbar.")
        case .failed(let message): message
        default: String(localized: "Annotationen gibt es nur für Dokumente einer Bibliothek.")
        }
    }
}

struct AnnotationPane: View {
    let model: DocumentModel

    @State private var showFilter = false

    var body: some View {
        let markups = model.markups
        if let hint = AnnotationHint(markups.availability) {
            hint
        } else {
            let list = model.list
            let result = list.result
            let rows = list.rows(for: result)
            VStack(spacing: 0) {
                OrphanSection(model: markups)
                header(list: list, result: result, shown: rows.count)
                Divider()
                if list.total == 0 {
                    ContentUnavailableView("Keine Annotationen", systemImage: "highlighter")
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if rows.isEmpty {
                    ContentUnavailableView {
                        Label("Keine Treffer", systemImage: "line.3.horizontal.decrease.circle")
                    } description: {
                        Text("Keine Annotation passt zu den Filtern.").foregroundStyle(.readableSecondary)
                    } actions: {
                        Button("Filter zurücksetzen") { list.reset() }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    AnnotationRows(model: model, rows: rows)
                }
            }
        }
    }

    private func header(list: MarkupListModel, result: AnnotationListResult, shown: Int) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("\(shown) von \(list.total)")
                    .font(.callout)
                    .monospacedDigit()
                    .foregroundStyle(.readableSecondary)
                Spacer()
                Button {
                    showFilter.toggle()
                } label: {
                    Label(
                        "Filter",
                        systemImage: list.filter.isEmpty
                            ? "line.3.horizontal.decrease.circle" : "line.3.horizontal.decrease.circle.fill")
                }
                .buttonStyle(.borderless)
                .help("Nach Art, Farbe, Tag und Autor filtern")
                .disabled(list.total == 0)
                .popover(isPresented: $showFilter, arrowEdge: PopoverEdge.belowOnPad) {
                    FilterPopover(list: list)
                        .opaquePopover()
                }
            }
            if !list.filter.isEmpty {
                ActiveFilters(list: list)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }
}

/// Die gewählten Filter als Chips; ein Klick nimmt einen weg.
private struct ActiveFilters: View {
    let list: MarkupListModel

    var body: some View {
        let filter = list.filter
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 4) {
                ForEach(Array(filter.kinds).sorted { $0.title < $1.title }, id: \.self) { kind in
                    chip(kind.title) { list.toggle(kind: kind) }
                }
                ForEach(Array(filter.colors).sorted(), id: \.self) { color in
                    chip(list.colorTitle(color), color: color) { list.toggle(color: color) }
                }
                ForEach(Array(filter.tags).sorted(), id: \.self) { tag in
                    chip("#\(tag)") { list.toggle(tag: tag) }
                }
                ForEach(Array(filter.authors).sorted { $0.title < $1.title }, id: \.self) { author in
                    chip(author.title) { list.toggle(author: author) }
                }
                Button("Zurücksetzen") { list.reset() }
                    .buttonStyle(.borderless)
                    .font(.caption)
            }
        }
    }

    private func chip(_ title: String, color: String? = nil, remove: @escaping () -> Void) -> some View {
        Button(action: remove) {
            HStack(spacing: 4) {
                if let color {
                    Circle().fill(Color(cgColor: MarkupColor.cgColor(hex: color))).frame(width: 8, height: 8)
                }
                Text(verbatim: title)
                    .lineLimit(1)
                Image(systemName: "xmark")
                    .font(.system(size: 8, weight: .bold))
            }
            .font(.caption)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(Color.accentColor.opacity(0.15), in: Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text("Filter \(title) entfernen"))
    }
}

/// Die Werte jedes Filters mit ihrer Zahl, zum An- und Abwählen.
private struct FilterPopover: View {
    let list: MarkupListModel

    var body: some View {
        let result = list.result
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                section("Farbe", list.colors(result)) { count in
                    toggle(
                        list.colorTitle(count.value), count: count.count, color: count.value,
                        isOn: list.filter.colors.contains(count.value)
                    ) { list.toggle(color: count.value) }
                }
                section("Art", list.kinds(result)) { count in
                    toggle(count.value.title, count: count.count, isOn: list.filter.kinds.contains(count.value)) {
                        list.toggle(kind: count.value)
                    }
                }
                section("Autor", list.authors(result)) { count in
                    toggle(count.value.title, count: count.count, isOn: list.filter.authors.contains(count.value)) {
                        list.toggle(author: count.value)
                    }
                }
                section("Tag", list.tags(result)) { count in
                    toggle("#\(count.value)", count: count.count, isOn: list.filter.tags.contains(count.value)) {
                        list.toggle(tag: count.value)
                    }
                }
                Button("Zurücksetzen") { list.reset() }
                    .disabled(list.filter.isEmpty)
            }
            .padding(14)
        }
        .frame(width: 250)
        .frame(maxHeight: 460)
    }

    @ViewBuilder
    private func section<Value: Hashable>(
        _ title: LocalizedStringKey, _ counts: [AnnotationCount<Value>],
        @ViewBuilder row: @escaping (AnnotationCount<Value>) -> some View
    ) -> some View {
        if !counts.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
                ForEach(counts, id: \.value) { count in row(count) }
            }
        }
    }

    private func toggle(
        _ title: String, count: Int, color: String? = nil, isOn: Bool, action: @escaping () -> Void
    ) -> some View {
        Toggle(isOn: Binding(get: { isOn }, set: { _ in action() })) {
            HStack(spacing: 6) {
                if let color {
                    Circle().fill(Color(cgColor: MarkupColor.cgColor(hex: color))).frame(width: 10, height: 10)
                }
                Text(verbatim: title)
                    .lineLimit(1)
                Spacer(minLength: 8)
                Text(verbatim: "\(count)")
                    .monospacedDigit()
                    .foregroundStyle(.readableSecondary)
            }
        }
        #if os(macOS)
        .toggleStyle(.checkbox)
        #endif
    }
}

/// Die Zeilen nach Seite, mit Kontextmenü.
private struct AnnotationRows: View {
    let model: DocumentModel
    let rows: [MarkupListModel.Row]

    @State private var tagging: String?

    var body: some View {
        let pages = Dictionary(grouping: rows, by: \.page)
        List {
            ForEach(pages.keys.sorted(), id: \.self) { page in
                Section {
                    ForEach(pages[page] ?? []) { row in
                        Button {
                            model.show(row)
                        } label: {
                            AnnotationRow(row: row)
                        }
                        .buttonStyle(.plain)
                        .popover(isPresented: Binding(
                            get: { tagging == row.id }, set: { if !$0 { tagging = nil } })
                        ) {
                            TagEditor(markups: model.markups, id: row.id)
                        }
                        .contextMenu { menu(for: row) }
                    }
                } header: {
                    Text("Seite \(page + 1)").foregroundStyle(.readableSecondary)
                }
            }
        }
        .listStyle(.sidebar)
    }

    @ViewBuilder private func menu(for row: MarkupListModel.Row) -> some View {
        if model.markups.canMark {
            Button("Tags…") { tagging = row.id }
            if row.kind == .bookmark {
                Button("Umbenennen…") {
                    model.bookmarkToRename = model.markups.bookmarks.first { $0.id == row.id }
                }
            }
            Divider()
            Button("Löschen", role: .destructive) {
                Task { await model.markups.deleteAnnotation(row.id) }
            }
        }
    }
}

private struct AnnotationRow: View {
    let row: MarkupListModel.Row

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            marker
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: row.kind == .bookmark ? "„\(row.text)“" : row.text)
                    .lineLimit(2)
                Text(verbatim: [row.kind.title, row.colorTitle].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
                    .lineLimit(1)
                HStack(spacing: 4) {
                    if !row.tags.isEmpty {
                        Text(verbatim: row.tags.map { "#\($0)" }.joined(separator: " "))
                            .foregroundStyle(.readablePrimary)
                            .lineLimit(1)
                    }
                    Text(verbatim: [row.author, row.time.map(Self.time)].compactMap { $0 }.joined(separator: " · "))
                        .foregroundStyle(.readableSecondary)
                        .lineLimit(1)
                }
                .font(.caption2)
            }
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var marker: some View {
        if let color = row.color {
            Capsule()
                .fill(Color(cgColor: MarkupColor.cgColor(hex: color)))
                .frame(width: 4)
                .frame(maxHeight: .infinity)
        } else {
            Image(systemName: "bookmark.fill")
                .font(.caption)
                .foregroundStyle(.readableSecondary)
                .frame(width: 10)
        }
    }

    /// Heute die Uhrzeit, sonst das Datum.
    private static func time(_ date: Date) -> String {
        Calendar.current.isDateInToday(date)
            ? date.formatted(date: .omitted, time: .shortened)
            : date.formatted(.dateTime.day().month(.twoDigits))
    }
}

// MARK: Lesezeichen

struct BookmarkPane: View {
    let model: DocumentModel

    @State private var tagging: String?

    var body: some View {
        let markups = model.markups
        let current = markups.bookmark(onPage: model.currentPage)
        VStack(spacing: 0) {
            HStack {
                Text("Lesezeichen")
                    .font(.callout)
                    .foregroundStyle(.readableSecondary)
                Spacer()
                Button {
                    Task { await model.addBookmark() }
                } label: {
                    Label("Lesezeichen setzen", systemImage: "plus")
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .help(
                    current == nil
                        ? LocalizedStringKey("Lesezeichen für die aktuelle Seite setzen")
                        : "Diese Seite hat schon ein Lesezeichen")
                .disabled(!markups.canMark || current != nil)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            Divider()
            if let hint = AnnotationHint(markups.availability) {
                hint
            } else if markups.bookmarks.isEmpty {
                ContentUnavailableView {
                    Label("Keine Lesezeichen", systemImage: "bookmark")
                } description: {
                    Text("„+“ setzt ein Lesezeichen für die aktuelle Seite.").foregroundStyle(.readableSecondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                List {
                    ForEach(markups.bookmarks) { bookmark in
                        Button {
                            model.jump(page: bookmark.page)
                        } label: {
                            HStack {
                                Text(verbatim: bookmark.title)
                                    .fontWeight(bookmark.page == model.currentPage ? .semibold : .regular)
                                    .lineLimit(2)
                                Spacer(minLength: 4)
                                Text(verbatim: "\(bookmark.page + 1)")
                                    .font(.caption)
                                    .monospacedDigit()
                                    .foregroundStyle(.readableSecondary)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .popover(isPresented: Binding(
                            get: { tagging == bookmark.id }, set: { if !$0 { tagging = nil } })
                        ) {
                            TagEditor(markups: markups, id: bookmark.id)
                        }
                        .contextMenu {
                            if markups.canMark {
                                Button("Umbenennen…") { model.bookmarkToRename = bookmark }
                                Button("Tags…") { tagging = bookmark.id }
                                Divider()
                                Button("Löschen", role: .destructive) {
                                    Task { await markups.deleteAnnotation(bookmark.id) }
                                }
                            }
                        }
                    }
                }
                .listStyle(.sidebar)
            }
        }
    }
}

/// Fragt nach dem Namen eines Lesezeichens: gleich nach dem Setzen und über „Umbenennen…“.
struct BookmarkRenameAlert: ViewModifier {
    let model: DocumentModel?
    @State private var name = ""

    func body(content: Content) -> some View {
        content
            .alert(
                "Lesezeichen benennen",
                isPresented: Binding(
                    get: { model?.bookmarkToRename != nil }, set: { if !$0 { model?.bookmarkToRename = nil } })
            ) {
                TextField("Name", text: $name)
                Button("Sichern") {
                    if let model, let bookmark = model.bookmarkToRename {
                        let name = name
                        Task { await model.markups.renameBookmark(bookmark.id, to: name) }
                    }
                    model?.bookmarkToRename = nil
                }
                .keyboardShortcut(.defaultAction)
                Button("Abbrechen", role: .cancel) { model?.bookmarkToRename = nil }
            }
            .onChange(of: model?.bookmarkToRename?.id) { name = model?.bookmarkToRename?.name ?? "" }
    }
}
