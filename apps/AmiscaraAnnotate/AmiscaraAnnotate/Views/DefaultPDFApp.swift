// Name des Geräts und, auf dem Mac, das Standardprogramm für PDF; für den ersten Start und die
// Einstellungen (docs/app.md, Abschnitte „Erster Start“ und „Einstellungen“).
import UniformTypeIdentifiers

#if os(macOS)
import AppKit

/// Ob die App das Standardprogramm für PDF ist, und das Umstellen darauf.
@MainActor
enum DefaultPDFApp {
    static var isThisApp: Bool {
        NSWorkspace.shared.urlForApplication(toOpen: .pdf)?.standardizedFileURL
            == Bundle.main.bundleURL.standardizedFileURL
    }

    /// Macht die App zum Standardprogramm; gibt bei einem Fehler die Meldung zurück.
    static func use() async -> String? {
        do {
            try await NSWorkspace.shared.setDefaultApplication(at: Bundle.main.bundleURL, toOpen: .pdf)
            return nil
        } catch {
            return String(
                localized: "Das Standardprogramm ließ sich nicht ändern: \(error.localizedDescription)")
        }
    }
}
#else
import UIKit
#endif

@MainActor
enum ThisDevice {
    /// Name des Geräts, auf dem iPad ohne Berechtigung nur „iPad“.
    static let name: String = {
        #if os(macOS)
        Host.current().localizedName ?? String(localized: "Mac")
        #else
        UIDevice.current.name
        #endif
    }()
}
