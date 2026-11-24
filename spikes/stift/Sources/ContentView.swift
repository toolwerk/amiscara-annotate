// Leiste mit Bildzähler über der reinen Zeichenfläche: der Vergleich für die Latenz der
// Freihand in der App (docs/spikes/stift.md).
import PencilKit
import SwiftUI

/// Zustand der Versuchs-App; die Zeichenfläche lebt so lange wie die App.
@MainActor
@Observable
final class SpikeModel {
    let monitor = FrameMonitor()
    @ObservationIgnored let plainView: PlainCanvasView

    init() {
        plainView = PlainCanvasView(monitor: monitor)
    }

    /// Zeichnung und Zähler leeren.
    func reset() {
        plainView.clear()
        monitor.reset()
    }
}

struct ContentView: View {
    @State private var model = SpikeModel()

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Text("Rein")
                    .font(.headline)
                Spacer()
                let stats = model.monitor.stats
                Text("Bilder \(stats.frames), verpasst \(stats.missed)")
                    .monospacedDigit()
                    .layoutPriority(1)
                    .foregroundStyle(.secondary)
                Button("Zurücksetzen", role: .destructive) { model.reset() }
            }
            .lineLimit(1)
            .fixedSize(horizontal: false, vertical: true)
            .padding()
            Divider()
            HostedView(view: model.plainView)
                .ignoresSafeArea(edges: .bottom)
        }
    }
}

/// Zeigt eine vorhandene UIKit-Ansicht, ohne sie neu anzulegen.
struct HostedView<V: UIView>: UIViewRepresentable {
    let view: V

    func makeUIView(context: Context) -> V { view }
    func updateUIView(_ uiView: V, context: Context) {}
}
