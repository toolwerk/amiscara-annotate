#if os(macOS)
import Foundation
import Observation
import Sparkle

/// Hält Sparkle (#56): sucht einmal am Tag, lädt im Hintergrund und installiert beim Beenden.
/// Debug-Bau, Messfassung und Fassungen ohne Schlüssel suchen nie, sonst ersetzte ein Release
/// den eigenen Bau.
@MainActor
@Observable
final class UpdaterController {
    static let shared = UpdaterController()

    @ObservationIgnored private let controller: SPUStandardUpdaterController?
    @ObservationIgnored private var observation: NSKeyValueObservation?

    /// Falsch, solange Sparkle sucht, lädt oder installiert, und ohne Updates in dieser Fassung.
    private(set) var canCheck = false
    private(set) var lastCheck: Date?

    var automaticallyChecks: Bool {
        didSet {
            guard let updater = controller?.updater, updater.automaticallyChecksForUpdates != automaticallyChecks
            else { return }
            updater.automaticallyChecksForUpdates = automaticallyChecks
        }
    }

    var isAvailable: Bool { controller != nil }

    private init() {
        #if DEBUG || BENCH
        controller = nil
        #else
        let bundle = Bundle.main
        controller =
            UpdaterConfig.isConfigured(path: bundle.bundlePath, info: bundle.infoDictionary ?? [:])
            ? SPUStandardUpdaterController(startingUpdater: true, updaterDelegate: nil, userDriverDelegate: nil)
            : nil
        #endif
        automaticallyChecks = controller?.updater.automaticallyChecksForUpdates ?? false
        guard let updater = controller?.updater else { return }
        // Nach jeder Suche wird der Wert wieder wahr, dann steht auch ihre Zeit fest.
        observation = updater.observe(\.canCheckForUpdates, options: [.initial, .new]) { [weak self] _, _ in
            Task { @MainActor in self?.refresh() }
        }
    }

    /// Sucht jetzt; Ergebnis und Fragen zeigt Sparkle in seinem Fenster.
    func checkForUpdates() {
        controller?.checkForUpdates(nil)
    }

    private func refresh() {
        guard let updater = controller?.updater else { return }
        canCheck = updater.canCheckForUpdates
        lastCheck = updater.lastUpdateCheckDate
    }
}
#endif
