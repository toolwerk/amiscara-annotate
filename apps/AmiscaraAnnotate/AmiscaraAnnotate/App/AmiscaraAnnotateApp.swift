import SwiftUI

@main
struct AmiscaraAnnotateApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
        .commands {
            OpenCommands()
            LibraryCommands()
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

/// „Bibliothek hinzufügen…“ (⇧⌘O) und „Bibliotheken neu einlesen“ (⌘R) im Menü Ablage.
struct LibraryCommands: Commands {
    @FocusedValue(\.libraryCommands) private var actions

    var body: some Commands {
        CommandGroup(after: .newItem) {
            Button("Bibliothek hinzufügen…") { actions?.addLibrary() }
                .keyboardShortcut("o", modifiers: [.command, .shift])
                .disabled(actions == nil)
            Button("Bibliotheken neu einlesen") { actions?.refresh() }
                .keyboardShortcut("r")
                .disabled(actions == nil)
        }
    }
}

/// Befehle der Bibliothek für das Fenster im Vordergrund.
struct LibraryCommandActions {
    let addLibrary: () -> Void
    let refresh: () -> Void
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
    @Entry var libraryCommands: LibraryCommandActions?
}
