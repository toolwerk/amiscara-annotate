import SwiftUI
import UniformTypeIdentifiers

/// Ein Fenster: leer mit „PDF öffnen“ oder das Dokument als Kachelansicht.
struct ContentView: View {
    @State private var model = DocumentModel()
    @State private var showImporter = false

    var body: some View {
        NavigationStack { window }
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
            .focusedSceneValue(
                \.openPDF, model.sessionError == nil ? OpenPDFAction { showImporter = true } : nil
            )
            .focusedSceneValue(\.viewCommands, viewActions)
            .onDisappear { model.close() }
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
                document: document, settings: model.settings,
                onViewChange: { page, zoom in model.viewChanged(page: page, zoom: zoom) },
                onUserZoom: { zoom in model.userZoomed(zoom) }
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

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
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
