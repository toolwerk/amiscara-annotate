import SwiftUI

#if os(macOS)
import AppKit
#endif

#if os(macOS)
/// Bettet beim Beenden die offenen Dokumente ein, bevor die App endet (#49).
final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        NotificationCenter.default.post(name: AutoEmbedder.appWillQuit, object: nil)
        guard AutoEmbedder.shared.isRunning else { return .terminateNow }
        Task {
            await AutoEmbedder.shared.finishAll(timeout: AutoEmbedder.quitTimeout)
            sender.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }
}
#endif

@main
struct AmiscaraAnnotateApp: App {
    #if os(macOS)
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    #endif

    init() {
        #if os(macOS)
        // Eigene Tableiste statt der Fenstertabs des Mac, wie auf dem iPad.
        NSWindow.allowsAutomaticWindowTabbing = false
        // Fenster und Tabs kommen nach jedem Beenden wieder, auch wenn in den
        // Systemeinstellungen „Fenster beim Beenden schließen“ an ist.
        UserDefaults.standard.set(true, forKey: "NSQuitAlwaysKeepsWindows")
        #endif
        // Der Live-Export hängt sich an die Bibliotheken, bevor sie eingelesen werden (#43).
        _ = LiveExportModel.shared
        // Messfassung: Bibliothek aus dem Startargument (#52); sonst ohne Wirkung.
        BenchLaunch.apply()
        #if os(macOS)
        // Sucht ab jetzt einmal am Tag nach Updates (#56); ohne Schlüssel und im Debug-Bau nie.
        _ = UpdaterController.shared
        #endif
    }

    var body: some Scene {
        // Der Wert ist ein Tab, der aus einem anderen Fenster gelöst wurde.
        WindowGroup(for: TabState.self) { $tab in
            ContentView(initialTab: $tab)
        }
        .commands {
            WindowCommands()
            LibraryCommands()
            SidebarCommands()
            ViewCommands()
            GoCommands()
            ToolCommands()
            MarkCommands()
            ExportCommands()
            #if os(iOS)
            SettingsCommands()
            #else
            UpdateCommands()
            #endif
        }
        #if os(macOS)
        Settings { SettingsView() }
        #endif
    }
}

#if os(iOS)
/// „Einstellungen…“ (⌘,) für das Fenster im Vordergrund; auf dem Mac bringt `Settings` es mit.
struct SettingsCommands: Commands {
    @FocusedValue(\.windowActions) private var actions

    var body: some Commands {
        CommandGroup(replacing: .appSettings) {
            Button("Einstellungen…") { actions?.openSettings() }
                .keyboardShortcut(",")
                .disabled(actions == nil)
        }
    }
}
#endif

/// Ablage und Fenster: Tabs, Öffnen und Schließen für das Fenster im Vordergrund.
struct WindowCommands: Commands {
    @FocusedValue(\.windowActions) private var actions

    /// Tabwechsel im Menü Fenster vor der Liste der Fenster, auf dem iPad vor dem Anordnen.
    #if os(macOS)
    private static let tabPlacement = CommandGroupPlacement.windowList
    #else
    private static let tabPlacement = CommandGroupPlacement.windowArrangement
    #endif

    var body: some Commands {
        CommandGroup(after: .newItem) {
            Button("Neuer Tab") { actions?.newTab() }
                .keyboardShortcut("t")
                .disabled(actions == nil)
            Button("Öffnen…") { actions?.open?() }
                .keyboardShortcut("o")
                .disabled(actions?.open == nil)
        }
        CommandGroup(replacing: .saveItem) {
            Button("Tab schließen") { actions?.closeTab() }
                .keyboardShortcut("w")
                .disabled(actions == nil)
            #if os(macOS)
            Button("Fenster schließen") { actions?.closeWindow() }
                .keyboardShortcut("w", modifiers: [.command, .shift])
                .disabled(actions == nil)
            #endif
        }
        CommandGroup(before: Self.tabPlacement) {
            Button("Nächster Tab") { actions?.nextTab() }
                .keyboardShortcut("]", modifiers: [.command, .shift])
                .disabled((actions?.tabCount ?? 0) < 2)
            Button("Voriger Tab") { actions?.previousTab() }
                .keyboardShortcut("[", modifiers: [.command, .shift])
                .disabled((actions?.tabCount ?? 0) < 2)
            Button("Tab in neuem Fenster") { actions?.detachTab?() }
                .disabled(actions?.detachTab == nil)
            Divider()
        }
    }
}

