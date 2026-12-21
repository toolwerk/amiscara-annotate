import SwiftUI
import UniformTypeIdentifiers

/// Ein Fenster: liest seinen gespeicherten Zustand und legt damit das Modell an. Nimmt
/// PDFs von außen an (Finder, Teilen, Dateien-App) und öffnet sie wie „Öffnen…“.
struct ContentView: View {
    /// Ein Tab, der aus einem anderen Fenster gelöst wurde; der gespeicherte Zustand
    /// geht vor.
    @Binding var initialTab: TabState?
    @SceneStorage("workspace") private var stored: Data?
    @State private var window: WindowModel?
    /// PDFs von außen, die vor dem Modell ankommen (Kaltstart).
    @State private var waiting: [URL] = []
    @State private var welcome = WelcomeModel.shared

    var body: some View {
        Group {
            if welcome.isShown {
                // Bis zur ersten Bibliothek (#50); PDFs von außen warten so lange.
                WelcomeView(model: welcome, author: .shared)
            } else if let window {
                WindowView(window: window, stored: $stored)
            } else {
                Color.clear
                    .onAppear {
                        let model = WindowModel(
                            stored: stored, initialTab: initialTab, session: CoreSession.opener,
                            readingStore: CoreReadingStore.shared, markupLibraries: LibraryModel.shared,
                            toolBox: .shared)
                        let library = LibraryModel.shared
                        model.onOpened = { url in library.noteOpened(file: url) }
                        window = model
                        for url in waiting { Self.route(url, to: model) }
                        waiting = []
                    }
            }
        }
        .onOpenURL { url in
            if let window {
                Self.route(url, to: window)
            } else {
                waiting.append(url)
            }
        }
        // Ein offenes Fenster nimmt die Datei; nur ohne Fenster legt SwiftUI eins an.
        .handlesExternalEvents(preferring: ["*"], allowing: ["*"])
    }

    /// Ein Link `amiscara-annotate://` aus dem Export (#45) geht an `openLink`, eine Datei an
    /// `openExternal`.
    private static func route(_ url: URL, to window: WindowModel) {
        if url.scheme?.lowercased() == AnnotationLink.scheme {
            window.openLink(CoreLinks.parse(url))
        } else {
            window.openExternal(url)
        }
    }
}

/// Tableiste, darunter der aktive Tab; Titel, Menüs und Erscheinungsbild folgen der
/// aktiven Hälfte.
private struct WindowView: View {
    let window: WindowModel
    @Binding var stored: Data?
    @State private var themes = ThemeStore.shared
    @State private var library = LibraryModel.shared
    @State private var showImporter = false
    @State private var importTarget = ImportTarget.window
    /// Das offene Sheet „Exportieren“ (#42, #44).
    @State private var markdownExport: MarkdownExportModel?
    /// Das offene Sheet „In PDF schreiben“ (#48).
    @State private var embedding: EmbedModel?
    @Environment(\.openURL) private var openURL
    /// Eingabe der Passwortabfrage, bei jeder Anzeige leer.
    @State private var password = ""
    /// „Gehe zu“ › „Seite…“ fragt nach der Nummer.
    @State private var asksForPage = false
    /// Die Liste „Links auf der Seite“ ist offen.
    @State private var showsLinks = false
    @Environment(\.openWindow) private var openWindow
    @Environment(\.dismissWindow) private var dismissWindow
    @Environment(\.scenePhase) private var scenePhase
    #if os(macOS)
    @Environment(\.openSettings) private var openSettings
    #else
    @State private var showsSettings = false
    #endif

    private var model: DocumentModel? { window.activeModel }

    /// Erscheinungsbild der aktiven Hälfte, ohne Dokument das globale.
    private var theme: PageTheme { themes.theme(for: model?.filePath) }

    private var title: String {
        window.title(of: window.activeTab.active) ?? String(localized: "Amiscara Annotate")
    }

