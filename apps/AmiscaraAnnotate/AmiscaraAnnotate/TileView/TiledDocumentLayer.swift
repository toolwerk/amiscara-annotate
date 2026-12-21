// Ebenen der Kachelansicht: je Seite ein CALayer in der Farbe des Papiers, darin von unten nach oben
// die Vorschau, die Kacheln der vorigen Skala, die aktuellen Kacheln, die Markierungen, die
// Markierung eines Treffers und der laufende Strich der Freihand auf dem Mac (docs/app.md).
import QuartzCore

/// Markierte Stelle einer Seite, etwa ein Treffer der Suche: Rechtecke in Punkten der
/// angezeigten Seite, oben links 0.
struct PageHighlight: Equatable, Sendable {
    let page: Int
    let rects: [CGRect]

    /// Farbe der Markierung, in der Ansicht und in der Vorschau der Suche.
    static let color = CGColor(srgbRed: 1, green: 0.58, blue: 0, alpha: 1)
    /// Deckkraft der Markierung.
    static let opacity: Float = 0.35
}

@MainActor
final class TiledDocumentLayer: TileJobSource {
    /// Wurzel aller Seiten, Ursprung oben links, so groß wie das Dokument in PDF-Punkten.
    let root = CALayer()

    /// Verzögerung, nach der ein geänderter Zoom scharf neu gerendert wird.
    var rescaleDelay: Duration = .milliseconds(300)
    /// Vorschauen, die im Speicher bleiben (je höchstens 512 Pixel lang).
    static let previewLimit = 40

    private var document: (any TileRenderer)?
    /// Farben der Seiten; bleibt beim Wechsel des Dokuments.
    private(set) var style: TileStyle = .normal
    /// Markierte Stelle, über den Kacheln ihrer Seite; geht mit dem Dokument.
    private(set) var highlight: PageHighlight?
    /// Markierungen je Seite, über den Kacheln und unter `highlight`; gehen mit dem Dokument.
    private(set) var markups: [Int: [MarkupItem]] = [:]
    /// Auswahl im Text, mit den Markierungen ihrer Seite gezeichnet.
    private(set) var selection: TextSelection?
    /// Ausgewählte Form mit Rahmen und Anfassern.
    private(set) var selectedShape: ShapeSelectionMark?
    /// Steigt bei neuem Dokument, bei jedem Wechsel der Render-Skala und des Stils;
    /// Kacheln einer alten Generation werden verworfen.
    private(set) var generation = 0
    /// Steigt bei neuem Dokument und bei jedem neuen Rendern (`renderAgain`), nicht beim
    /// Zoom: Eine Vorschau gilt über die Skalen hinweg, eine von vor dem neuen Rendern
    /// (etwa vor dem Ausblenden der Annotationen des PDFs) nicht mehr.
    private var previewGeneration = 0
    /// Rahmen der Seiten, wie gerade angezeigt.
    private(set) var layout: TileLayout?
    /// Pixel je Punkt der vorhandenen Kacheln; 0 vor der ersten Kachel.
    private(set) var tileScale: CGFloat = 0
    /// Render-Skala, die Zoom und Bildschirm verlangen.
    private var targetScale: CGFloat = 0
    private var displayScale: CGFloat = 0
    private var visible: CGRect = .zero
    private var prefetch: [Int] = []
    private var liveZoom = false
    private var pages: [Int: PageLayer] = [:]
    private var tiles: [TileKey: CALayer] = [:]
    private var wanted: [Wish] = []
    private var wantedKeys: Set<TileKey> = []
    /// Kacheln und Vorschauen, die gerade zu sehen sind; sie gehen mit Vorrang `visible`
    /// an den Kern, Vorlauf und Nachbarzeilen mit niedrigerem.
    private var visibleKeys: Set<TileKey> = []
    private var visiblePreviews: Set<Int> = []
    private var wantedByPage: [Int: Set<TileKey>] = [:]
    /// Kacheln, die in dieser Generation gescheitert sind; kein neuer Versuch.
    private var failed: Set<TileKey> = []
    /// Vorschauen je Seite, die zuletzt gebrauchten am Ende von `previewOrder`.
    private var previews: [Int: CGImage] = [:]
    private var previewOrder: [Int] = []
    /// Seiten, deren Vorschau gescheitert ist; sie zeigen ihr Papier, kein neuer Versuch
    /// bis zum nächsten Stil.
    private var failedPreviews: Set<Int> = []
    private var rescaleTask: Task<Void, Never>?
    /// Skala, auf die `rescaleTask` wartet; Scrollen allein startet die Pause nicht neu.
    private var scheduledScale: CGFloat?
    private let queue: TileRenderQueue
    /// Bilder der Freihand in der Skala der Kacheln.
    let inkImages: InkImageCache
    /// Ein Strich, der gerade fertig ist: sobald die Markierungen seiner Seite sich danach
    /// ändern (er steht in der Ebene oder ist gescheitert), läuft `then`.
    private var inkWaits: [Int: (markups: [MarkupItem], then: () -> Void)] = [:]

