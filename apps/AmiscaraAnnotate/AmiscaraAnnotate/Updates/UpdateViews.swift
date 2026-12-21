#if os(macOS)
import SwiftUI

/// „Nach Updates suchen…“ im App-Menü unter „Über Amiscara Annotate“.
struct UpdateCommands: Commands {
    var body: some Commands {
        CommandGroup(after: .appInfo) {
            Button("Nach Updates suchen…") { UpdaterController.shared.checkForUpdates() }
                .disabled(!UpdaterController.shared.canCheck)
        }
    }
}

/// Block „Updates“ in den Einstellungen unter „Allgemein“.
struct UpdateSettings: View {
    @Bindable var updater: UpdaterController

    var body: some View {
        Section {
            Toggle("Automatisch nach Updates suchen", isOn: $updater.automaticallyChecks)
                .disabled(!updater.isAvailable)
            if updater.isAvailable {
                LabeledContent("Zuletzt gesucht") {
                    Group {
                        if let date = updater.lastCheck {
                            Text(verbatim: Self.format.string(from: date))
                        } else {
                            Text("Noch nie")
                        }
                    }
                    .foregroundStyle(.readableSecondary)
                }
            }
        } header: {
            Text("Updates").foregroundStyle(.readableSecondary)
        } footer: {
            Group {
                if updater.isAvailable {
                    Text("Neue Versionen lädt die App im Hintergrund und installiert sie beim Beenden.")
                } else {
                    Text("In dieser Fassung gibt es keine Updates.")
                }
            }
            .foregroundStyle(.readableSecondary)
        }
    }

    /// „Heute um 09:12“.
    private static let format: DateFormatter = {
        let format = DateFormatter()
        format.dateStyle = .medium
        format.timeStyle = .short
        format.doesRelativeDateFormatting = true
        return format
    }()
}
#endif
