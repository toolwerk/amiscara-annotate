import SwiftUI

@main
struct AmiscaraAnnotateApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
        .commands {
            OpenCommands()
            SidebarCommands()
            ViewCommands()
        }
    }
}

/// „Öffnen…“ mit ⌘O im Menü Ablage, wirkt auf das Fenster im Vordergrund.
struct OpenCommands: Commands {
    @FocusedValue(\.openPDF) private var openPDF

    var body: some Commands {
        CommandGroup(after: .newItem) {
            Button("Öffnen…") { openPDF?() }
                .keyboardShortcut("o")
                .disabled(openPDF == nil)
        }
    }
}

/// Menü „Darstellung“: Ansicht und Zoom des Fensters im Vordergrund, ohne Dokument aus.
struct ViewCommands: Commands {
    @FocusedValue(\.viewCommands) private var actions

    var body: some Commands {
        CommandGroup(after: .toolbar) {
            ViewMenuItems(actions: actions, shortcuts: true)
            Divider()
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
    @Entry var viewCommands: ViewActions?
}