    /// Die erste sichtbare Seite eines neuen Dokuments ist scharf: alle ihre sichtbaren
    /// Kacheln sind in der Skala des Zooms da (#52, docs/messwerte.md). Einmal je Dokument.
    var onFirstPageSharp: () -> Void = {}
    private var awaitingSharp = false
    /// Bilder beim Blättern seit dem letzten Bericht: jede Bewegung des Ausschnitts nach
    /// `onFirstPageSharp` zählt,
    /// `emptyFrames` die, in denen eine sichtbare Seite weder Kachel noch Vorschau zeigt.
    private(set) var scrollFrames = 0
    private(set) var emptyFrames = 0

    /// Ein Eintrag der Warteschlange: Vorschau einer Seite oder eine Kachel.
    private enum Wish {
        case preview(Int)
        case tile(TileSpec)
    }

    /// `queue` ist die Warteschlange des Fensters (Rang 0, vor den Miniaturen); ohne
    /// legt die Ebene eine eigene an (Tests, Stift-Spike).
    init(queue: TileRenderQueue? = nil, inkImages: InkImageCache? = nil) {
        self.queue = queue ?? TileRenderQueue()
        self.inkImages = inkImages ?? InkImageCache()
        root.actions = Self.noAnimations
        self.queue.register(self, rank: 0)
        self.inkImages.onReady = { [weak self] page in self?.inkImageReady(page: page) }
    }

    /// Seiten, deren Bilder der Freihand fertig sind; gezeichnet einmal je Durchlauf, nicht
    /// je Bild, damit eine Seite mit vielen Strichen ihre Ebene nicht vielfach neu aufbaut.
    private var readyInkPages: Set<Int> = []

    private func inkImageReady(page: Int) {
        let first = readyInkPages.isEmpty
        readyInkPages.insert(page)
        guard first else { return }
        Task { [weak self] in
            guard let self else { return }
            let ready = self.readyInkPages
            self.readyInkPages = []
            self.withoutAnimation {
                for index in ready.sorted() {
                    if let layer = self.pages[index] { self.drawMarkups(on: layer, index: index) }
                }
            }
            self.inkRedraws += 1
        }
    }

    /// Wie oft fertige Bilder der Freihand die Ebenen neu gezeichnet haben, für Tests.
    private(set) var inkRedraws = 0

    /// Pausiert die Warteschlange des Fensters während eines Strichs der Freihand.
    func pauseRendering() { queue.pause() }

    /// Beendet die Pause von `pauseRendering()`.
    func resumeRendering() { queue.resume() }

    /// Ob die Warteschlange pausiert.
    var isRenderingPaused: Bool { queue.isPaused }

    /// Zeigt ein anderes Dokument (oder keins) und verwirft alle Ebenen und Vorschauen.
    func setDocument(_ document: (any TileRenderer)?) {
        reportScrolling()
        self.document = document
        awaitingSharp = document != nil
        layout = nil
        tileScale = 0
        targetScale = 0
        rescaleTask?.cancel()
        rescaleTask = nil
        scheduledScale = nil
        generation += 1
        previewGeneration += 1
        withoutAnimation {
            for page in pages.values { page.layer.removeFromSuperlayer() }
        }
        pages = [:]
        tiles = [:]
        wanted = []
        wantedKeys = []
        visibleKeys = []
        visiblePreviews = []
        wantedByPage = [:]
        failed = []
        previews = [:]
        previewOrder = []
        failedPreviews = []
        prefetch = []
        highlight = nil
        markups = [:]
        selection = nil
        selectedShape = nil
        inkImages.removeAll()
        for wait in inkWaits.values { wait.then() }
        inkWaits = [:]
        // Aufträge des vorigen Dokuments brechen ab.
        queue.kick()
    }

