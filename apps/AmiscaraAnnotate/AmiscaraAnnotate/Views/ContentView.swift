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
            DocumentCanvas(document: document) { page in
                model.currentPage = page
            }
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

    /// „Seite x von N“, nil ohne Dokument.
    private var pageLabel: String? {
        guard model.pageCount > 0 else { return nil }
        return String(localized: "Seite \(model.currentPage + 1) von \(model.pageCount)")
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