    var body: some View {
        frame
            .fileImporter(
                isPresented: $showImporter,
                allowedContentTypes: importTarget.choosesFolder ? [.folder] : [.pdf]
            ) { result in
                guard case .success(let url) = result else { return }
                let target = importTarget
                switch target {
                case .window: Task { await window.open(url) }
                case .pane(let pane): Task { await window.replace(pane, with: url) }
                case .newLibrary: library.addLibrary(url)
                case .libraryFolder(let id): library.rechoose(id, folder: url)
                }
            }
            .alert(
                "Bibliothek",
                isPresented: Binding(
                    get: { library.message != nil },
                    set: { if !$0 { library.message = nil } }),
                presenting: library.message
            ) { _ in
                Button("OK") { library.message = nil }
            } message: { message in
                Text(message)
            }
            .focusedSceneValue(\.libraryCommands, libraryCommands)
            .alert(
                "Das PDF lässt sich nicht öffnen",
                isPresented: Binding(
                    get: { window.openError != nil },
                    set: { if !$0 { window.openError = nil } }),
                presenting: window.openError
            ) { _ in
                Button("OK") { window.openError = nil }
            } message: { message in
                Text(message)
            }
            .focusedSceneValue(\.windowActions, windowActions)
            .alert(
                "Link aus dem Export",
                isPresented: Binding(
                    get: { window.linkNotice != nil },
                    set: { if !$0 { window.linkNotice = nil } }),
                presenting: window.linkNotice
            ) { notice in
                if notice == .unknownLibrary, library.shelfError == nil {
                    Button("Bibliothek hinzufügen…") {
                        window.linkNotice = nil
                        showImporter(for: .newLibrary)
                    }
                }
                Button("OK", role: .cancel) { window.linkNotice = nil }
            } message: { notice in
                Text(notice.message)
            }
            .alert(
                "Link öffnen?",
                isPresented: Binding(
                    get: { model?.pendingURL != nil },
                    set: { if !$0 { model?.pendingURL = nil } }),
                presenting: model?.pendingURL
            ) { url in
                Button("Abbrechen", role: .cancel) { model?.pendingURL = nil }
                Button("Öffnen") {
                    model?.pendingURL = nil
                    openURL(url)
                }
            } message: { url in
                Text(verbatim: url.absoluteString)
            }
            .focusedSceneValue(\.viewCommands, viewActions)
            .focusedSceneValue(\.navigationCommands, navigationActions)
            .focusedSceneValue(\.markCommands, markActions)
            .modifier(PageNumberAlert(isShown: $asksForPage, model: model))
            .sheet(isPresented: $showsLinks) { if let model { PageLinksSheet(model: model) } }
            .preferredColorScheme(theme.colorScheme)
            .onChange(of: window.snapshot, initial: true) { _, snapshot in stored = snapshot }
            .onDisappear { window.close() }
            // Lesestellen sichern, bevor die App in den Hintergrund geht; gewartet wird, bis
            // sie geschrieben sind, weil das System die App danach jederzeit anhalten kann.
            .onChange(of: scenePhase) { _, phase in
                if phase != .active { window.flushReadingPlaces() }
                if phase == .active { library.refreshAll() }
            }
            #if os(macOS)
            // Beim Beenden mit ⌘Q kommen weder onDisappear noch scenePhase zuverlässig:
            // die Stellen werden geschrieben, bevor der Prozess endet.
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)) { _ in
                window.flushReadingPlaces()
            }
            #endif
    }

    /// Mit Dokument in der aktiven Hälfte Seitenleiste (für diese Hälfte) und Tabs, sonst
    /// nur die Tabs.
    @ViewBuilder private var frame: some View {
        if window.sessionError == nil, let model, let document = model.document {
            NavigationSplitView {
                Sidebar(model: model, document: document, style: theme.tileStyle)
                    .navigationSplitViewColumnWidth(min: 150, ideal: 190, max: 320)
            } detail: {
                content
            }
        } else {
            NavigationStack { content }
        }
    }

    private var content: some View {
        VStack(spacing: 0) {
            TabStrip(window: window, onClose: closeTab, onDetach: detachTab)
            Divider()
            PaneSplit(window: window, tab: window.activeTab, themes: themes, onImport: showImporter(for:),
                onSettings: showSettings(library:))
                #if os(iOS)
                .overlay { ToolPalette(markups: model?.document != nil ? model?.markups : nil) }
                #endif
        }
        .navigationTitle(title)
        #if os(macOS)
        .navigationSubtitle(pageLabel ?? "")
        #else
        .navigationBarTitleDisplayMode(.inline)
        #endif
        #if os(macOS)
        .toolbar(id: "document") { macToolbar }
        #else
        .toolbar { toolbar }
        #endif
        .alert(
            Text("„\(window.passwordModel?.passwordPrompt?.fileName ?? "")“ ist geschützt"),
            // Schließen geht nur über die Knöpfe, die die Abfrage selbst beenden.
            isPresented: Binding(get: { window.passwordModel != nil }, set: { _ in }),
            presenting: window.passwordModel?.passwordPrompt
        ) { _ in
            SecureField("Passwort", text: $password)
            Button("Abbrechen", role: .cancel) {
                password = ""
                if let prompting = window.passwordModel { window.cancelPassword(prompting) }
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
        .onChange(of: window.passwordModel?.passwordPrompt) { password = "" }
        .modifier(BookmarkRenameAlert(model: model))
        .sheet(
            isPresented: Binding(get: { markdownExport != nil }, set: { if !$0 { markdownExport = nil } })
        ) {
            if let markdownExport { MarkdownExportSheet(model: markdownExport) }
        }
        #if os(iOS)
        .sheet(isPresented: $showsSettings) {
            SettingsView().presentationSizing(.page)
        }
        #endif
        .sheet(isPresented: Binding(get: { embedding != nil }, set: { if !$0 { embedding = nil } })) {
            if let embedding { EmbedSheet(model: embedding) }
        }
    }

    /// Öffnet die Einstellungen (#50), mit `library` bei dieser Bibliothek: auf dem Mac das
    /// Einstellungsfenster, auf dem iPad ein Blatt.
    private func showSettings(library: String?) {
        SettingsNavigation.shared.show(library: library)
        #if os(macOS)
        openSettings()
        #else
        showsSettings = true
        #endif
    }

    /// Öffnet „In PDF schreiben“ für die aktive Hälfte (#48).
    private func embedIntoPDF() {
        guard let model else { return }
        Task { embedding = await model.embedModel() }
    }

    /// Öffnet „Exportieren“ für die aktive Hälfte.
    private func exportMarkdown() {
        guard let model else { return }
        Task { markdownExport = await model.markdownExport(templates: CoreExportTemplates.shared) }
    }

    private func submitPassword(remember: Bool) {
        let entered = password
        password = ""
        window.passwordModel?.submitPassword(entered, remember: remember)
    }

    private func showImporter(for target: ImportTarget) {
        importTarget = target
        showImporter = true
    }

    /// Schließt einen Tab; der letzte schließt auf dem Mac das Fenster, auf dem iPad
    /// bleibt ein leerer Tab.
    private func closeTab(_ tab: UUID) {
        guard window.closeTab(tab) == .lastTabClosed else { return }
        #if os(macOS)
        dismissWindow()
        #endif
    }

    private func detachTab(_ tab: UUID) {
        guard let detached = window.detachTab(tab) else { return }
        openWindow(value: detached)
    }

    /// „Seite x von N · 125 %“, nil ohne Dokument.
    private var pageLabel: String? {
        guard let model, model.pageCount > 0 else { return nil }
        let percent = Int((model.zoom * 100).rounded())
        return String(localized: "Seite \(model.currentPage + 1) von \(model.pageCount) · \(percent) %")
    }

    /// Befehle des Menüs „Darstellung“ für die aktive Hälfte, nil ohne Dokument.
    private var viewActions: ViewActions? {
        guard let model, model.document != nil else { return nil }
        return ViewActions(
            settings: model.settings, setMode: model.setMode, setCoverAlone: model.setCoverAlone,
            zoomIn: model.zoomIn, zoomOut: model.zoomOut, actualSize: model.actualSize,
            fitWidth: model.fitWidth, fitPage: model.fitPage)
    }

    /// Befehle der Menüs Ablage, Fenster und Teilen für dieses Fenster.
    private var windowActions: WindowActions {
        let window = window
        let tab = window.activeTab
        return WindowActions(
            open: window.sessionError == nil ? { showImporter(for: .window) } : nil,
            newTab: { window.newTab() },
            closeTab: { closeTab(tab.id) },
            closeWindow: { dismissWindow() },
            nextTab: { window.selectNext() },
            previousTab: { window.selectPrevious() },
            tabCount: window.state.tabs.count,
            detachTab: window.state.tabs.count > 1 ? { detachTab(tab.id) } : nil,
            canSplit: tab.isSplit || tab.panes[0].file != nil,
            splitAxis: tab.isSplit ? tab.axis : nil,
            split: { window.split($0) },
            unsplit: { window.unsplit() },
            openSettings: { showSettings(library: nil) },
            otherPane: tab.isSplit ? { window.activate(tab.panes[1 - tab.activePane].id) } : nil)
    }

    /// Befehle der Bibliothek, nil wenn sich das Regal nicht lesen lässt.
    private var libraryCommands: LibraryCommandActions? {
        guard library.shelfError == nil else { return nil }
        let library = library
        return LibraryCommandActions(
            addLibrary: { showImporter(for: .newLibrary) },
            refresh: { library.refreshAll() })
    }

    /// Befehle des Menüs „Gehe zu“, nil ohne Dokument.
    private var navigationActions: NavigationActions? {
        guard let model, model.document != nil else { return nil }
        return NavigationActions(
            canGoBack: model.canGoBack, canGoForward: model.canGoForward,
            goBack: model.goBack, goForward: model.goForward, canBookmark: model.markups.canMark,
            hasBookmark: model.markups.bookmark(onPage: model.currentPage) != nil,
            toggleBookmark: { Task { await model.toggleBookmark() } },
            canExport: model.canExportMarkdown, exportMarkdown: exportMarkdown,
            canEmbed: model.canEmbed, embed: embedIntoPDF,
            canUndoEmbedding: model.canUndoEmbedding, undoEmbedding: { Task { await model.undoEmbedding() } },
            turnPage: { model.markups.canvas.source?.turnPage(by: $0) }, askForPage: { asksForPage = true },
            showLinks: { showsLinks = true })
    }

    /// Befehle der Menüs „Werkzeuge“ und „Markieren“, nil ohne Dokument.
    private var markActions: MarkActions? {
        guard let model, model.document != nil else { return nil }
        let markups = model.markups
        return MarkActions(
            tool: markups.tool, canMark: markups.canMark, colors: markups.colors, color: markups.lastColor,
            hasNoteTarget: markups.hasNoteTarget, choose: { markups.tool = $0 }, mark: { markups.mark($0) },
            chooseColor: { markups.chooseColor(at: $0) }, writeNote: { markups.writeNote() },
            writeTextBox: { markups.writeTextBox() })
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if let model, model.document != nil {
            ToolbarItemGroup(placement: .navigation) {
                Button {
                    window.newTab()
                } label: {
                    Label("Bibliothek", systemImage: "books.vertical")
                }
                .help("Bibliothek in einem neuen Tab")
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
                Text(title)
                    .font(.headline)
                if let pageLabel {
                    Text(pageLabel)
                        .font(.caption)
                        .foregroundStyle(.readableSecondary)
                        .monospacedDigit()
                }
            }
        }
        #endif
        ToolbarItem(placement: .primaryAction) {
            Button {
                exportMarkdown()
            } label: {
                Label("Exportieren…", systemImage: "square.and.arrow.up")
            }
            .help("Annotationen exportieren")
            .disabled(model?.canExportMarkdown != true)
        }
        ToolbarItem(placement: .primaryAction) {
            Button {
                embedIntoPDF()
            } label: {
                Label("In PDF schreiben…", systemImage: "arrow.down.doc")
            }
            .help("Annotationen in das PDF schreiben")
            .disabled(model?.canEmbed != true)
        }
        ToolbarItem(placement: .primaryAction) {
            Menu {
                SplitMenuItems(actions: windowActions)
            } label: {
                Label("Teilen", systemImage: "rectangle.split.2x1")
            }
            .help("Teilen")
            .disabled(!windowActions.canSplit)
        }
        ToolbarItem(placement: .primaryAction) {
            Menu {
                ViewMenuItems(actions: viewActions, shortcuts: false)
            } label: {
                Label("Darstellung", systemImage: "book.pages")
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
                    .disabled(model?.filePath == nil)
            } label: {
                Label("Erscheinungsbild", systemImage: "circle.lefthalf.filled")
            }
            .help("Erscheinungsbild")
        }
        ToolbarItem(placement: .primaryAction) {
            Button {
                showImporter(for: .window)
            } label: {
                Label("Öffnen", systemImage: "folder")
            }
            .help("PDF öffnen (⌘O)")
            .disabled(window.sessionError != nil)
        }
    }
}

#if os(macOS)
extension WindowView {
    /// Markierungen der aktiven Hälfte, nil ohne Dokument.
    fileprivate var activeMarkups: MarkupModel? {
        guard let model, model.document != nil else { return nil }
        return model.markups
    }

    /// Werkzeugleiste des Mac: über „Symbolleiste anpassen…“ des Systems änderbar (docs/app.md,
    /// Abschnitt „Werkzeugleiste, Palette und Rückgängig“).
    @ToolbarContentBuilder fileprivate var macToolbar: some CustomizableToolbarContent {
        navigationItems
        markupItems
        drawingItems
        trailingItems
    }

    @ToolbarContentBuilder private var navigationItems: some CustomizableToolbarContent {
        ToolbarItem(id: "library", placement: .navigation) {
            Button {
                window.newTab()
            } label: {
                Label("Bibliothek", systemImage: "books.vertical")
            }
            .help("Bibliothek in einem neuen Tab")
            .disabled(model?.document == nil)
        }
        ToolbarItem(id: "back", placement: .navigation) {
            Button {
                model?.goBack()
            } label: {
                Label("Zurück", systemImage: "chevron.left")
            }
            .help("Zurück (⌘[)")
            .disabled(!(model?.canGoBack ?? false))
        }
        ToolbarItem(id: "forward", placement: .navigation) {
            Button {
                model?.goForward()
            } label: {
                Label("Vorwärts", systemImage: "chevron.right")
            }
            .help("Vorwärts (⌘])")
            .disabled(!(model?.canGoForward ?? false))
        }
    }

    @ToolbarContentBuilder private var markupItems: some CustomizableToolbarContent {
        ToolbarItem(id: "select") { ToolToggle(markups: activeMarkups, tool: nil) }
        ToolbarItem(id: "hand") { ToolToggle(markups: activeMarkups, tool: .hand) }
        ToolbarItem(id: "highlight") { ToolToggle(markups: activeMarkups, tool: .text(.highlight)) }
        ToolbarItem(id: "underline") { ToolToggle(markups: activeMarkups, tool: .text(.underline)) }
        ToolbarItem(id: "strikeout") { ToolToggle(markups: activeMarkups, tool: .text(.strikeout)) }
        ToolbarItem(id: "squiggly") { ToolToggle(markups: activeMarkups, tool: .text(.squiggly)) }
    }

    @ToolbarContentBuilder private var drawingItems: some CustomizableToolbarContent {
        ToolbarItem(id: "ink") { InkToolMenu(markups: activeMarkups) }
        ToolbarItem(id: "shapes") { ShapeToolMenu(markups: activeMarkups) }
        ToolbarItem(id: "note") { ToolToggle(markups: activeMarkups, tool: .note) }
        ToolbarItem(id: "textbox") { ToolToggle(markups: activeMarkups, tool: .textbox) }
        ToolbarItem(id: "eraser") { ToolToggle(markups: activeMarkups, tool: .eraser) }
        ToolbarItem(id: "colors") {
            HStack(spacing: 2) { ColorSwatches(markups: activeMarkups) }
        }
        ToolbarItem(id: "favorites") {
            Menu {
                PresetMenuItems(markups: activeMarkups)
            } label: {
                Label("Favoriten", systemImage: "star")
            }
            .help("Favoriten: Werkzeug, Farbe und Breite")
            .disabled(activeMarkups == nil)
        }
    }

    @ToolbarContentBuilder private var trailingItems: some CustomizableToolbarContent {
        ToolbarItem(id: "undo") { UndoButton(redo: false) }
        ToolbarItem(id: "redo") { UndoButton(redo: true) }
        ToolbarItem(id: "bookmark") {
            let marked = navigationActions?.hasBookmark ?? false
            Button {
                navigationActions?.toggleBookmark()
            } label: {
                Label(
                    marked ? LocalizedStringKey("Lesezeichen entfernen") : "Lesezeichen setzen",
                    systemImage: marked ? "bookmark.fill" : "bookmark")
            }
            .help(
                marked
                    ? LocalizedStringKey("Lesezeichen dieser Seite entfernen (⌘D)")
                    : "Lesezeichen für diese Seite setzen (⌘D)")
            .disabled(navigationActions?.canBookmark != true)
        }
        ToolbarItem(id: "export") {
            Button {
                navigationActions?.exportMarkdown()
            } label: {
                Label("Exportieren…", systemImage: "square.and.arrow.up")
            }
            .help("Annotationen exportieren (⇧⌘E)")
            .disabled(navigationActions?.canExport != true)
        }
        ToolbarItem(id: "embed") {
            Button {
                navigationActions?.embed()
            } label: {
                Label("In PDF schreiben…", systemImage: "arrow.down.doc")
            }
            .help("Annotationen in das PDF schreiben (⌥⌘E)")
            .disabled(navigationActions?.canEmbed != true)
        }
        ToolbarItem(id: "split") {
            Menu {
                SplitMenuItems(actions: windowActions)
            } label: {
                Label("Teilen", systemImage: "rectangle.split.2x1")
            }
            .help("Teilen")
            .disabled(!windowActions.canSplit)
        }
        ToolbarItem(id: "view") {
            Menu {
                ViewMenuItems(actions: viewActions, shortcuts: false)
            } label: {
                Label("Darstellung", systemImage: "book.pages")
            }
            .help("Darstellung")
            .disabled(viewActions == nil)
        }
        ToolbarItem(id: "appearance") {
            Menu {
                Picker("Erscheinungsbild", selection: themeSelection) {
                    ForEach(PageTheme.allCases, id: \.self) { theme in
                        Text(theme.title).tag(theme)
                    }
                }
                .pickerStyle(.inline)
                Divider()
                Toggle("Nur für dieses Dokument", isOn: documentOnly)
                    .disabled(model?.filePath == nil)
            } label: {
                Label("Erscheinungsbild", systemImage: "circle.lefthalf.filled")
            }
            .help("Erscheinungsbild")
        }
        ToolbarItem(id: "open") {
            Button {
                showImporter(for: .window)
            } label: {
                Label("Öffnen", systemImage: "folder")
            }
            .help("PDF öffnen (⌘O)")
            .disabled(window.sessionError != nil)
        }
    }
}
#endif

extension WindowView {
    /// Auswahl im Menü: ändert die Ausnahme des Dokuments, wenn es eine hat, sonst das
    /// globale Erscheinungsbild.
    fileprivate var themeSelection: Binding<PageTheme> {
        let themes = themes
        let path = model?.filePath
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
        let path = model?.filePath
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

/// Befehle der Menüs Ablage, Fenster und Teilen für das Fenster im Vordergrund.
struct WindowActions {
    /// nil, wenn die Sitzung des Kerns nicht läuft.
    let open: (() -> Void)?
    let newTab: () -> Void
    /// ⌘W: der aktive Tab.
    let closeTab: () -> Void
    let closeWindow: () -> Void
    let nextTab: () -> Void
    let previousTab: () -> Void
    let tabCount: Int
    /// Aktiven Tab in ein neues Fenster lösen, nil bei nur einem Tab.
    let detachTab: (() -> Void)?
    /// Ob sich der aktive Tab teilen lässt: geteilt oder mit Datei.
    let canSplit: Bool
    /// Achse des geteilten aktiven Tabs, ungeteilt nil.
    let splitAxis: SplitAxis?
    let split: (SplitAxis) -> Void
    let unsplit: () -> Void
    let openSettings: () -> Void
    /// Macht die andere Hälfte zur aktiven, nil ohne Teilung.
    let otherPane: (() -> Void)?
}

/// Einträge „Nebeneinander“, „Untereinander“ und „Teilung aufheben“, ohne Kürzel.
struct SplitMenuItems: View {
    let actions: WindowActions?

    var body: some View {
        axisToggle("Nebeneinander", .sideBySide)
        axisToggle("Untereinander", .stacked)
        Button("Teilung aufheben") { actions?.unsplit() }
            .disabled(actions?.splitAxis == nil)
    }

    private func axisToggle(_ title: LocalizedStringKey, _ axis: SplitAxis) -> some View {
        Toggle(
            title,
            isOn: Binding(get: { actions?.splitAxis == axis }, set: { _ in actions?.split(axis) }))
            .disabled(actions?.canSplit != true)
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
    /// Ob die aktuelle Seite ein Lesezeichen bekommen kann (Dokument einer Bibliothek).
    let canBookmark: Bool
    /// Ob die aktuelle Seite schon ein Lesezeichen hat.
    let hasBookmark: Bool
    let toggleBookmark: () -> Void
    /// Ob es etwas nach Markdown zu exportieren gibt (#42).
    let canExport: Bool
    let exportMarkdown: () -> Void
    /// Ob sich die Markierungen ins PDF schreiben lassen (#48).
    let canEmbed: Bool
    let embed: () -> Void
    /// Ob sich die letzte Einbettung zurücknehmen lässt: nur auf dem Einbett-Gerät (#48).
    let canUndoEmbedding: Bool
    let undoEmbedding: () -> Void
    /// Blättert um Zeilen der Ansicht, auch fortlaufend.
    let turnPage: (Int) -> Void
    /// Fragt nach der Nummer einer Seite.
    let askForPage: () -> Void
    /// Zeigt die Links der aktuellen Seite als Liste.
    let showLinks: () -> Void
}

/// Einträge des Menüs „Darstellung“, in der Menüleiste mit Tastenkürzeln, in der
/// Werkzeugleiste ohne (sonst wären die Kürzel doppelt belegt).
struct ViewMenuItems: View {
    let actions: ViewActions?
    let shortcuts: Bool

    var body: some View {
        modeToggle("Fortlaufend vertikal", .continuous, key: "1")
        modeToggle("Fortlaufend horizontal", .continuousHorizontal, key: "4")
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

/// Freihand in der Werkzeugleiste: Stift, Marker, Füller und die Breite der gewählten
/// Stiftart (docs/app.md, Abschnitt „Freihand“).
struct InkToolMenu: View {
    let markups: MarkupModel?
    /// Die Stiftarten zur Wahl; die Palette des iPad zeigt den Marker für sich.
    var tools: [InkTool] = InkTool.choices

    var body: some View {
        Menu {
            ForEach(tools, id: \.self) { tool in
                let (title, symbol) = MarkupMenu.label(of: tool)
                Toggle(
                    isOn: Binding(
                        get: { markups?.tool == .ink(tool) }, set: { markups?.tool = $0 ? .ink(tool) : nil })
                ) {
                    Label(title, systemImage: symbol)
                }
            }
            if let tool = markups?.tool?.inkTool, let choice = ToolChoice(.ink(tool)) {
                Divider()
                WeightMenuSection(markups: markups, choice: choice)
            }
        } label: {
            Label("Freihand", systemImage: symbol)
        }
        .help("Freihand: Stift, Marker, Füller")
        .disabled(!(markups?.canMark ?? false))
    }

    /// Symbol der gewählten Stiftart, sonst das der Freihand.
    private var symbol: String {
        if let tool = markups?.tool?.inkTool, tools.contains(tool) { return MarkupMenu.label(of: tool).1 }
        return tools == [.pen, .fountainPen] ? "pencil.tip" : "scribble"
    }
}

/// Formen in der Werkzeugleiste: Rechteck, Ellipse, Linie, Pfeil und die Breite der gewählten.
struct ShapeToolMenu: View {
    let markups: MarkupModel?

    var body: some View {
        Menu {
            ForEach(MarkupType.shapes, id: \.self) { type in
                let (title, symbol) = MarkupMenu.label(of: type)
                Button {
                    markups?.tool = .shape(type)
                } label: {
                    Label(title, systemImage: symbol)
                }
            }
            if case .shape(let type) = markups?.tool, let choice = ToolChoice(shape: type) {
                Divider()
                WeightMenuSection(markups: markups, choice: choice)
            }
        } label: {
            Label("Formen", systemImage: symbol)
        }
        .help("Formen: Rechteck, Ellipse, Linie, Pfeil")
        .disabled(!(markups?.canMark ?? false))
    }

    /// Symbol der gewählten Form, sonst das der Formen.
    private var symbol: String {
        if case .shape(let type) = markups?.tool { return MarkupMenu.label(of: type).1 }
        return "square.on.circle"
    }
}
