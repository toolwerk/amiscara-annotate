// Miniaturen der Seitenleiste: je Seite ein Bild der ganzen Seite, gerendert über die
// Warteschlange des Fensters mit Rang 1, also erst, wenn die Ansicht nichts mehr
// braucht (docs/app.md, Abschnitt „Seitenleiste“).
import CoreGraphics
import Observation

@MainActor
@Observable
final class ThumbnailStore: TileJobSource {
    /// Längere Kante einer Miniatur in Pixeln.
    static let longEdge: CGFloat = 256

    /// Fertige Miniaturen je Seite.
    private(set) var images: [Int: CGImage] = [:]

    /// Miniaturen, die im Speicher bleiben; die am längsten nicht gebrauchten gehen zuerst.
    @ObservationIgnored var limit = 200
    /// Seiten, deren Miniatur gescheitert ist; sie zeigen ihren Platzhalter, kein neuer
    /// Versuch bis zum nächsten Dokument oder Stil.
    @ObservationIgnored private(set) var failed: Set<Int> = []

    @ObservationIgnored private let queue: TileRenderQueue
    @ObservationIgnored private var document: (any TileRenderer)?
    @ObservationIgnored private(set) var style: TileStyle = .normal
    /// Steigt bei neuem Dokument und neuem Stil; ältere Ergebnisse werden verworfen.
    @ObservationIgnored private var generation = 0
    /// Angefragte Seiten (Zelle zu sehen), die zuletzt angefragte am Ende.
    @ObservationIgnored private var requested: [Int] = []
    /// Seiten mit Bild, die zuletzt gebrauchte am Ende.
    @ObservationIgnored private var order: [Int] = []

    init(queue: TileRenderQueue) {
        self.queue = queue
        queue.register(self, rank: 1)
    }

    /// Anderes Dokument (oder keins): alle Miniaturen und Anfragen fallen weg.
    func setDocument(_ document: (any TileRenderer)?) {
        guard document !== self.document else { return }
        self.document = document
        requested = []
        reset()
        queue.kick()
    }

    /// Anderer Stil: die Miniaturen werden neu gerendert, die Anfragen bleiben.
    func setStyle(_ style: TileStyle) {
        guard style != self.style else { return }
        self.style = style
        reset()
        queue.kick()
    }

    /// Die Zelle der Seite ist zu sehen: Miniatur rendern, falls keine da ist. Die zuletzt
    /// angefragte Seite kommt zuerst dran. `document` ist das Dokument der Zelle; gehört
    /// sie zu einem anderen als dem aktuellen, zählt die Anfrage nicht.
    func request(_ page: Int, of document: (any TileRenderer)? = nil) {
        guard let current = self.document, document.map({ $0 === current }) ?? true,
            current.pageSizes.indices.contains(page)
        else { return }
        requested.removeAll { $0 == page }
        requested.append(page)
        if images[page] != nil { touch(page) }
        queue.kick()
    }

    /// Die Zelle der Seite ist nicht mehr zu sehen; ein fertiges Bild bleibt im Speicher.
    /// Die Zelle eines alten Dokuments gibt nichts frei: SwiftUI meldet ihr Verschwinden
    /// oft erst, wenn die Zellen des neuen schon angefragt haben.
    func release(_ page: Int, of document: (any TileRenderer)? = nil) {
        guard let current = self.document, document.map({ $0 === current }) ?? true else { return }
        requested.removeAll { $0 == page }
        // Bricht den Auftrag der Seite ab, solange er im Kern noch wartet.
        queue.kick()
    }

    // MARK: TileJobSource

    func nextTileJob(excluding running: Set<TileJobID>) -> TileJob? {
        guard let document else { return nil }
        for page in requested.reversed() where images[page] == nil && !failed.contains(page) {
            guard
                let preview = TileLayout.preview(
                    page: page, pageSize: document.pageSizes[page], longEdge: Self.longEdge)
            else {
                failed.insert(page)
                continue
            }
            let job = TileJob(
                document: document, spec: preview.spec, renderScale: preview.scale,
                generation: generation, style: style, isPreview: true)
            if !running.contains(job.id) { return job }
        }
        return nil
    }

    /// Miniaturen gehen immer mit Vorrang `thumbnail` an den Kern.
    func isVisible(_ job: TileJob) -> Bool { false }

    /// Ob `deliver` das Ergebnis noch annähme und die Zelle der Seite noch zu sehen ist.
    func wants(_ job: TileJob) -> Bool {
        let page = job.spec.key.page
        guard let document, job.document === document, job.generation == generation else { return false }
        return images[page] == nil && requested.contains(page)
    }

    func deliver(_ result: Result<CGImage, CoreError>, for job: TileJob) {
        let page = job.spec.key.page
        guard let document, job.document === document, job.generation == generation,
            images[page] == nil
        else { return }
        switch result {
        case .success(let image):
            images[page] = image
            touch(page)
            evict()
        case .failure(let error):
            failed.insert(page)
            TileRenderQueue.logger.error(
                "Miniatur der Seite \(page) gescheitert: \(String(describing: error), privacy: .public)"
            )
        }
    }

    // MARK: Hilfen

    private func reset() {
        generation += 1
        images = [:]
        order = []
        failed = []
    }

    private func touch(_ page: Int) {
        order.removeAll { $0 == page }
        order.append(page)
    }

    /// Über der Grenze gehen die ältesten Bilder, die gerade keine Zelle zeigt.
    private func evict() {
        guard order.count > limit else { return }
        let shown = Set(requested)
        var excess = order.count - limit
        order.removeAll { page in
            guard excess > 0, !shown.contains(page) else { return false }
            excess -= 1
            images[page] = nil
            return true
        }
    }
}
