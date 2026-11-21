import SwiftUI

@main
struct AmiscaraAnnotateApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
        .commands {
            OpenCommands()
        }
    }
}

/// „Öffnen…“ mit ⌘O im Menü Ablage, wirkt auf das Fenster im Vordergrund.
struct OpenCommands: Commands {
    @FocusedValue(\.openPDF) private var openPDF

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("Öffnen…") { openPDF?() }
                .keyboardShortcut("o")
                .disabled(openPDF == nil)
        }
    }
}

/// Zeigt den Dateidialog des Fensters im Vordergrund.
struct OpenPDFAction {
    let action: () -> Void
    func callAsFunction() { action() }
}

extension FocusedValues {
    @Entry var openPDF: OpenPDFAction?
}