    /// Zeigt `markups` und die Auswahl `selection` über den Kacheln ihrer Seiten, ohne
    /// Animation. Sie überstehen neue Skalen und Stile und hängen an einer Seite, sobald
    /// deren Ebene entsteht.
    func setMarkups(_ markups: [MarkupItem], selection: TextSelection?, selected: ShapeSelectionMark? = nil) {
        let grouped = Dictionary(grouping: markups, by: \.page)
        guard grouped != self.markups || selection != self.selection || selected != selectedShape else { return }
        var changed = Set(grouped.keys).union(self.markups.keys).filter { grouped[$0] != self.markups[$0] }
        if selection != self.selection {
            changed.formUnion([selection?.page, self.selection?.page].compactMap { $0 })
        }
        if selected != selectedShape {
            let page = { (mark: ShapeSelectionMark?) -> Int? in
                guard let mark else { return nil }
                return markups.first { $0.id == mark.id }?.page ?? self.markups.values.joined().first { $0.id == mark.id }?.page
            }
            changed.formUnion([page(selected), page(selectedShape)].compactMap { $0 })
        }
        // Ein neuer Strich der Freihand (ein Entwurf des Modells) wird sofort gezeichnet, nicht
        // erst im Hintergrund; gespeicherte Striche eines neu geöffneten Dokuments nicht, damit
        // das Öffnen nicht wartet.
        let known = Set(self.markups.values.joined().map(\.id))
        let fresh = Set(
            markups.filter { $0.ink != nil && $0.id.hasPrefix(MarkupItem.inkDraftPrefix) && !known.contains($0.id) }
                .map(\.id))
        self.markups = grouped
        self.selection = selection
        selectedShape = selected
        withoutAnimation {
            for (index, page) in pages where changed.contains(index) {
                drawMarkups(on: page, index: index, now: fresh)
            }
        }
        for index in changed {
            guard let wait = inkWaits[index], wait.markups != (grouped[index] ?? []) else { continue }
            inkWaits[index] = nil
            wait.then()
        }
        trimInkImages()
    }

    /// Pixel je Punkt der Bilder der Freihand: die der Kacheln, vor der ersten Kachel die
    /// des Bildschirms.
    private var inkScale: CGFloat { tileScale > 0 ? tileScale : max(displayScale, 2) }

    private func drawMarkups(on page: PageLayer, index: Int, now: Set<String> = []) {
        let rects = selection?.page == index ? selection?.rects ?? [] : []
        let images = inkImages
        let scale = inkScale
        page.setMarkups(
            MarkupLayer.layer(
                markups: markups[index] ?? [], selection: rects, isCaret: selection?.isEmpty == true, size: page.layer.bounds.size, selected: selectedShape,
                inkImage: { images.image(for: $0, scale: scale, now: now.contains($0.id)) }))
    }

    /// Bilder der Freihand von Seiten ohne Ebene gehen, wenn es zu viele werden.
    private func trimInkImages() {
        let shown = Set(pages.keys.flatMap { markups[$0] ?? [] }.filter { $0.ink != nil }.map(\.id))
        inkImages.trim(keeping: shown)
    }

    /// Ein Strich auf der Seite `page` ist fertig: `then` läuft, sobald sich die Markierungen
    /// der Seite danach ändern (der neue Strich steht in der Ebene) oder das Dokument wechselt.
    func awaitInk(page: Int, then: @escaping () -> Void) {
        inkWaits[page]?.then()
        inkWaits[page] = (markups[page] ?? [], then)
    }

    /// Der laufende Strich der Freihand als Bild über allen Ebenen der Seite `page`; nil
    /// entfernt ihn.
    func setLiveInk(_ image: InkImage?, page: Int) {
        withoutAnimation {
            for (index, layer) in pages where index != page { layer.setLive(nil) }
            pages[page]?.setLive(image)
        }
    }

    /// Ob die Seite einen laufenden Strich zeigt.
    func showsLiveInk(page: Int) -> Bool { pages[page]?.hasLive ?? false }

    /// Markiert Rechtecke einer Seite über ihren Kacheln, ohne Animation; `nil` entfernt
    /// die Markierung. Sie übersteht neue Skalen und Stile und hängt an der Seite, sobald
    /// deren Ebene entsteht.
    func setHighlight(_ highlight: PageHighlight?) {
        guard highlight != self.highlight else { return }
        self.highlight = highlight
        withoutAnimation {
            for (index, page) in pages { page.setHighlight(highlight?.page == index ? highlight?.rects : nil) }
        }
    }

