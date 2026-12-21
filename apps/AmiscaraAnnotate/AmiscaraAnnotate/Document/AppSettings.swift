// Einstellungen der App in `settings.toml`: der Autorname neuer Annotationen und das globale
// Erscheinungsbild (docs/app.md, Abschnitt „Einstellungen“); ohne die Typen des Kerns, die
// Tests geben eine Attrappe der Ablage.
import Foundation
import Observation

/// Autorname und Erscheinungsbild dieses Geräts; in der App `CoreAppSettings`. Schreiben gibt
/// false zurück, wenn die Datei nicht geschrieben ist; der Grund steht im Log.
protocol AppSettingsStore: AnyObject, Sendable {
    func author() -> String?
    func setAuthor(_ name: String) -> Bool
    func pageTheme() -> String?
    func setPageTheme(_ theme: String) -> Bool
}

/// Der Autorname, wie Einstellungen und erster Start ihn zeigen und ändern.
@MainActor
@Observable
final class AuthorName {
    /// Text des Felds. Gesichert wird er mit jeder Änderung; der Kern entfernt Leerraum davor
    /// und danach und kürzt auf 100 Zeichen.
    var text: String {
        didSet {
            guard text != oldValue else { return }
            failed = !store.setAuthor(text)
        }
    }
    /// Der letzte Stand ließ sich nicht sichern.
    private(set) var failed = false

    @ObservationIgnored private let store: any AppSettingsStore

    init(store: any AppSettingsStore) {
        self.store = store
        text = store.author() ?? ""
    }
}
