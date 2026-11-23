import SwiftUI
import UniformTypeIdentifiers

/// Ein Fenster: leer mit „PDF öffnen“ oder das Dokument als Kachelansicht mit
/// Seitenleiste.
struct ContentView: View {
    @State private var model = DocumentModel()
    @State private var themes = ThemeStore.shared
    @State private var showImporter = false
    @Environment(\.openURL) private var openURL
    /// Eingabe der Passwortabfrage, bei jeder Anzeige leer.
    @State private var password = ""

    /// Erscheinungsbild des offenen Dokuments, ohne Dokument das globale.
    private var theme: PageTheme { themes.theme(for: model.filePath) }

    var body: some View {
        frame
            .fileImporter(isPresented: $showImporter, allowedContentTypes: [.pdf]) { result in
                guard case .success(let url) = result else { return }
                Task { await model.open(url) }
            }
            .alert(
                "Das PDF lässt sich nicht öffnen",
                isPresented: Binding(
                    get: { model.openError != nil },
                    set: { if !$0 { model.openError = nil } }),
                presenting: model.openError
            ) { _ in
                Button("OK") { model.openError = nil }
            } message: { message in
                Text(message)
            }
            .alert(
                "Link öffnen?",
                isPresented: Binding(
                    get: { model.pendingURL != nil },
                    set: { if !$0 { model.pendingURL = nil } }),
                presenting: model.pendingURL
            ) { url in
                Button("Abbrechen", role: .cancel) { model.pendingURL = nil }
                Button("Öffnen") {
                    model.pendingURL = nil
                    openURL(url)
                }
            } message: { url in
                Text(verbatim: url.absoluteString)
            }
            .focusedSceneValue(
                \.openPDF, model.sessionError == nil ? OpenPDFAction { showImporter = true } : nil
            )
            .focusedSceneValue(\.viewCommands, viewActions)
            .focusedSceneValue(\.navigationCommands, navigationActions)
            .preferredColorScheme(theme.colorScheme)
            .onChange(of: theme.tileStyle, initial: true) { _, style in
                model.thumbnails.setStyle(style)
            }
            .onDisappear { model.close() }
    }

    /// Mit Dokument Seitenleiste und Ansicht, ohne nur die Ansicht.
    @ViewBuilder private var frame: some View {
        if model.sessionError == nil, let document = model.document {
            NavigationSplitView {
                Sidebar(model: model, document: document, style: theme.tileStyle)
                    .navigationSplitViewColumnWidth(min: 150, ideal: 190, max: 320)
            } detail: {
                window
            }
        } else {
            NavigationStack { window }
        }
    }

    private var window: some View {
        content
            .navigationTitle(model.fileName ?? String(localized: "Amiscara Annotate"))
            #if os(macOS)
            .navigationSubtitle(pageLabel ?? "")
            #else
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { toolbar }
            .alert(
                Text("„\(model.passwordPrompt?.fileName ?? "")“ ist geschützt"),
                // Schließen geht nur über die Knöpfe, die die Abfrage selbst beenden.
                isPresented: Binding(get: { model.passwordPrompt != nil }, set: { _ in }),
                presenting: model.passwordPrompt
            ) { _ in
                SecureField("Passwort", text: $password)
                Button("Abbrechen", role: .cancel) {
                    password = ""
                    model.cancelPassword()
                }
                Button("Öffnen und merken") { submitPassword(remember: true) }
                    .disabled(password.isEmpty)
                Button("Öffnen") { submitPassword(remember: false) }
                    .keyboardShortcut(.defaultAction)
                    .disabled(password.isEmpty)
            } message: { prompt in
                prompt.wrong
                    ? Text("Das Passwort ist falsch. Versuche es noch einmal.")
                    : Text("Gib das Passwort ein, um das PDF zu öffnen.")
            }
            .onChange(of: model.passwordPrompt) { password = "" }
    }

    private func submitPassword(remember: Bool) {
        let entered = password
        password = ""
        model.submitPassword(entered, remember: remember)
    }

