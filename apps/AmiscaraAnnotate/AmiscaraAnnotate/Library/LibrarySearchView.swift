// Ergebnis der Suche in der Bibliothek: Treffer nach Dokument mit Seite und Ausschnitt,
// daneben die Seite des gewählten Treffers mit markiertem Wort (docs/app.md, Abschnitt
// „Suche“).
import SwiftUI

struct LibrarySearchView: View {
    @Bindable var search: LibrarySearchModel
    let library: LibraryModel
    /// Öffnet ein Dokument an einem Treffer; ein nicht geladenes lädt erst.
    let onOpen: (CatalogItem, SearchTarget) -> Void
    @State private var confirmsDownload = false
    @FocusState private var focused: Bool

    /// Unter dieser Breite zeigt die Hälfte keine Vorschau, ein Klick öffnet dann.
    static let previewMinWidth: CGFloat = 700

    var body: some View {
        GeometryReader { proxy in
            let wide = proxy.size.width >= Self.previewMinWidth
            VStack(spacing: 0) {
                summary
                Divider()
                if wide {
                    HStack(spacing: 0) {
                        results(wide: true)
                        Divider()
                        preview
                            .frame(width: max(proxy.size.width * 0.4, 280))
                    }
                } else {
                    results(wide: false)
                }
            }
        }
        .confirmationDialog(
            downloadQuestion, isPresented: $confirmsDownload, titleVisibility: .visible
        ) {
            Button("Laden") {
                library.downloadAll(in: search.searchedLibraries)
                // Sucht weiter, bis die Dateien da und gelesen sind.
                search.refresh()
            }
            Button("Abbrechen", role: .cancel) {}
        }
    }

    // MARK: Zeile über den Treffern

    private var notDownloadedCount: Int {
        library.notDownloaded(in: search.searchedLibraries).count
    }

    private var downloadQuestion: String {
        let count = notDownloadedCount
        return count == 1
            ? String(localized: "1 nicht geladenes PDF aus iCloud laden?")
            : String(localized: "\(count) nicht geladene PDFs aus iCloud laden?")
    }

    private var summary: some View {
        HStack(spacing: 8) {
            Text(summaryText)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            if search.outcome?.busy == true { ProgressView().controlSize(.small) }
            Spacer(minLength: 8)
            let count = notDownloadedCount
            if count > 0 {
                Button(String(localized: "\(count) laden")) { confirmsDownload = true }
                    .buttonStyle(.borderless)
                    .help("Nicht geladene PDFs aus iCloud laden, damit die Suche sie findet")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
    }

    private var summaryText: String {
        guard let outcome = search.outcome else {
            return search.error == nil ? String(localized: "Suche läuft…") : ""
        }
        var parts = [
            String(localized: "\(Self.pages(outcome.pageCount)) in \(Self.documents(outcome.documentCount))")
        ]
        if outcome.notSearched > 0 {
            parts.append(String(localized: "\(outcome.notSearched) nicht durchsucht"))
        }
        return parts.joined(separator: " · ")
    }

    static func pages(_ count: Int) -> String {
        count == 1 ? String(localized: "1 Seite") : String(localized: "\(count) Seiten")
    }

    static func documents(_ count: Int) -> String {
        count == 1 ? String(localized: "1 Dokument") : String(localized: "\(count) Dokumenten")
    }

    // MARK: Treffer

    @ViewBuilder private func results(wide: Bool) -> some View {
        if let error = search.error {
            ContentUnavailableView {
                Label("Suche nicht möglich", systemImage: "exclamationmark.triangle")
            } description: {
                Text(error)
            }
        } else if let outcome = search.outcome {
            if outcome.groups.isEmpty {
                if outcome.indexed == 0, outcome.busy {
                    ContentUnavailableView {
                        Label("Die Bibliothek wird noch gelesen", systemImage: "hourglass")
                    } description: {
                        Text("Treffer erscheinen, sobald die ersten PDFs gelesen sind.")
                    }
                } else {
                    ContentUnavailableView("Keine Treffer", systemImage: "magnifyingglass")
                }
            } else {
                list(outcome, wide: wide)
            }
        } else {
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func list(_ outcome: LibrarySearchModel.Outcome, wide: Bool) -> some View {
        ScrollViewReader { _ in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    ForEach(outcome.groups) { group in
                        groupView(group, wide: wide)
                    }
                    let more = outcome.documentCount - outcome.groups.count
                    if more > 0 {
                        Button(more == 1
                            ? String(localized: "1 weiteres Dokument anzeigen")
                            : String(localized: "\(more) weitere Dokumente anzeigen")
                        ) {
                            search.showMoreDocuments()
                        }
                        .buttonStyle(.borderless)
                        .padding(.vertical, 8)
                    }
                }
                .padding(12)
            }
            .focusable()
            .focused($focused)
            .focusEffectDisabled()
            .onKeyPress(.return) {
                openChosen()
                return .handled
            }
        }
    }

    private func groupView(_ group: LibrarySearchModel.Group, wide: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(group.name)
                    .font(.headline)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 8)
                Text(Self.pages(group.hits.pageCount))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            .padding(.top, 8)
            let pages = search.pages(of: group)
            ForEach(pages, id: \.page) { hit in
                hitRow(group, hit, wide: wide)
            }
            let more = group.hits.pageCount - pages.count
            if more > 0 {
                Button(more == 1
                    ? String(localized: "1 weitere Seite anzeigen")
                    : String(localized: "\(more) weitere Seiten anzeigen")
                ) {
                    search.expand(group)
                }
                .buttonStyle(.borderless)
                .font(.callout)
                .padding(.leading, 12)
            }
        }
    }

