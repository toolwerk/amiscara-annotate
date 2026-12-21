import SwiftUI

/// Ziele im Bereich „Über“.
enum AboutPage: Hashable {
    case appLicense
    case libraries
    case component(LicenseCatalog.Component)
}

/// Alle Bibliotheken von Dritten nach Gruppe, mit Suche über Name und Lizenz (#54).
struct LicenseList: View {
    let catalog: LicenseCatalog?
    @State private var search = ""

    var body: some View {
        if let catalog {
            let sections = catalog.sections(matching: search)
            List {
                ForEach(sections) { section in
                    Section {
                        ForEach(section.components) { component in
                            NavigationLink(value: AboutPage.component(component)) {
                                LabeledContent {
                                    Text(verbatim: component.license).foregroundStyle(.readableSecondary)
                                } label: {
                                    Text(verbatim: component.title)
                                }
                            }
                        }
                    } header: {
                        Text(Self.title(of: section.group)).foregroundStyle(.readableSecondary)
                    }
                }
            }
            .overlay {
                if sections.isEmpty { ContentUnavailableView.search(text: search) }
            }
            .searchable(text: $search, prompt: Text("Suchen").foregroundStyle(.readableSecondary))
        } else {
            ContentUnavailableView("Lizenzen nicht lesbar", systemImage: "exclamationmark.triangle")
        }
    }

    private static func title(of group: LicenseCatalog.Group) -> LocalizedStringResource {
        switch group {
        case .pdfium: "PDFium"
        case .rust: "Rust-Bibliotheken"
        case .std: "Rust-Standardbibliothek"
        case .swift: "Swift-Pakete"
        }
    }
}

/// Version, Lizenz, Quelle und Lizenztext einer Bibliothek.
struct LicenseDetail: View {
    let component: LicenseCatalog.Component
    let paragraphs: [[String]]

    private var summary: String {
        [component.version.map { String(localized: "Version \($0)") }, component.license]
            .compactMap { $0 }
            .filter { !$0.isEmpty }
            .joined(separator: " · ")
    }

    var body: some View {
        LicenseText(paragraphs: paragraphs) {
            if !summary.isEmpty {
                Text(verbatim: summary).foregroundStyle(.readableSecondary)
            }
            if let url = component.url {
                HStack(spacing: 4) {
                    Text("Quelltext:").foregroundStyle(.readableSecondary)
                    Link(destination: url) { Text(verbatim: url.absoluteString) }
                }
            }
        }
    }
}

/// Lizenztexte absatzweise, auswählbar, durch Linien getrennt.
struct LicenseText<Header: View>: View {
    let paragraphs: [[String]]
    @ViewBuilder let header: Header

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 10) {
                header
                ForEach(paragraphs.indices, id: \.self) { text in
                    Divider()
                    ForEach(paragraphs[text].indices, id: \.self) { index in
                        Text(verbatim: paragraphs[text][index])
                            .font(.callout)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            .padding()
        }
    }
}