    @ViewBuilder private var content: some View {
        if let error = model.sessionError {
            ContentUnavailableView {
                Label("PDF-Engine nicht verfügbar", systemImage: "exclamationmark.triangle")
            } description: {
                Text(error)
            }
        } else if let document = model.document {
            DocumentCanvas(
                document: document, settings: model.settings, style: theme.tileStyle,
                navigation: model.navigation,
                onViewChange: { page, zoom in model.viewChanged(page: page, zoom: zoom) },
                onUserZoom: { zoom in model.userZoomed(zoom) },
                onHistoryChange: { back, forward in model.historyChanged(back: back, forward: forward) },
                onLinkTap: { page, point, tolerance, generation in
                    Task {
                        await model.linkTapped(
                            page: page, point: point, tolerance: tolerance, generation: generation)
                    }
                },
                queue: model.renderQueue
            )
            .ignoresSafeArea(edges: .bottom)
        } else {
            ContentUnavailableView {
                Label("Kein PDF geöffnet", systemImage: "doc")
            } actions: {
                Button("PDF öffnen") { showImporter = true }
                    .buttonStyle(.borderedProminent)
            }
        }
    }

    /// „Seite x von N · 125 %“, nil ohne Dokument.
    private var pageLabel: String? {
        guard model.pageCount > 0 else { return nil }
        let percent = Int((model.zoom * 100).rounded())
        return String(localized: "Seite \(model.currentPage + 1) von \(model.pageCount) · \(percent) %")
    }

    /// Befehle des Menüs „Darstellung“, nil ohne Dokument.
    private var viewActions: ViewActions? {
        guard model.document != nil else { return nil }
        let model = model
        return ViewActions(
            settings: model.settings, setMode: model.setMode, setCoverAlone: model.setCoverAlone,
            zoomIn: model.zoomIn, zoomOut: model.zoomOut, actualSize: model.actualSize,
            fitWidth: model.fitWidth, fitPage: model.fitPage)
    }

    /// Befehle des Menüs „Gehe zu“, nil ohne Dokument.
    private var navigationActions: NavigationActions? {
        guard model.document != nil else { return nil }
        let model = model
        return NavigationActions(
            canGoBack: model.canGoBack, canGoForward: model.canGoForward,
            goBack: model.goBack, goForward: model.goForward)
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if model.document != nil {
            ToolbarItemGroup(placement: .navigation) {
                Button {
                    model.goBack()
                } label: {
                    Label("Zurück", systemImage: "chevron.left")
                }
                .help("Zurück (⌘[)")
                .disabled(!model.canGoBack)
                Button {
                    model.goForward()
                } label: {
                    Label("Vorwärts", systemImage: "chevron.right")
                }
                .help("Vorwärts (⌘])")
                .disabled(!model.canGoForward)
            }
        }
        #if os(iOS)
        ToolbarItem(placement: .principal) {
            VStack(spacing: 0) {
                Text(model.fileName ?? String(localized: "Amiscara Annotate"))
                    .font(.headline)
                if let pageLabel {
                    Text(pageLabel)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
            }
        }
        #endif
        ToolbarItem(placement: .primaryAction) {
            Menu {
                ViewMenuItems(actions: viewActions, shortcuts: false)
            } label: {
                Label("Darstellung", systemImage: "rectangle.split.2x1")
            }
            .help("Darstellung")
            .disabled(viewActions == nil)
        }
        ToolbarItem(placement: .primaryAction) {
            Menu {
                Picker("Erscheinungsbild", selection: themeSelection) {
                    ForEach(PageTheme.allCases, id: \.self) { theme in
                        Text(theme.title).tag(theme)
                    }
                }
                .pickerStyle(.inline)
                Divider()
                Toggle("Nur für dieses Dokument", isOn: documentOnly)
                    .disabled(model.filePath == nil)
            } label: {
                Label("Erscheinungsbild", systemImage: "circle.lefthalf.filled")
            }
            .help("Erscheinungsbild")
        }
        ToolbarItem(placement: .primaryAction) {
            Button {
                showImporter = true
            } label: {
                Label("Öffnen", systemImage: "folder")
            }
            .help("PDF öffnen (⌘O)")
            .disabled(model.sessionError != nil)
        }
    }
}

extension ContentView {
    /// Auswahl im Menü: ändert die Ausnahme des Dokuments, wenn es eine hat, sonst das
    /// globale Erscheinungsbild.
    fileprivate var themeSelection: Binding<PageTheme> {
        let themes = themes
        let path = model.filePath
        return Binding(
            get: { themes.theme(for: path) },
            set: { theme in
                if let path, themes.hasOverride(path) {
                    themes.setOverride(theme, for: path)
                } else {
                    themes.setGlobal(theme)
                }
            })
    }

