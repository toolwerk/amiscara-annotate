// Ebenen der Kachelansicht: je Seite ein weißer CALayer, darin je Kachel eine
// Unterebene mit dem Bild aus dem Kern (docs/app.md).
import QuartzCore

@MainActor
final class TiledDocumentLayer: TileJobSource {
    /// Wurzel aller Seiten, Ursprung oben links, so groß wie das Dokument.
    let root = CALayer()

    /// Verzögerung, nach der eine geänderte Breite neu gerendert wird.
    var rescaleDelay: Duration = .milliseconds(300)

    private var document: (any TileRenderer)?
    /// Steigt bei neuem Dokument, neuer Render-Skala oder neuer Bildschirmskala;
    /// Kacheln einer alten Generation werden verworfen.
    private(set) var generation = 0
    /// Rahmen der Seiten, wie gerade angezeigt.
    private(set) var layout: TileLayout?
    /// Layout, in dessen Skala die vorhandenen Kacheln gerendert sind.
    private var tileLayout: TileLayout?
    private var visible: CGRect = .zero
    private var pages: [Int: PageLayer] = [:]
    private var tiles: [TileKey: CALayer] = [:]
    private var wanted: [TileSpec] = []
    private var wantedKeys: Set<TileKey> = []
    /// Kacheln, die in dieser Generation gescheitert sind; kein neuer Versuch.
    private var failed: Set<TileKey> = []
    private var rescaleTask: Task<Void, Never>?
    private lazy var queue = TileRenderQueue(source: self)

    init() {
        root.actions = Self.noAnimations
    }

    /// Zeigt ein anderes Dokument (oder keins) und verwirft alle Ebenen.
    func setDocument(_ document: (any TileRenderer)?) {
        self.document = document
        layout = nil
        tileLayout = nil
        rescaleTask?.cancel()
        generation += 1
        withoutAnimation {
            for page in pages.values { page.layer.removeFromSuperlayer() }
        }
        pages = [:]
        tiles = [:]
        wanted = []
        wantedKeys = []
        failed = []
    }

    /// Neue Breite, Bildschirmskala oder sichtbarer Ausschnitt; gibt das Layout zurück.
    @discardableResult
    func update(width: CGFloat, displayScale: CGFloat, visible: CGRect) -> TileLayout? {
        guard let document else { return nil }
        self.visible = visible
        if layout?.width != width || layout?.displayScale != displayScale {
            let next = TileLayout(pageSizes: document.pageSizes, width: width, displayScale: displayScale)
            layout = next
            if let tileLayout, tileLayout.displayScale == displayScale, !tiles.isEmpty {
                if next.tilesMatch(tileLayout) {
                    // Zurück auf die Skala der Kacheln: geplantes Neurendern entfällt.
                    rescaleTask?.cancel()
                    rescaleTask = nil
                    self.tileLayout = next
                } else {
                    // Breite geändert: alte Kacheln skaliert zeigen, neu erst nach einer Pause.
                    scheduleRescale()
                }
            } else {
                commit(next)
            }
        }
        apply()
        return layout
    }

    private func scheduleRescale() {
        rescaleTask?.cancel()
        rescaleTask = Task { [weak self] in
            guard let delay = self?.rescaleDelay else { return }
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self, let layout = self.layout else { return }
            self.commit(layout)
            self.apply()
        }
    }

    /// Neue Generation: alle Kacheln weg, ab jetzt wird in der Skala von `layout` gerendert.
    private func commit(_ layout: TileLayout) {
        rescaleTask?.cancel()
        rescaleTask = nil
        generation += 1
        tileLayout = layout
        failed = []
        withoutAnimation {
            for tile in tiles.values { tile.removeFromSuperlayer() }
        }
        tiles = [:]
    }