/// Menü „Darstellung“: Ansicht und Zoom der aktiven Hälfte (ohne Dokument aus) und
/// das Teilen des aktiven Tabs.
struct ViewCommands: Commands {
    @FocusedValue(\.viewCommands) private var actions
    @FocusedValue(\.windowActions) private var windowActions

    var body: some Commands {
        CommandGroup(after: .toolbar) {
            ViewMenuItems(actions: actions, shortcuts: true)
            Divider()
            SplitMenuItems(actions: windowActions)
            Divider()
        }
    }
}

/// Menü „Gehe zu“: Zurück und Vorwärts über die Sprünge mit Links, Blättern, eine Seite nach
/// ihrer Nummer, die andere Hälfte und Lesezeichen der aktuellen Seite, ohne Dokument aus.
struct GoCommands: Commands {
    @FocusedValue(\.navigationCommands) private var actions
    @FocusedValue(\.windowActions) private var windowActions

    var body: some Commands {
        CommandMenu("Gehe zu") {
            Button("Zurück") { actions?.goBack() }
                .keyboardShortcut("[")
                .disabled(actions?.canGoBack != true)
            Button("Vorwärts") { actions?.goForward() }
                .keyboardShortcut("]")
                .disabled(actions?.canGoForward != true)
            Divider()
            Button("Nächste Seite") { actions?.turnPage(1) }
                .keyboardShortcut(.downArrow, modifiers: [.command, .option])
                .disabled(actions == nil)
            Button("Vorige Seite") { actions?.turnPage(-1) }
                .keyboardShortcut(.upArrow, modifiers: [.command, .option])
                .disabled(actions == nil)
            Button("Seite…") { actions?.askForPage() }
                .keyboardShortcut("g", modifiers: [.command, .option])
                .disabled(actions == nil)
            Button("Links auf der Seite…") { actions?.showLinks() }
                .keyboardShortcut("l", modifiers: [.command, .option])
                .disabled(actions == nil)
            Button("Andere Hälfte") { windowActions?.otherPane?() }
                .keyboardShortcut("a", modifiers: [.command, .option])
                .disabled(windowActions?.otherPane == nil)
            Divider()
            Button {
                actions?.toggleBookmark()
            } label: {
                actions?.hasBookmark == true ? Text("Lesezeichen entfernen") : Text("Lesezeichen setzen")
            }
            .keyboardShortcut("d")
            .disabled(actions?.canBookmark != true)
        }
    }
}

/// „Exportieren…“ (⇧⌘E), „In PDF schreiben…“ (⌥⌘E) und „Einbettung zurücknehmen“ im Menü
/// Ablage, für die aktive Hälfte (#42, #44, #48).
struct ExportCommands: Commands {
    @FocusedValue(\.navigationCommands) private var actions

    var body: some Commands {
        CommandGroup(after: .importExport) {
            Button("Exportieren…") { actions?.exportMarkdown() }
                .keyboardShortcut("e", modifiers: [.command, .shift])
                .disabled(actions?.canExport != true)
            Button("In PDF schreiben…") { actions?.embed() }
                .keyboardShortcut("e", modifiers: [.command, .option])
                .disabled(actions?.canEmbed != true)
            Button("Einbettung zurücknehmen") { actions?.undoEmbedding() }
                .disabled(actions?.canUndoEmbedding != true)
        }
    }
}

extension FocusedValues {
    @Entry var windowActions: WindowActions?
    @Entry var libraryCommands: LibraryCommandActions?
    @Entry var viewCommands: ViewActions?
    @Entry var navigationCommands: NavigationActions?
    @Entry var markCommands: MarkActions?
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