    /// „Nur für dieses Dokument“: an legt die Ausnahme mit dem aktuellen Erscheinungsbild
    /// an, aus entfernt sie.
    fileprivate var documentOnly: Binding<Bool> {
        let themes = themes
        let path = model.filePath
        return Binding(
            get: { themes.hasOverride(path) },
            set: { on in
                guard let path else { return }
                if on {
                    themes.setOverride(themes.theme(for: path), for: path)
                } else {
                    themes.removeOverride(path)
                }
            })
    }
}

/// Befehle und Stand des Menüs „Darstellung“ für das Fenster im Vordergrund.
struct ViewActions {
    let settings: ViewSettings
    let setMode: (ViewMode) -> Void
    let setCoverAlone: (Bool) -> Void
    let zoomIn: () -> Void
    let zoomOut: () -> Void
    let actualSize: () -> Void
    let fitWidth: () -> Void
    let fitPage: () -> Void
}

/// Zurück und Vorwärts für das Fenster im Vordergrund (Menü „Gehe zu“).
struct NavigationActions {
    let canGoBack: Bool
    let canGoForward: Bool
    let goBack: () -> Void
    let goForward: () -> Void
}

/// Einträge des Menüs „Darstellung“, in der Menüleiste mit Tastenkürzeln, in der
/// Werkzeugleiste ohne (sonst wären die Kürzel doppelt belegt).
struct ViewMenuItems: View {
    let actions: ViewActions?
    let shortcuts: Bool

    var body: some View {
        modeToggle("Fortlaufend", .continuous, key: "1")
        modeToggle("Einzelseite", .singlePage, key: "2")
        modeToggle("Doppelseite", .twoPages, key: "3")
        Toggle(
            "Deckblatt einzeln",
            isOn: Binding(
                get: { actions?.settings.coverAlone ?? true },
                set: { actions?.setCoverAlone($0) }))
            .disabled(actions?.settings.mode != .twoPages)
        Divider()
        Button("Vergrößern") { actions?.zoomIn() }
            .keyboardShortcut(shortcut("+"))
            .disabled(actions == nil)
        Button("Verkleinern") { actions?.zoomOut() }
            .keyboardShortcut(shortcut("-"))
            .disabled(actions == nil)
        Button("Originalgröße") { actions?.actualSize() }
            .keyboardShortcut(shortcut("0"))
            .disabled(actions == nil)
        Toggle(
            "Seitenbreite",
            isOn: Binding(get: { actions?.settings.zoom == .fitWidth }, set: { _ in actions?.fitWidth() }))
            .disabled(actions == nil)
        Toggle(
            "Ganze Seite",
            isOn: Binding(get: { actions?.settings.zoom == .fitPage }, set: { _ in actions?.fitPage() }))
            .disabled(actions == nil)
    }

    private func modeToggle(_ title: LocalizedStringKey, _ mode: ViewMode, key: KeyEquivalent) -> some View {
        Toggle(
            title,
            isOn: Binding(get: { actions?.settings.mode == mode }, set: { _ in actions?.setMode(mode) }))
            .keyboardShortcut(shortcut(key))
            .disabled(actions == nil)
    }

    private func shortcut(_ key: KeyEquivalent) -> KeyboardShortcut? {
        shortcuts ? KeyboardShortcut(key) : nil
    }
}
