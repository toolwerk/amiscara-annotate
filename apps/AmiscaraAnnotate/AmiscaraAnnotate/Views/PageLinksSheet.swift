// „Gehe zu“ › „Links auf der Seite…“: die Links der aktuellen Seite als Liste, für Tastatur
// und VoiceOver (docs/barrierefreiheit.md).
import SwiftUI

struct PageLinksSheet: View {
    let model: DocumentModel
    @Environment(\.dismiss) private var dismiss
    /// nil, solange der Kern sie liest.
    @State private var links: [PageLinkEntry]?
    @State private var chosen: Int?
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            Group {
                if let links, links.isEmpty {
                    ContentUnavailableView("Keine Links auf dieser Seite", systemImage: "link")
                } else if let links {
                    List(selection: $chosen) {
                        ForEach(Array(links.enumerated()), id: \.offset) { index, link in
                            row(link).tag(index)
                        }
                    }
                    .focused($focused)
                    .onKeyPress(.return) {
                        guard let chosen, links.indices.contains(chosen) else { return .ignored }
                        open(links[chosen])
                        return .handled
                    }
                } else {
                    ProgressView()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .navigationTitle(title)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Schließen") { dismiss() }
                }
            }
        }
        #if os(macOS)
        .frame(width: 440, height: 340)
        #endif
        .task {
            var found: [PageLinkEntry] = []
            for page in pages { found += await model.document?.documentLinks(page: page) ?? [] }
            links = found
            chosen = found.isEmpty ? nil : 0
            focused = true
        }
    }

    /// Die gezeigten Seiten, in der Doppelseite beide.
    private var pages: [Int] {
        let shown = model.markups.readingPages
        return shown.contains(model.currentPage) ? shown.sorted() : [model.currentPage]
    }

    private var title: Text {
        let pages = pages
        return pages.count == 2
            ? Text("Links auf Seite \(pages[0] + 1) und \(pages[1] + 1)")
            : Text("Links auf Seite \(model.currentPage + 1)")
    }

    private func row(_ link: PageLinkEntry) -> some View {
        Button {
            open(link)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(link.title).lineLimit(2)
                if !link.text.isEmpty {
                    Text(link.destination)
                        .font(.caption)
                        .foregroundStyle(.readableSecondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isLink)
    }

    /// Erst schließen: Die Rückfrage einer Webadresse käme sonst über dem Blatt nicht auf.
    private func open(_ link: PageLinkEntry) {
        dismiss()
        let model = model
        Task {
            try? await Task.sleep(for: .milliseconds(400))
            model.open(link.target)
        }
    }
}
