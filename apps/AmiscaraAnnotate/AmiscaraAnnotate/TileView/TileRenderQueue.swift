// Warteschlange der Kacheln: ein Aufruf des Kerns zur Zeit, immer die erste noch
// gewünschte Kachel. Was beim Blättern aus dem Bild läuft, wird gar nicht erst
// gerendert. Eine Warteschlange je Fenster: Ansicht (Rang 0) und Miniaturen der
// Seitenleiste (Rang 1) teilen sie. Den Render-Worker des Kerns mit echtem Abbruch
// schließt #113 an.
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

    /// Eine Quelle mit Rang, schwach gehalten: eine freigegebene Quelle fällt heraus.
    private struct Entry {
        weak var source: (any TileJobSource)?
        let rank: Int
    }

    /// Quellen nach Rang, bei gleichem Rang in der Reihenfolge der Anmeldung.
    private var sources: [Entry] = []
    private var running = false

    /// Ob gerade eine Abarbeitung läuft.
    var isRunning: Bool { running }

    init() {}

    /// Meldet eine Quelle an. Die Warteschlange fragt Quellen mit kleinerem Rang zuerst:
    /// eine Quelle kommt erst dran, wenn alle davor nichts mehr wollen.
    func register(_ source: any TileJobSource, rank: Int) {
        sources.removeAll { $0.source == nil || $0.source === source }
        let position = sources.firstIndex { $0.rank > rank } ?? sources.endIndex
        sources.insert(Entry(source: source, rank: rank), at: position)
    }

    /// Nächster Auftrag: die erste Quelle nach Rang, die einen hat, mit ihrem Eintrag;
    /// der hält die Quelle während des Renderns nur schwach.
    private func nextJob() -> (job: TileJob, entry: Entry)? {
        for entry in sources {
            if let job = entry.source?.nextTileJob() { return (job, entry) }
        }
        return nil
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
        while let next = nextJob() {
            let (job, entry) = next
            let result: Result<CGImage, CoreError>
            do {
                result = .success(
                    try await job.document.renderTile(
                        page: job.spec.key.page, rect: job.spec.pixels,
                        scale: Double(job.renderScale), style: job.style))
            } catch {
                result = .failure(error)
            }
            // Ergebnis an die Quelle des Auftrags, solange es sie noch gibt.
            entry.source?.deliver(result, for: job)
        }
        running = false
    }
}