    /// Neues Layout, neuer Zoom (Bildschirmpunkte je PDF-Punkt) oder neuer Ausschnitt
    /// (`visible` in Punkten des Dokuments). `prefetch` sind Seiten außerhalb des
    /// Layouts, die beim Blättern als Nächstes kommen. Während `liveZoom` (Geste läuft)
    /// werden bei neuer Skala keine Kacheln angefordert.
    func update(
        layout: TileLayout, displayScale: CGFloat, zoom: CGFloat, visible: CGRect,
        prefetch: [Int] = [], liveZoom: Bool = false
    ) {
        guard document != nil else { return }
        let moved = self.layout != nil && visible.origin != self.visible.origin
        self.layout = layout
        self.visible = visible
        self.prefetch = prefetch
        self.liveZoom = liveZoom
        let target = TileLayout.renderScale(zoom: zoom, displayScale: displayScale)
        let screenChanged = displayScale != self.displayScale
        self.displayScale = displayScale
        targetScale = target
        if target == tileScale {
            // Zurück auf die Skala der Kacheln: geplantes Neurendern entfällt.
            rescaleTask?.cancel()
            rescaleTask = nil
            scheduledScale = nil
        } else if tileScale == 0 || screenChanged {
            commit(target)
        } else if liveZoom {
            // Während der Geste nur vergrößert zeigen, scharf erst nach dem Loslassen.
            rescaleTask?.cancel()
            rescaleTask = nil
            scheduledScale = nil
        } else if scheduledScale != target {
            scheduleRescale()
        }
        apply()
        // Gezählt wird erst ab „erste Seite scharf“: Das Öffnen misst seine eigene Zeit.
        if moved, !awaitingSharp { countFrame() }
    }

    /// Die Zoom-Geste ist zu Ende: sofort in der neuen Skala rendern.
    func zoomSettled() {
        liveZoom = false
        guard targetScale != tileScale, targetScale > 0 else { return }
        commit(targetScale)
        apply()
    }

    private func scheduleRescale() {
        rescaleTask?.cancel()
        scheduledScale = targetScale
        rescaleTask = Task { [weak self] in
            guard let delay = self?.rescaleDelay else { return }
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self else { return }
            self.scheduledScale = nil
            guard !self.liveZoom, self.targetScale != self.tileScale else { return }
            self.commit(self.targetScale)
            self.apply()
        }
    }

    /// Anderer Stil: alles wird neu gerendert, ohne das Dokument neu zu öffnen. Bis die
    /// neuen Kacheln eine Seite abdecken, bleiben die alten als Ebene der vorigen Skala
    /// stehen und die alte Vorschau an der Seite, es blitzt also nichts leer auf.
    func setStyle(_ style: TileStyle) {
        guard style != self.style else { return }
        self.style = style
        renderAgain()
    }

    /// Rendert alles neu wie bei einem anderen Stil, etwa wenn die Engine Annotationen des
    /// PDFs ausgeblendet hat; die alten Kacheln bleiben stehen, bis die neuen sie abdecken.
    func renderAgain() {
        generation += 1
        failed = []
        previews = [:]
        previewOrder = []
        failedPreviews = []
        withoutAnimation {
            for page in pages.values {
                page.retireTiles(next: tileScale)
                page.previewIsCurrent = false
                page.layer.backgroundColor = style.pageColor
            }
        }
        previewGeneration += 1
        tiles = [:]
        apply()
    }

    /// Neue Generation in `scale`: die Kacheln jeder Seite wandern in deren Ebene der
    /// vorigen Skala und bleiben dort, bis die neuen sie abdecken.
    private func commit(_ scale: CGFloat) {
        rescaleTask?.cancel()
        rescaleTask = nil
        scheduledScale = nil
        generation += 1
        tileScale = scale
        failed = []
        withoutAnimation {
            for page in pages.values { page.retireTiles(next: scale) }
            // Die Freihand entsteht in der neuen Skala neu; bis dahin bleibt ihr altes Bild.
            for (index, page) in pages where markups[index]?.contains(where: { $0.ink != nil }) == true {
                drawMarkups(on: page, index: index)
            }
        }
        tiles = [:]
    }