    private func hitRow(_ group: LibrarySearchModel.Group, _ hit: SearchPageHit, wide: Bool) -> some View {
        let isChosen = search.choice == LibrarySearchModel.Choice(group: group.id, page: hit.page)
        return HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text("S. \(hit.page + 1)")
                .font(.callout)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .frame(minWidth: 44, alignment: .trailing)
            Text(Self.snippet(hit))
                .font(.callout)
                .lineLimit(2)
            Spacer(minLength: 0)
        }
        .padding(.vertical, 3)
        .padding(.horizontal, 6)
        .background(
            RoundedRectangle(cornerRadius: 4)
                .fill(isChosen ? Color.accentColor.opacity(0.18) : Color.clear))
        .contentShape(Rectangle())
        #if os(macOS)
        .onTapGesture(count: 2) { open(group, hit) }
        #endif
        .onTapGesture {
            focused = true
            if wide {
                search.choose(group, hit)
            } else {
                open(group, hit)
            }
        }
        .accessibilityAddTraits(.isButton)
        .accessibilityAction(named: "Öffnen") { open(group, hit) }
    }

    /// Ausschnitt mit hinterlegten Treffern; die Bereiche zählen Unicode-Skalarwerte.
    static func snippet(_ hit: SearchPageHit) -> AttributedString {
        let scalars = Array(hit.snippet.unicodeScalars)
        var result = AttributedString()
        var position = 0
        for range in hit.highlights.sorted(by: { $0.lowerBound < $1.lowerBound }) {
            let lower = min(max(range.lowerBound, position), scalars.count)
            let upper = min(max(range.upperBound, lower), scalars.count)
            if lower > position { result += AttributedString(text(scalars[position..<lower])) }
            if upper > lower {
                var mark = AttributedString(text(scalars[lower..<upper]))
                mark.backgroundColor = Color(cgColor: PageHighlight.color).opacity(Double(PageHighlight.opacity) + 0.15)
                result += mark
            }
            position = upper
        }
        if position < scalars.count { result += AttributedString(text(scalars[position...])) }
        return result
    }

    private static func text(_ scalars: ArraySlice<Unicode.Scalar>) -> String {
        String(String.UnicodeScalarView(scalars))
    }

    // MARK: Öffnen

    private func open(_ group: LibrarySearchModel.Group, _ hit: SearchPageHit) {
        search.choose(group, hit)
        guard let item = search.item(of: group) else {
            library.message = String(localized: "Die Datei gibt es nicht mehr.")
            return
        }
        onOpen(item, hit.target)
    }

    private func openChosen() {
        guard let (group, hit) = search.chosen else { return }
        open(group, hit)
    }

    // MARK: Vorschau

    @ViewBuilder private var preview: some View {
        if let (group, hit) = search.chosen {
            VStack(spacing: 0) {
                HStack {
                    Text("Seite \(hit.page + 1)")
                        .font(.headline)
                    Spacer()
                    Button("Öffnen") { open(group, hit) }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                Divider()
                if let item = search.item(of: group) {
                    if item.document.isLocal, let url = library.url(of: item) {
                        SearchPreviewPage(url: url, document: item.document, hit: hit)
                    } else {
                        notLoaded(group, hit, downloading: item.document.availability == .downloading)
                    }
                } else {
                    ContentUnavailableView("Die Datei gibt es nicht mehr.", systemImage: "questionmark.folder")
                }
            }
        } else {
            ContentUnavailableView("Kein Treffer gewählt", systemImage: "doc.text.magnifyingglass")
        }
    }

    private func notLoaded(_ group: LibrarySearchModel.Group, _ hit: SearchPageHit, downloading: Bool)
        -> some View
    {
        ContentUnavailableView {
            Label("Nicht geladen", systemImage: "icloud.and.arrow.down")
        } description: {
            Text("Das PDF liegt noch nicht auf diesem Gerät.")
        } actions: {
            if downloading {
                ProgressView()
            } else {
                Button("Laden und öffnen") { open(group, hit) }
            }
        }
    }
}

