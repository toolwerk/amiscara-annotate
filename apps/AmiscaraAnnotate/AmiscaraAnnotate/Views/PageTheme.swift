// Erscheinungsbild der App und der Seiten, global oder je Dokument gemerkt
// (docs/app.md, Abschnitt „Darstellung“).
import Foundation
import Observation
import SwiftUI

/// Erscheinungsbild: Oberfläche hell oder dunkel und Farben der Seiten.
enum PageTheme: String, CaseIterable, Sendable {
    /// Oberfläche wie das System, Seiten in ihren Farben.
    case system
    case light
    /// Helle Oberfläche, warm getönte Seiten.
    case sepia
    /// Dunkle Oberfläche, die Seiten bleiben weiß.
    case dark
    /// Dunkle Oberfläche, Seiten dunkel mit heller Schrift, Bilder unverändert.
    case night

    /// Oberfläche der App, nil folgt dem System.
    var colorScheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light, .sepia: .light
        case .dark, .night: .dark
        }
    }

    /// Wie der Kern die Seiten einfärbt.
    var tileStyle: TileStyle {
        switch self {
        case .system, .light, .dark: .normal
        case .sepia: .sepia
        case .night: .night
        }
    }

    var title: LocalizedStringResource {
        switch self {
        case .system: "Wie System"
        case .light: "Hell"
        case .sepia: "Sepia"
        case .dark: "Dunkel"
        case .night: "Nacht"
        }
    }
}

/// Gemerktes Erscheinungsbild: eins für alle Dokumente und Ausnahmen je Datei, am
/// Pfad der Datei. Nach Umbenennen oder Verschieben gilt wieder das globale. Das globale
/// liegt in den Einstellungen der App (`settings.toml`), die Ausnahmen in `UserDefaults`.
@MainActor
@Observable
final class ThemeStore {
    /// Schlüssel des globalen vor den Einstellungen (#50); beim ersten Start danach übernommen.
    static let globalKey = "pageTheme"
    static let overridesKey = "pageThemeByDocument"

    /// Gilt für jedes Dokument ohne Ausnahme und ohne Dokument.
    private(set) var global: PageTheme
    /// Das globale ließ sich nicht sichern und gilt nur bis zum Beenden.
    private(set) var failed = false
    /// Ausnahmen je Pfad der Datei.
    private(set) var overrides: [String: PageTheme]

    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let settings: any AppSettingsStore

    init(defaults: UserDefaults = .standard, settings: any AppSettingsStore) {
        self.defaults = defaults
        self.settings = settings
        let earlier = defaults.string(forKey: Self.globalKey)
        let name = settings.pageTheme() ?? earlier
        let theme = name.flatMap(PageTheme.init(rawValue:)) ?? .system
        global = theme
        // Der alte Schlüssel geht erst, wenn der Wert in den Einstellungen steht.
        if earlier != nil, settings.pageTheme() != nil || settings.setPageTheme(theme.rawValue) {
            defaults.removeObject(forKey: Self.globalKey)
        }
        let stored = defaults.dictionary(forKey: Self.overridesKey) as? [String: String] ?? [:]
        // Unbekannte Werte (etwa aus einer neueren Version) fallen weg.
        overrides = stored.compactMapValues(PageTheme.init(rawValue:))
    }

    /// Erscheinungsbild für die Datei unter `path`, ohne Datei das globale.
    func theme(for path: String?) -> PageTheme {
        path.flatMap { overrides[$0] } ?? global
    }

    /// Ob die Datei unter `path` eine Ausnahme hat.
    func hasOverride(_ path: String?) -> Bool {
        path.map { overrides[$0] != nil } ?? false
    }

    func setGlobal(_ theme: PageTheme) {
        global = theme
        failed = !settings.setPageTheme(theme.rawValue)
    }

    func setOverride(_ theme: PageTheme, for path: String) {
        overrides[path] = theme
        saveOverrides()
    }

    func removeOverride(_ path: String) {
        overrides[path] = nil
        saveOverrides()
    }

    private func saveOverrides() {
        defaults.set(overrides.mapValues(\.rawValue), forKey: Self.overridesKey)
    }
}