    /// Bringt Seiten, Vorschauen und Kacheln auf den Stand von Layout und Ausschnitt.
    private func apply() {
        guard let layout, let document else { return }
        let pending = targetScale != tileScale
        let sizes = document.pageSizes
        let ordered = layout.spreads.flatMap { $0 }
        let visiblePages = layout.pages(in: visible)
        // Vorschauen eine Fensterhöhe (horizontal eine Fensterbreite) voraus, mindestens
        // zwei Seiten je Richtung.
        var lookahead = layout.pages(in: layout.ahead(of: visible, by: 1))
        if let first = lookahead.first, let last = lookahead.last,
            let low = ordered.firstIndex(of: first), let high = ordered.firstIndex(of: last)
        {
            let extended = ordered[max(0, low - 2)...min(ordered.count - 1, high + 2)]
            lookahead = Array(extended)
        }
        let outside = prefetch.filter { sizes.indices.contains($0) && layout.pageFrames[$0] == nil }
        let keep = Set(lookahead).union(outside)

        var wishes: [Wish] = []
        wishes += visiblePages.filter(needsPreview).map(Wish.preview)
        var nearTiles: [TileSpec] = []
        var farTiles: [TileSpec] = []
        var outsideTiles: [TileSpec] = []
        if !pending, tileScale > 0 {
            for spec in layout.wantedTiles(visible: visible, renderScale: tileScale) {
                let origin = layout.pageFrames[spec.key.page]?.origin ?? .zero
                if spec.frame.offsetBy(dx: origin.x, dy: origin.y).intersects(visible) {
                    nearTiles.append(spec)
                } else {
                    farTiles.append(spec)
                }
            }
            // Nachbarzeilen: ein Fenster groß am oberen Rand, in der aktuellen Skala.
            let top = CGRect(origin: .zero, size: visible.size)
            for page in outside {
                outsideTiles += TileLayout.tiles(
                    page: page, pageSize: sizes[page], renderScale: tileScale, within: top)
            }
        }
        wishes += nearTiles.map(Wish.tile)
        let visibleSet = Set(visiblePages)
        visiblePreviews = visibleSet
        wishes += (lookahead.filter { !visibleSet.contains($0) } + outside)
            .filter(needsPreview).map(Wish.preview)
        wishes += farTiles.map(Wish.tile)
        wishes += outsideTiles.map(Wish.tile)

        if !pending {
            wanted = wishes
            let specs = nearTiles + farTiles + outsideTiles
            wantedKeys = Set(specs.map(\.key))
            visibleKeys = Set(nearTiles.map(\.key))
            wantedByPage = Dictionary(grouping: specs.map(\.key), by: \.page).mapValues(Set.init)
        } else {
            // Bis zum neuen Rendern keine Kachel anfordern und keine wegwerfen.
            wanted = wishes
        }

        withoutAnimation {
            root.frame = CGRect(origin: .zero, size: layout.contentSize)
            for (index, page) in pages where !keep.contains(index) {
                page.layer.removeFromSuperlayer()
                pages[index] = nil
                for key in page.tileKeys { tiles[key] = nil }
            }
            for index in keep {
                let page = pages[index] ?? makePage(index, size: sizes[index])
                if let frame = layout.pageFrames[index] {
                    if page.layer.superlayer !== root { root.addSublayer(page.layer) }
                    page.layer.frame = frame
                } else {
                    // Seite einer Nachbarzeile: vorbereitet, aber nicht eingehängt.
                    page.layer.removeFromSuperlayer()
                }
                if let image = previews[index] {
                    touchPreview(index)
                    if page.preview.contents == nil || !page.previewIsCurrent {
                        page.preview.contents = image
                        page.previewIsCurrent = true
                    }
                }
            }
            if !pending {
                for (key, tile) in tiles where !wantedKeys.contains(key) {
                    tile.removeFromSuperlayer()
                    tiles[key] = nil
                    pages[key.page]?.tileKeys.remove(key)
                }
                for index in pages.keys { dropStaleIfCovered(index) }
            }
        }
        checkFirstPageSharp()
        queue.kick()
        trimInkImages()
    }

    /// Entfernt die Kacheln der vorigen Skala, sobald alle gewünschten da (oder
    /// gescheitert) sind.
    private func dropStaleIfCovered(_ index: Int) {
        guard targetScale == tileScale, let page = pages[index], page.hasStale else { return }
        let missing = (wantedByPage[index] ?? []).subtracting(page.tileKeys)
        if missing.isSubset(of: failed) { page.dropStale() }
    }

    /// Ob die Seite noch eine Vorschau braucht: keine im Speicher, keine im aktuellen
    /// Stil an der Ebene (nach dem Verdrängen aus dem Speicher) und nicht gescheitert.
    private func needsPreview(_ index: Int) -> Bool {
        let shown = pages[index].map { $0.preview.contents != nil && $0.previewIsCurrent } ?? false
        return previews[index] == nil && !shown && !failedPreviews.contains(index)
    }

    // MARK: Vorschauen

    private func touchPreview(_ index: Int) {
        if let position = previewOrder.lastIndex(of: index) { previewOrder.remove(at: position) }
        previewOrder.append(index)
    }

    private func storePreview(_ image: CGImage, page index: Int) {
        previews[index] = image
        touchPreview(index)
        while previewOrder.count > Self.previewLimit {
            let oldest = previewOrder.removeFirst()
            previews[oldest] = nil
        }
    }

    // MARK: Stand für Tests

