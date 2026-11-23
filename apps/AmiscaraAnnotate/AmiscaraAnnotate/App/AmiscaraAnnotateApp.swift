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
            GoCommands()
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

/// Menü „Gehe zu“: Zurück und Vorwärts über die Sprünge mit Links, ohne Dokument aus.
struct GoCommands: Commands {
    @FocusedValue(\.navigationCommands) private var actions

    var body: some Commands {
        CommandMenu("Gehe zu") {
            Button("Zurück") { actions?.goBack() }
                .keyboardShortcut("[")
                .disabled(actions?.canGoBack != true)
            Button("Vorwärts") { actions?.goForward() }
                .keyboardShortcut("]")
                .disabled(actions?.canGoForward != true)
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
    @Entry var navigationCommands: NavigationActions?
}
