// Leiste mit Modus, Öffnen, Speichern, Laden, Rückbau und Bildzähler über der
// Zeichenfläche des Modus.
import PencilKit
import SwiftUI
import UniformTypeIdentifiers

/// Zustand der Versuchs-App; beide Zeichenflächen leben so lange wie die App.
@MainActor
@Observable
final class SpikeModel {
    var mode: SpikeMode = .tiles
    var message: String?
    private(set) var fileName: String?
    let monitor = FrameMonitor()
    @ObservationIgnored let pageView: PageCanvasView
    @ObservationIgnored let plainView: PlainCanvasView
    @ObservationIgnored private var document: CoreDocument?

    init() {
        pageView = PageCanvasView(monitor: monitor)
        plainView = PlainCanvasView(monitor: monitor)
    }

    var hasDocument: Bool { fileName != nil }

    /// Kopiert das PDF nach tmp, damit PDFium ohne Security-Scoped-Zugriff liest.
    func open(_ url: URL) async {
        let session: CoreSession
        switch CoreSession.shared {
        case .success(let value): session = value
        case .failure(let error):
            message = "PDF-Engine nicht verfügbar: \(error)"
            return
        }
        let copy = FileManager.default.temporaryDirectory
            .appending(path: UUID().uuidString).appendingPathExtension("pdf")
        let accessing = url.startAccessingSecurityScopedResource()
        defer { if accessing { url.stopAccessingSecurityScopedResource() } }
        do {
            try FileManager.default.copyItem(at: url, to: copy)
        } catch {
            message = "Kopieren gescheitert: \(error.localizedDescription)"
            return
        }
        do {
            let document = try await session.open(url: copy)
            self.document = document
            fileName = url.lastPathComponent
            pageView.setDocument(document)
            message = nil
        } catch {
            message = "Öffnen gescheitert: \(error)"
        }
    }

    func save() {
        let scale = pageView.drawingScale
        guard scale > 0 else { return }
        let pages = pageView.drawings
            .filter { !$0.value.strokes.isEmpty }
            .mapValues { StrokeCodec.encode($0, layoutScale: scale) }
        do {
            try StrokeStore.save(pages)
            let count = pages.values.map(\.count).reduce(0, +)
            message = "\(count) Striche auf \(pages.count) Seiten gespeichert."
        } catch {
            message = "Speichern gescheitert: \(error.localizedDescription)"
        }
    }

    func load(_ fidelity: Fidelity) {
        let scale = pageView.drawingScale
        guard scale > 0 else { return }
        do {
            guard let pages = try StrokeStore.load() else {
                message = "Noch nichts gespeichert."
                return
            }
            pageView.replaceDrawings(
                pages.mapValues { StrokeCodec.decode($0, layoutScale: scale, fidelity: fidelity) })
            message = "Geladen, Stufe \(fidelity.label)."
        } catch {
            message = "Laden gescheitert: \(error.localizedDescription)"
        }
    }

    func checkRebuild() {
        guard let page = pageView.currentPage, let layout = pageView.layout,
            page < layout.pageFrames.count
        else { return }
        guard let drawing = pageView.drawings[page], !drawing.strokes.isEmpty else {
            message = "Seite \(page + 1) hat keine Striche."
            return
        }
        let results = RebuildCheck.compare(
            drawing, pageSize: layout.pageFrames[page].size, layoutScale: pageView.drawingScale)
        let parts = results.map {
            "\($0.fidelity.label) \(Self.percent($0.ofPage)) der Seite, \(Self.percent($0.ofInk)) der Tinte"
        }
        message = "Seite \(page + 1): " + parts.joined(separator: " · ")
    }

    /// Zeichnung und Zähler des aktuellen Modus leeren.
    func reset() {
        switch mode {
        case .plain: plainView.clear()
        case .tiles: pageView.clearDrawings()
        }
        monitor.reset(mode)
        message = nil
    }

    private static func percent(_ value: Double) -> String {
        value.formatted(.percent.precision(.fractionLength(2)))
    }
}

struct ContentView: View {
    @State private var model = SpikeModel()
    @State private var showImporter = false

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            if let message = model.message {
                Text(message)
                    .font(.callout)
                    .monospacedDigit()
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal)
                    .padding(.bottom, 6)
            }
            Divider()
            canvas
        }
        .task {
            // Für den Simulator: PDF aus der Umgebung öffnen (SIMCTL_CHILD_SPIKE_PDF).
            if let path = ProcessInfo.processInfo.environment["SPIKE_PDF"] {
                await model.open(URL(filePath: path))
            }
        }
        .fileImporter(isPresented: $showImporter, allowedContentTypes: [.pdf]) { result in
            switch result {
            case .success(let url): Task { await model.open(url) }
            case .failure(let error): model.message = error.localizedDescription
            }
        }
    }

    private var toolbar: some View {
        HStack(spacing: 12) {
            Picker("Modus", selection: $model.mode) {
                ForEach(SpikeMode.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .frame(width: 180)
            Button("PDF öffnen") { showImporter = true }
            Button("Speichern") { model.save() }
                .disabled(!tilesReady)
            Menu("Laden") {
                ForEach(Fidelity.allCases) { fidelity in
                    Button(fidelity.label) { model.load(fidelity) }
                }
            }
            .disabled(!tilesReady)
            Button("Rückbau prüfen") { model.checkRebuild() }
                .disabled(!tilesReady)
            Spacer()
            let stats = model.monitor.stats[model.mode] ?? FrameStats()
            Text("Bilder \(stats.frames), verpasst \(stats.missed)")
                .monospacedDigit()
                .layoutPriority(1)
                .foregroundStyle(.secondary)
            Button("Zurücksetzen", role: .destructive) { model.reset() }
        }
        .lineLimit(1)
        .fixedSize(horizontal: false, vertical: true)
        .padding()
    }

    private var tilesReady: Bool { model.mode == .tiles && model.hasDocument }

    @ViewBuilder private var canvas: some View {
        switch model.mode {
        case .plain:
            HostedView(view: model.plainView)
                .ignoresSafeArea(edges: .bottom)
        case .tiles:
            if model.hasDocument {
                HostedView(view: model.pageView)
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
    }
}

/// Zeigt eine vorhandene UIKit-Ansicht, ohne sie neu anzulegen.
struct HostedView<V: UIView>: UIViewRepresentable {
    let view: V

    func makeUIView(context: Context) -> V { view }
    func updateUIView(_ uiView: V, context: Context) {}
}
