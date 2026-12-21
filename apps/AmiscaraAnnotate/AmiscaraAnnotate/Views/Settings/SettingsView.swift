import SwiftUI

/// Bereich der Einstellungen (#50, docs/app.md, Abschnitt „Einstellungen“).
enum SettingsArea: String, CaseIterable, Identifiable {
    case general
    case libraries
    case tools
    case about

    var id: String { rawValue }

    var title: LocalizedStringResource {
        switch self {
        case .general: "Allgemein"
        case .libraries: "Bibliotheken"
        case .tools: "Werkzeuge"
        case .about: "Über"
        }
    }

    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .libraries: "books.vertical"
        case .tools: "pencil.tip"
        case .about: "info.circle"
        }
    }
}

/// Was die Einstellungen zeigen; „Einstellungen…“ an einer Bibliothek setzt es vor dem Öffnen.
@MainActor
@Observable
final class SettingsNavigation {
    static let shared = SettingsNavigation()

    var area: SettingsArea? = .general
    /// Gewählte Bibliothek im Bereich „Bibliotheken“.
    var library: String?

    /// Stellt den Bereich „Bibliotheken“ bei `library` ein; ohne bleibt, was zuletzt da war.
    func show(library: String?) {
        guard let library else { return }
        area = .libraries
        self.library = library
    }
}

/// Die Einstellungen: auf dem Mac das Einstellungsfenster, auf dem iPad ein Blatt.
struct SettingsView: View {
    @Bindable var navigation = SettingsNavigation.shared
    @State private var themes = ThemeStore.shared
    @Environment(\.dismiss) private var dismiss
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var width
    #endif

    var body: some View {
        NavigationSplitView {
            List(SettingsArea.allCases, selection: $navigation.area) { area in
                Label {
                    Text(area.title)
                } icon: {
                    Image(systemName: area.symbol)
                }
                .tag(area)
            }
            .navigationSplitViewColumnWidth(min: 160, ideal: 230, max: 280)
            .navigationTitle(Text("Einstellungen"))
            #if os(macOS)
            .toolbar(removing: .sidebarToggle)
            #else
            // Nebeneinander reicht der Knopf über dem Bereich.
            .toolbar { if width == .compact { doneButton } }
            #endif
        } detail: {
            detail
                .formStyle(.grouped)
                .navigationTitle(Text((navigation.area ?? .general).title))
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { doneButton }
                #endif
        }
        #if os(macOS)
        .frame(minWidth: 700, idealWidth: 760, minHeight: 460, idealHeight: 560)
        #endif
        .preferredColorScheme(colorScheme)
    }

    private var colorScheme: ColorScheme? {
        #if os(macOS)
        themes.global.colorScheme
        #else
        // Ein offenes Blatt kommt mit nil nicht von „Hell“ zu „Wie System“ zurück, deshalb gibt
        // es dann das des Systems.
        themes.global.colorScheme ?? ThisDevice.colorScheme
        #endif
    }

    @ViewBuilder private var detail: some View {
        switch navigation.area ?? .general {
        case .general: GeneralSettings(author: .shared, themes: themes)
        case .libraries: LibrariesSettings(library: .shared, navigation: navigation)
        case .tools: ToolsSettings(toolBox: .shared)
        case .about: AboutSettings()
        }
    }

    #if os(iOS)
    private var doneButton: some ToolbarContent {
        ToolbarItem(placement: .confirmationAction) {
            Button("Fertig") { dismiss() }
        }
    }
    #endif
}
