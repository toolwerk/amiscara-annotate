import SwiftUI

/// „Über“: Name, Version und Lizenz der App, Links auf Datenschutz und Hilfe, dazu die Lizenzen der Bibliotheken von Dritten.
struct AboutSettings: View {
    /// Text aus `LICENSE` des Repos, als Ressource im Bundle.
    private static let license: String = {
        guard let url = Bundle.main.url(forResource: "LICENSE", withExtension: nil),
            let text = try? String(contentsOf: url, encoding: .utf8)
        else { return "" }
        return text
    }()

    /// Verlangen die Lizenzen von FreeType und libjpeg-turbo im Wortlaut, deshalb unübersetzt.
    private static let notice = """
        Portions of this software are copyright © 1996-2026 The FreeType Project \
        (www.freetype.org). All rights reserved. This software is based in part on the work of \
        the Independent JPEG Group.
        """

    /// Erst beim Öffnen der Liste gelesen.
    @State private var catalog: LicenseCatalog?
    @State private var catalogLoaded = false

    private var version: String {
        let info = Bundle.main.infoDictionary
        let short = info?["CFBundleShortVersionString"] as? String ?? ""
        let build = info?["CFBundleVersion"] as? String ?? ""
        return String(localized: "Version \(short) (Build \(build))")
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    HStack(spacing: 14) {
                        AppIconView(size: 64)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Amiscara Annotate").font(.title2.bold())
                            Text(verbatim: version)
                                .foregroundStyle(.readableSecondary)
                                .monospacedDigit()
                                .textSelection(.enabled)
                        }
                    }
                    NavigationLink("MIT-Lizenz", value: AboutPage.appLicense)
                    webLink("Datenschutz", to: .privacy)
                    webLink("Hilfe und Kontakt", to: .support)
                }
                TitledSection("Bibliotheken von Dritten") {
                    Text(verbatim: Self.notice)
                        .font(.callout)
                        .foregroundStyle(.readableSecondary)
                        .textSelection(.enabled)
                    NavigationLink("Lizenzen anzeigen", value: AboutPage.libraries)
                }
            }
            .navigationTitle(Text("Über"))
            .navigationDestination(for: AboutPage.self) { page in destination(page) }
        }
    }

    /// Öffnet die Seite im Browser; ohne eingetragene Adresse fehlt die Zeile.
    @ViewBuilder private func webLink(_ title: LocalizedStringKey, to page: SitePage) -> some View {
        if let url = page.url(info: Bundle.main.infoDictionary ?? [:]) {
            Link(destination: url) {
                LabeledContent {
                    Image(systemName: "arrow.up.right")
                        .foregroundStyle(.readableSecondary)
                        .accessibilityHidden(true)
                } label: {
                    Text(title).foregroundStyle(Color.primary)
                }
                .contentShape(.rect)
            }
            .accessibilityHint(Text("Öffnet die Seite im Browser"))
        }
    }

    @ViewBuilder private func destination(_ page: AboutPage) -> some View {
        switch page {
        case .appLicense:
            LicenseText(paragraphs: [Self.license.components(separatedBy: "\n\n")]) {}
                .navigationTitle(Text("MIT-Lizenz"))
        case .libraries:
            Group {
                if catalogLoaded {
                    LicenseList(catalog: catalog)
                } else {
                    ProgressView()
                }
            }
            .navigationTitle(Text("Lizenzen"))
            .task { await loadCatalog() }
        case .component(let component):
            LicenseDetail(component: component, paragraphs: catalog?.paragraphs(of: component) ?? [])
                .navigationTitle(Text(verbatim: component.name))
        }
    }

    private func loadCatalog() async {
        guard !catalogLoaded else { return }
        catalog = await Task.detached { try? LicenseCatalog.load(from: .main) }.value
        catalogLoaded = true
    }
}
