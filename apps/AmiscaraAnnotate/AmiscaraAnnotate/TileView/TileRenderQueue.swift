// Warteschlange der Kacheln: ein Aufruf des Kerns zur Zeit, immer die erste noch
// gewünschte Kachel. Was beim Blättern aus dem Bild läuft, wird gar nicht erst
// gerendert. Den Render-Worker des Kerns mit echtem Abbruch schließt #113 an.
import CoreGraphics
import os

/// Rendert Kacheln eines Dokuments; in der App `CoreDocument`, in den Tests eine Attrappe.
/// `DocumentOpener` liefert es.
protocol TileRenderer: AnyObject, Sendable {
    /// Größe jeder Seite in Punkten, Index ab 0.
    var pageSizes: [CGSize] { get }
    /// Rendert eine Kachel außerhalb des Main Actors, eingefärbt in `style`. `rect` in
    /// Pixeln der mit `scale` (Pixel je Punkt) skalierten Seite.
    func renderTile(page: Int, rect: TilePixelRect, scale: Double, style: TileStyle)
        async throws(CoreError) -> CGImage
}

/// Eine Kachel oder Vorschau, die gerendert werden soll.
struct TileJob: Sendable {
    let document: any TileRenderer
    let spec: TileSpec
    let renderScale: CGFloat
    let generation: Int
    let style: TileStyle
    /// Vorschau der ganzen Seite statt einer Kachel; gilt über Generationen hinweg.
    let isPreview: Bool
}

/// Liefert der Warteschlange die nächste Kachel und nimmt das Ergebnis an.
@MainActor
protocol TileJobSource: AnyObject {
    /// Erste noch gewünschte Vorschau oder Kachel ohne Bild, nil wenn nichts zu tun ist.
    func nextTileJob() -> TileJob?
    /// Ergebnis einer Kachel; die Quelle prüft Generation und Wunsch selbst.
    func deliver(_ result: Result<CGImage, CoreError>, for job: TileJob)
}

@MainActor
final class TileRenderQueue {
    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "tiles")

    private weak var source: (any TileJobSource)?
    private var running = false

    /// Ob gerade eine Abarbeitung läuft.
    var isRunning: Bool { running }

    init(source: any TileJobSource) {
        self.source = source
    }

    /// Startet die Abarbeitung, falls sie nicht schon läuft.
    func kick() {
        guard !running else { return }
        running = true
        Task { await run() }
    }

    private func run() async {
        // Die Wahl der nächsten Kachel und das Ende laufen auf dem Main Actor ohne
        // Unterbrechung, ein kick() dazwischen geht also nicht verloren.
        while let job = source?.nextTileJob() {
            let result: Result<CGImage, CoreError>
            do {
                result = .success(
                    try await job.document.renderTile(
                        page: job.spec.key.page, rect: job.spec.pixels,
                        scale: Double(job.renderScale), style: job.style))
            } catch {
                result = .failure(error)
            }
            source?.deliver(result, for: job)
        }
        running = false
    }
}