    /// Kacheln mit Bild in der aktuellen Skala.
    var renderedTiles: Set<TileKey> { Set(tiles.keys) }
    /// Seiten mit Vorschau im Speicher.
    var cachedPreviews: Set<Int> { Set(previews.keys) }
    /// Ob ein Neurendern nach geändertem Zoom aussteht.
    var isRescalePending: Bool { targetScale != tileScale }
    /// Ob die Seite eine Ebene mit Kacheln der vorigen Skala hat.
    func hasStaleTiles(page: Int) -> Bool { pages[page]?.hasStale ?? false }
    /// Skala der Ebene der vorigen Skala einer Seite, nil ohne.
    func staleTileScale(page: Int) -> CGFloat? { pages[page]?.staleScale }
    /// Ob die Seite ihre Vorschau zeigt.
    func showsPreview(page: Int) -> Bool { pages[page]?.preview.contents != nil }
    /// Ob die Vorschau an der Seite im aktuellen Stil gerendert ist.
    func showsCurrentPreview(page: Int) -> Bool {
        pages[page].map { $0.preview.contents != nil && $0.previewIsCurrent } ?? false
    }
    /// Grund der Seite, nil ohne Ebene.
    func pageColor(page: Int) -> CGColor? { pages[page]?.layer.backgroundColor }
    /// Ob es für die Seite eine Ebene gibt und ob sie im Dokument hängt.
    func pageState(_ page: Int) -> (exists: Bool, attached: Bool) {
        guard let layer = pages[page]?.layer else { return (false, false) }
        return (true, layer.superlayer === root)
    }
    /// Ob die Warteschlange gerade rendert.
    var isRendering: Bool { queue.isRunning }
    /// Rechtecke der Markierung an der Ebene der Seite, leer ohne.
    func highlightRects(page: Int) -> [CGRect] {
        pages[page]?.highlightRects ?? []
    }
    /// Ob die Markierung der Seite über allen Kacheln liegt.
    func highlightIsOnTop(page: Int) -> Bool {
        guard let page = pages[page], let marks = page.marks else { return false }
        return page.layer.sublayers?.last === marks
    }
    /// Ebene der Markierungen der Seite, nil ohne.
    func markupLayer(page: Int) -> CALayer? { pages[page]?.markupLayer }
    /// Ob die Markierungen der Seite über ihren Kacheln und unter der Markierung eines
    /// Treffers liegen.
    func markupsAreAboveTiles(page: Int) -> Bool {
        guard let page = pages[page], let layer = page.markupLayer, let sublayers = page.layer.sublayers,
            let at = sublayers.firstIndex(where: { $0 === layer }),
            let tiles = sublayers.firstIndex(where: { $0 === page.tiles })
        else { return false }
        let marks = page.marks.flatMap { marks in sublayers.firstIndex { $0 === marks } }
        return tiles < at && (marks.map { at < $0 } ?? true)
    }

    private func makePage(_ index: Int, size: CGSize) -> PageLayer {
        let page = PageLayer(size: size)
        page.layer.backgroundColor = style.pageColor
        page.scale = tileScale
        if let highlight, highlight.page == index { page.setHighlight(highlight.rects) }
        pages[index] = page
        if markups[index] != nil || selection?.page == index { drawMarkups(on: page, index: index) }
        return page
    }

    // MARK: TileJobSource

    func nextTileJob(excluding running: Set<TileJobID>) -> TileJob? {
        guard let document else { return nil }
        for wish in wanted {
            let job: TileJob
            switch wish {
            case .preview(let index):
                guard pages[index] != nil, needsPreview(index) else { continue }
                guard let preview = TileLayout.preview(page: index, pageSize: document.pageSizes[index])
                else {
                    failedPreviews.insert(index)
                    continue
                }
                job = TileJob(
                    document: document, spec: preview.spec, renderScale: preview.scale,
                    generation: previewGeneration, style: style, isPreview: true)
            case .tile(let spec):
                guard tileScale > 0, pages[spec.key.page] != nil, tiles[spec.key] == nil,
                    !failed.contains(spec.key)
                else { continue }
                job = TileJob(
                    document: document, spec: spec, renderScale: tileScale, generation: generation,
                    style: style, isPreview: false)
            }
            if !running.contains(job.id) { return job }
        }
        return nil
    }

    func isVisible(_ job: TileJob) -> Bool {
        job.isPreview ? visiblePreviews.contains(job.spec.key.page) : visibleKeys.contains(job.spec.key)
    }

    /// Ob `deliver` das Ergebnis noch annähme: eine Vorschau, solange die Seite sie im
    /// selben Stil noch wünscht, eine Kachel, solange Generation, Skala und Wunsch stimmen.
    func wants(_ job: TileJob) -> Bool {
        guard let document, job.document === document else { return false }
        if job.isPreview {
            let index = job.spec.key.page
            let wished = wanted.contains { wish in
                if case .preview(let page) = wish { return page == index }
                return false
            }
            return job.generation == previewGeneration && job.style == style && wished
                && needsPreview(index)
        }
        let key = job.spec.key
        return job.generation == generation && job.renderScale == tileScale && wantedKeys.contains(key)
            && tiles[key] == nil && pages[key.page] != nil
    }