/// Die Seite eines Treffers, ganz, mit markiertem Treffer.
private struct SearchPreviewPage: View {
    let url: URL
    let document: LibraryDocument
    let hit: SearchPageHit
    @State private var loaded: Result<PagePreviewImage, CoreError>?

    /// Längere Kante der Vorschau in Pixeln.
    static let edge = 1024

    private struct Key: Hashable {
        let url: URL
        let modifiedMs: UInt64
        let target: SearchTarget
    }

    var body: some View {
        Group {
            switch loaded {
            case .success(let preview):
                page(preview)
                    .padding(16)
            case .failure(let error):
                ContentUnavailableView {
                    Label("Keine Vorschau", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(DocumentModel.message(for: error))
                }
            case nil:
                ProgressView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task(id: Key(url: url, modifiedMs: document.modifiedMs, target: hit.target)) {
            loaded = nil
            do throws(CoreError) {
                loaded = .success(
                    try await CoreSession.preview(url: url, page: hit.page, maxEdge: Self.edge, hit: hit.target))
            } catch {
                loaded = .failure(error)
            }
        }
    }

    private func page(_ preview: PagePreviewImage) -> some View {
        Image(decorative: preview.image, scale: 1)
            .resizable()
            .aspectRatio(contentMode: .fit)
            .background(Color.white)
            .overlay {
                GeometryReader { proxy in
                    let scale = preview.pageSize.width > 0 ? proxy.size.width / preview.pageSize.width : 0
                    ForEach(Array(preview.rects.enumerated()), id: \.offset) { _, rect in
                        Rectangle()
                            .fill(Color(cgColor: PageHighlight.color).opacity(Double(PageHighlight.opacity)))
                            .frame(width: rect.width * scale, height: rect.height * scale)
                            .offset(x: rect.minX * scale, y: rect.minY * scale)
                    }
                }
            }
            .shadow(color: .black.opacity(0.25), radius: 2, y: 1)
    }
}