    /// Bringt Seiten- und Kachelebenen auf den Stand von Layout und Ausschnitt.
    private func apply() {
        guard let layout, let tileLayout else { return }
        let area = visible.insetBy(dx: 0, dy: -visible.height / 2)
        let shown = Set(layout.pages(in: area))
        let pending = !layout.tilesMatch(tileLayout)
        let factor = tileLayout.layoutScale > 0 ? layout.layoutScale / tileLayout.layoutScale : 1

        if pending {
            // Bis zum neuen Rendern nichts anfordern und keine Kachel wegwerfen.
            wanted = []
            wantedKeys = []
        } else {
            wanted = layout.wantedTiles(visible: visible)
            wantedKeys = Set(wanted.map(\.key))
        }

        withoutAnimation {
            root.frame = CGRect(x: 0, y: 0, width: layout.width, height: layout.contentHeight)
            for (index, page) in pages where !shown.contains(index) {
                page.layer.removeFromSuperlayer()
                pages[index] = nil
                for key in page.tileKeys { tiles[key] = nil }
            }
            for index in shown {
                let page = pages[index] ?? makePage(index)
                page.layer.frame = layout.pageFrames[index]
                page.tiles.setAffineTransform(CGAffineTransform(scaleX: factor, y: factor))
            }
            if !pending {
                for (key, tile) in tiles where !wantedKeys.contains(key) {
                    tile.removeFromSuperlayer()
                    tiles[key] = nil
                    pages[key.page]?.tileKeys.remove(key)
                }
            }
        }
        if !pending { queue.kick() }
    }

    // MARK: Stand für Tests

    /// Kacheln mit Bild.
    var renderedTiles: Set<TileKey> { Set(tiles.keys) }
    /// Ob ein Neurendern nach geänderter Breite aussteht.
    var isRescalePending: Bool {
        guard let layout, let tileLayout else { return false }
        return !layout.tilesMatch(tileLayout)
    }
    /// Skalierung der vorhandenen Kacheln einer Seite, nil ohne Seitenebene.
    func tileScale(page: Int) -> CGFloat? {
        pages[page].map { $0.tiles.affineTransform().a }
    }
    /// Ob die Warteschlange gerade rendert.
    var isRendering: Bool { queue.isRunning }

    private func makePage(_ index: Int) -> PageLayer {
        let page = PageLayer()
        root.addSublayer(page.layer)
        pages[index] = page
        return page
    }

    // MARK: TileJobSource

    func nextTileJob() -> TileJob? {
        guard let document, let tileLayout else { return nil }
        guard let spec = wanted.first(where: { tiles[$0.key] == nil && !failed.contains($0.key) })
        else { return nil }
        return TileJob(
            document: document, spec: spec, renderScale: tileLayout.renderScale, generation: generation)
    }

    func deliver(_ result: Result<CGImage, CoreError>, for job: TileJob) {
        let key = job.spec.key
        guard job.generation == generation, wantedKeys.contains(key), tiles[key] == nil,
            let page = pages[key.page], let tileLayout
        else { return }
        switch result {
        case .success(let image):
            let tile = CALayer()
            tile.actions = Self.noAnimations
            withoutAnimation {
                tile.frame = job.spec.frame
                tile.contentsScale = tileLayout.displayScale
                tile.contents = image
                page.tiles.addSublayer(tile)
            }
            tiles[key] = tile
            page.tileKeys.insert(key)
        case .failure(let error):
            failed.insert(key)
            TileRenderQueue.logger.error(
                "Kachel \(key.page)/\(key.column)/\(key.row) gescheitert: \(String(describing: error), privacy: .public)"
            )
        }
    }

    // MARK: Hilfen

    /// Keine impliziten Animationen für Rahmen, Inhalt und Ebenenwechsel.
    static let noAnimations: [String: any CAAction] = [
        "bounds": NSNull(), "position": NSNull(), "frame": NSNull(), "contents": NSNull(),
        "transform": NSNull(), "sublayers": NSNull(), "onOrderIn": NSNull(),
        "onOrderOut": NSNull(), "hidden": NSNull(),
    ]

    private func withoutAnimation(_ body: () -> Void) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        body()
        CATransaction.commit()
    }
}

/// Eine weiße Seite mit einer Ebene für die Kacheln, deren Ursprung oben links
/// liegt, damit die Skalierung beim Ändern der Breite dort ansetzt.
@MainActor
private final class PageLayer {
    let layer = CALayer()
    let tiles = CALayer()
    var tileKeys: Set<TileKey> = []

    init() {
        layer.backgroundColor = CGColor(gray: 1, alpha: 1)
        layer.masksToBounds = true
        layer.actions = TiledDocumentLayer.noAnimations
        tiles.anchorPoint = .zero
        tiles.position = .zero
        tiles.actions = TiledDocumentLayer.noAnimations
        layer.addSublayer(tiles)
    }
}