    func deliver(_ result: Result<CGImage, CoreError>, for job: TileJob) {
        if job.isPreview {
            deliverPreview(result, for: job)
            return
        }
        let key = job.spec.key
        guard job.generation == generation, job.renderScale == tileScale, wantedKeys.contains(key),
            tiles[key] == nil, let page = pages[key.page]
        else { return }
        switch result {
        case .success(let image):
            let tile = CALayer()
            tile.actions = Self.noAnimations
            withoutAnimation {
                tile.frame = job.spec.frame
                tile.contentsScale = job.renderScale
                tile.contents = image
                page.tiles.addSublayer(tile)
                tiles[key] = tile
                page.tileKeys.insert(key)
                dropStaleIfCovered(key.page)
            }
        case .failure(let error):
            failed.insert(key)
            TileRenderQueue.logger.error(
                "Kachel \(key.page)/\(key.column)/\(key.row) gescheitert: \(String(describing: error), privacy: .public)"
            )
            dropStaleIfCovered(key.page)
        }
        checkFirstPageSharp()
    }

    // MARK: Messung (#52, docs/messwerte.md)

    /// Meldet `onFirstPageSharp`, sobald für die erste sichtbare Seite alle sichtbaren
    /// Kacheln in der Skala des Zooms da (oder gescheitert) sind.
    private func checkFirstPageSharp() {
        guard awaitingSharp, let layout, tileScale > 0, targetScale == tileScale,
            let first = layout.pages(in: visible).min(), let page = pages[first],
            showsAllVisibleTiles(first, page)
        else { return }
        awaitingSharp = false
        onFirstPageSharp()
    }

    /// Ein Bild beim Blättern: leer, wenn eine sichtbare Seite weder ihre Vorschau noch
    /// Kacheln der vorigen Skala noch alle sichtbaren Kacheln zeigt.
    private func countFrame() {
        guard let layout else { return }
        scrollFrames += 1
        let empty = layout.pages(in: visible).contains { index in
            guard let page = pages[index] else { return true }
            return page.preview.contents == nil && !page.hasStale && !showsAllVisibleTiles(index, page)
        }
        if empty { emptyFrames += 1 }
    }

    /// Ob die Seite alle ihre sichtbaren Kacheln in der aktuellen Skala zeigt (gescheiterte
    /// zählen als da); ohne gewünschte sichtbare Kachel, ob sie überhaupt Kacheln hat.
    private func showsAllVisibleTiles(_ index: Int, _ page: PageLayer) -> Bool {
        let shown = visibleKeys.filter { $0.page == index }
        if shown.isEmpty { return !page.tileKeys.isEmpty }
        return shown.subtracting(page.tileKeys).isSubset(of: failed)
    }

    /// Schreibt „Blättern: N von M Bildern mit leerer Kachel“ ins Protokoll, wenn seit dem
    /// letzten Bericht geblättert wurde, und beginnt neu; beim Wechsel des Dokuments und
    /// wenn die Ansicht geht.
    func reportScrolling() {
        defer {
            scrollFrames = 0
            emptyFrames = 0
        }
        guard scrollFrames > 0 else { return }
        TileRenderQueue.logger.info("Blättern: \(self.emptyFrames) von \(self.scrollFrames) Bildern mit leerer Kachel")
    }

    private func deliverPreview(_ result: Result<CGImage, CoreError>, for job: TileJob) {
        let index = job.spec.key.page
        guard let document, job.document === document, job.generation == previewGeneration,
            job.style == style, needsPreview(index)
        else { return }
        switch result {
        case .success(let image):
            storePreview(image, page: index)
            if let page = pages[index] {
                withoutAnimation {
                    page.preview.contents = image
                    page.previewIsCurrent = true
                }
            }
        case .failure(let error):
            failedPreviews.insert(index)
            // Eine Vorschau im alten Stil bleibt nicht stehen: die Seite zeigt ihr Papier.
            if let page = pages[index], !page.previewIsCurrent {
                withoutAnimation {
                    page.preview.contents = nil
                    page.previewIsCurrent = true
                }
            }
            TileRenderQueue.logger.error(
                "Vorschau der Seite \(index) gescheitert: \(String(describing: error), privacy: .public)"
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

/// Eine Seite in PDF-Punkten mit drei Ebenen übereinander: die Vorschau, die
/// Kacheln der vorigen Skala (`stale`) und die aktuellen Kacheln.
@MainActor
private final class PageLayer {
    let layer = CALayer()
    let preview = CALayer()
    private(set) var tiles = CALayer()
    private var stale: CALayer?
    var tileKeys: Set<TileKey> = []
    /// Ob `preview` im aktuellen Stil gerendert ist; nach einem Wechsel bleibt die alte
    /// Vorschau stehen, bis die neue kommt.
    var previewIsCurrent = true
    /// Skala der aktuellen Kacheln und der Ebene der vorigen Skala.
    var scale: CGFloat = 0
    private(set) var staleScale: CGFloat?
    /// Markierung über allen Kacheln, nil ohne.
    private(set) var marks: CALayer?
    /// Markierungen und Auswahl, über den Kacheln und unter `marks`; nil ohne.
    private(set) var markupLayer: CALayer?
    /// Laufender Strich der Freihand, über allem; nil ohne.
    private var live: CALayer?

    var hasStale: Bool { stale != nil }
    var hasMarkups: Bool { markupLayer != nil }
    var hasLive: Bool { live != nil }

    /// Zeigt den laufenden Strich `image` über allen Ebenen, nil entfernt ihn.
    func setLive(_ image: InkImage?) {
        guard let image else {
            live?.removeFromSuperlayer()
            live = nil
            return
        }
        let layer = live ?? CALayer()
        layer.actions = TiledDocumentLayer.noAnimations
        layer.zPosition = 10
        layer.frame = image.frame
        layer.contentsScale = image.scale
        layer.contents = image.image
        if layer.superlayer !== self.layer { self.layer.addSublayer(layer) }
        live = layer
    }

    /// Ersetzt die Ebene der Markierungen, nil entfernt sie.
    func setMarkups(_ next: CALayer?) {
        markupLayer?.removeFromSuperlayer()
        markupLayer = next
        guard let next else { return }
        if let marks {
            layer.insertSublayer(next, below: marks)
        } else {
            layer.addSublayer(next)
        }
    }

    var highlightRects: [CGRect] { (marks?.sublayers ?? []).map(\.frame) }

    /// Rechtecke über den Kacheln, `nil` entfernt sie.
    func setHighlight(_ rects: [CGRect]?) {
        marks?.removeFromSuperlayer()
        marks = nil
        guard let rects, !rects.isEmpty else { return }
        let container = CALayer()
        Self.configure(container, size: layer.bounds.size)
        container.opacity = PageHighlight.opacity
        for rect in rects {
            let mark = CALayer()
            mark.actions = TiledDocumentLayer.noAnimations
            mark.frame = rect
            mark.backgroundColor = PageHighlight.color
            container.addSublayer(mark)
        }
        layer.addSublayer(container)
        marks = container
    }

    init(size: CGSize) {
        layer.masksToBounds = true
        layer.actions = TiledDocumentLayer.noAnimations
        layer.bounds = CGRect(origin: .zero, size: size)
        preview.actions = TiledDocumentLayer.noAnimations
        preview.frame = layer.bounds
        layer.addSublayer(preview)
        Self.configure(tiles, size: size)
        layer.addSublayer(tiles)
    }

    /// Neue Skala: vorhandene Kacheln werden die Ebene der vorigen Skala. Ohne Kacheln
    /// bleibt die bisherige stehen. Gibt es sie noch (die aktuellen Kacheln hatten die
    /// Seite noch nicht abgedeckt), bleibt die Ebene, die mehr Fläche deckt.
    func retireTiles(next: CGFloat) {
        defer { scale = next }
        guard !tileKeys.isEmpty else { return }
        if let stale, Self.area(of: stale) > Self.area(of: tiles) {
            tiles.removeFromSuperlayer()
        } else {
            stale?.removeFromSuperlayer()
            stale = tiles
            staleScale = scale
        }
        let next = CALayer()
        Self.configure(next, size: layer.bounds.size)
        // Die neuen Kacheln liegen über den alten, nur die Markierungen und die Markierung
        // eines Treffers bleiben darüber. `tiles` hängt im ersten Zweig oben schon nicht mehr
        // an der Seite.
        if let above = markupLayer ?? marks {
            layer.insertSublayer(next, below: above)
        } else {
            layer.addSublayer(next)
        }
        tiles = next
        tileKeys = []
    }

    func dropStale() {
        stale?.removeFromSuperlayer()
        stale = nil
        staleScale = nil
    }

    /// Fläche der Kacheln einer Ebene in Punkten der Seite.
    private static func area(of container: CALayer) -> CGFloat {
        (container.sublayers ?? []).reduce(0) { $0 + $1.frame.width * $1.frame.height }
    }

    private static func configure(_ container: CALayer, size: CGSize) {
        container.actions = TiledDocumentLayer.noAnimations
        container.anchorPoint = .zero
        container.position = .zero
        container.bounds = CGRect(origin: .zero, size: size)
    }
}
