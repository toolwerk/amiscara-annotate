// Ansicht, aktuelle Zeile, Layout und Blättern der Kachelansicht, ohne AppKit und UIKit,
// damit die Tests sie ohne App prüfen können (docs/app.md).
import CoreGraphics

/// Verbindet Scroll-Ansicht und Ebenen, unabhängig von der Plattform: Ansicht,
/// aktuelle Zeile, Layout und Blättern.
@MainActor
final class CanvasController {
    let tiled: TiledDocumentLayer
    /// Aktuelle Seite und Zoom, gemeldet außerhalb des Updates von SwiftUI.
    var onViewChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Eine Geste hat den Zoom frei gesetzt.
    var onUserZoom: (CGFloat) -> Void = { _ in }
    /// Ob es Ziele für Zurück und Vorwärts gibt, gemeldet außerhalb des Updates von SwiftUI.
    var onHistoryChange: (Bool, Bool) -> Void = { _, _ in }
    /// Versatz in Punkten des Dokuments von der Ecke oben links des gemeldeten Ausschnitts
    /// zu dem Punkt, an den die Ansicht scrollt (iPad: die Leisten über dem Inhalt, Mac:
    /// die Einzüge der Clip-View). Damit führt Zurück genau an die alte Lage.
    var readingInset = CGPoint.zero

    private(set) var settings = ViewSettings()
    /// Layout der Ansicht: fortlaufend alle Zeilen, geblättert nur die aktuelle.
    private(set) var layout: TileLayout?
    /// Alle Zeilen; daraus kommen die Seitenbreite in jeder Ansicht und die ganze Seite
    /// fortlaufend (geblättert rechnet die ganze Seite mit der aktuellen Zeile).
    private var fullLayout: TileLayout?
    /// Seite, die beim Wechsel der Ansicht bleibt (etwa Seite 3 aus 2|3).
    private var anchorPage = 0
    /// Fortlaufend nach dem Anordnen: die Zeile der Ankerseite bleibt die aktuelle,
    /// solange sie zu sehen ist (bei niedrigen Seiten liegt die Mitte sonst schon tiefer).
    private var holdAnchor = false
    /// Aktuelle Zeile in `spreads`.
    private(set) var row = 0
    private var spreads: [[Int]] = []
    private var document: (any TileRenderer)?
    private var lastPage: Int?
    private var lastZoom: CGFloat?
    /// Zoom einer Geste, den das Modell noch nicht gemeldet hat, und der Zoom davor.
    private var gestureZoom: (before: ZoomMode, zoom: ZoomMode)?
    /// Zuletzt gemeldeter Ausschnitt in Punkten des Dokuments.
    private var visible: CGRect?
    /// Sprünge über Links in diesem Dokument.
    private(set) var history = NavigationHistory()
    /// Id des zuletzt ausgeführten oder übergangenen Auftrags.
    private var lastNavigation: Int?
    /// Zählt, wie oft sich der Ausschnitt bewegt hat (Ursprung, nicht Größe).
    private(set) var viewGeneration = 0

    /// Ergebnis neuer Einstellungen für die Scroll-Ansicht.
    enum Change {
        case none
        /// Ansicht oder Deckblatt anders: neu anordnen, die Seite bleibt.
        case layout
        /// Nur der Zoom ist anders.
        case zoom
    }

    /// `queue` ist die Warteschlange des Fensters, ohne legt die Ansicht eine eigene an.
    init(queue: TileRenderQueue? = nil) {
        tiled = TiledDocumentLayer(queue: queue)
    }

    var isPaged: Bool { settings.mode.isPaged }

    /// Erste Seite der aktuellen Zeile.
    var currentPage: Int { spreads.indices.contains(row) ? spreads[row].first ?? 0 : 0 }

    /// Neues Dokument mit `settings`, die Zeile mit `page` (begrenzt auf das Dokument) wird
    /// die aktuelle; false, wenn es dasselbe ist.
    func setDocument(_ document: any TileRenderer, settings: ViewSettings, page: Int = 0) -> Bool {
        guard document !== self.document else { return false }
        self.document = document
        self.settings = settings
        lastPage = nil
        lastZoom = nil
        gestureZoom = nil
        visible = nil
        row = 0
        tiled.setDocument(document)
        rebuild(keeping: min(max(page, 0), max(document.pageSizes.count - 1, 0)))
        if history != NavigationHistory() {
            history = NavigationHistory()
            reportHistory()
        }
        return true
    }

    /// Neue Farben der Seiten; false, wenn sie gleich bleiben. Die Kacheln werden neu
    /// gerendert, Layout und Ausschnitt bleiben.
    @discardableResult
    func setStyle(_ style: TileStyle) -> Bool {
        guard style != tiled.style else { return false }
        tiled.setStyle(style)
        return true
    }

    /// Übernimmt Einstellungen aus dem Modell.
    func apply(_ next: ViewSettings) -> Change {
        var next = next
        if let gesture = gestureZoom {
            if next.mode != settings.mode || next.coverAlone != settings.coverAlone {
                // Andere Ansicht: ihr Zoom gilt.
                gestureZoom = nil
            } else if next.zoom == gesture.zoom {
                gestureZoom = nil
            } else if next.zoom == gesture.before {
                // Das Modell kennt den Zoom der Geste noch nicht: er bleibt.
                next.zoom = settings.zoom
            } else {
                // Neuer Befehl aus Menü oder Tastatur: er gilt.
                gestureZoom = nil
            }
        }
        guard next != settings else { return .none }
        let layoutChanged = next.mode != settings.mode || next.coverAlone != settings.coverAlone
        let page = currentPage
        settings = next
        guard layoutChanged else { return .zoom }
        rebuild(keeping: spreads.indices.contains(row) && spreads[row].contains(anchorPage) ? anchorPage : page)
        return .layout
    }

    /// Zoom, den die Einstellung bei `viewport` (sichtbare Fläche in Bildschirmpunkten) verlangt.
    func targetZoom(viewport: CGSize) -> CGFloat? {
        guard let layout, let fullLayout else { return nil }
        switch settings.zoom {
        // Seitenbreite über alle Zeilen, damit das Deckblatt nicht doppelt so groß wird.
        case .fitWidth: return fullLayout.fitWidthZoom(viewport: viewport)
        // Ganze Seite geblättert für die aktuelle Zeile, fortlaufend über alle (sonst
        // pumpt der Zoom beim Scrollen über verschieden große Seiten).
        case .fitPage: return layout.fitPageZoom(viewport: viewport)
        case .free(let zoom): return ViewSettings.clamp(zoom)
        }
    }

    /// Ob der Zoom dem Fenster folgt (Seitenbreite, ganze Seite).
    var followsViewport: Bool {
        if case .free = settings.zoom { return false }
        return true
    }

    /// Eine Geste hat den Zoom gesetzt; er bleibt fest, bis ein Menüpunkt ihn ändert.
    func userZoomed(_ zoom: CGFloat) {
        // Bis das Modell nachzieht, gelten seine alten Einstellungen als veraltet.
        if gestureZoom == nil { gestureZoom = (before: settings.zoom, zoom: .free(zoom)) }
        gestureZoom?.zoom = .free(zoom)
        settings.zoom = .free(zoom)
        let onUserZoom = onUserZoom
        Task { onUserZoom(zoom) }
    }

    /// Rahmen der aktuellen Zeile im Layout.
    var currentRowFrame: CGRect? {
        guard let layout else { return nil }
        let index = isPaged ? 0 : row
        return layout.rows.indices.contains(index) ? layout.rows[index] : nil
    }

    /// Blättert um `delta` Zeilen (Einzel- und Doppelseite); false am Anfang und Ende.
    func flip(by delta: Int) -> Bool {
        guard isPaged, !spreads.isEmpty else { return false }
        let next = min(max(row + delta, 0), spreads.count - 1)
        guard next != row else { return false }
        row = next
        rebuild(keeping: currentPage)
        return true
    }

    /// Sprung auf `page` aus der Seitenleiste, wie ein Link (`follow`): Ergebnis ist das y im
    /// Dokument, das oben im Fenster steht, die Oberkante der Seite plus `top` (Punkte der
    /// Seite), ohne `top` mit dem Rand darüber; nil bei einer Seite, die es nicht gibt.
    func jump(page: Int, top: CGFloat?) -> CGFloat? {
        guard let target = follow(CanvasLocation(page: page, top: top)) else { return nil }
        return scrollPoint(for: target)?.y
    }

    /// Neuer Ausschnitt in Punkten des Dokuments, `zoom` wie gerade angezeigt.
    func viewportChanged(displayScale: CGFloat, zoom: CGFloat, visible: CGRect, liveZoom: Bool) {
        // Ohne Fläche (die Ansicht hat noch keine Größe) bleiben Zeile und Ankerseite,
        // sonst rückte der Start an einer Seite auf die nächste.
        guard let layout, !visible.isEmpty else { return }
        if self.visible?.origin != visible.origin { viewGeneration += 1 }
        self.visible = visible
        if !isPaged, let current = layout.currentRow(visible: visible), current != row {
            if holdAnchor, layout.rows.indices.contains(row), layout.rows[row].intersects(visible) {
                // Die Zeile der Ankerseite ist noch zu sehen: sie bleibt.
            } else {
                holdAnchor = false
                row = current
                anchorPage = currentPage
            }
        }
        tiled.update(
            layout: layout, displayScale: displayScale, zoom: zoom, visible: visible,
            prefetch: neighbors(), liveZoom: liveZoom)
        let page = currentPage
        guard page != lastPage || zoom != lastZoom else { return }
        lastPage = page
        lastZoom = zoom
        // Nicht mitten im Update von SwiftUI den Zustand ändern.
        let onViewChange = onViewChange
        Task { onViewChange(page, zoom) }
    }

    // MARK: Links, Zurück und Vorwärts

    /// Aktuelle Stelle: erste Seite der aktuellen Zeile und der Punkt, an den die Ansicht
    /// gescrollt ist, relativ zu ihr; nil vor dem ersten Ausschnitt.
    var location: CanvasLocation? {
        guard let visible, let frame = layout?.pageFrames[currentPage] else { return nil }
        return CanvasLocation(
            page: currentPage, left: visible.minX + readingInset.x - frame.minX,
            top: visible.minY + readingInset.y - frame.minY)
    }

    /// Führt `navigation` aus, wenn ihre `id` neu ist; die Stelle, an die die Ansicht nun
    /// scrollt (`scrollPoint(for:)`), sonst nil.
    func perform(_ navigation: CanvasNavigation) -> CanvasLocation? {
        guard navigation.id != lastNavigation else { return nil }
        lastNavigation = navigation.id
        switch navigation.action {
        case .follow(let target, let generation):
            // Seit dem Klick weitergescrollt: der Sprung kommt zu spät.
            if let generation, generation != viewGeneration { return nil }
            return follow(target)
        case .back: return goBack()
        case .forward: return goForward()
        }
    }

    /// Merkt `navigation` als erledigt, ohne sie auszuführen (neues Dokument, neue Ansicht).
    func skip(_ navigation: CanvasNavigation?) {
        if let navigation { lastNavigation = navigation.id }
    }

    /// Springt an `target` und merkt die aktuelle Stelle für Zurück; nil bei einer Seite
    /// außerhalb des Dokuments.
    func follow(_ target: CanvasLocation) -> CanvasLocation? {
        guard isValid(target) else { return nil }
        let size = document?.pageSizes[target.page] ?? .zero
        let target = CanvasLocation(
            page: target.page, left: Self.onPage(target.left, size.width),
            top: Self.onPage(target.top, size.height))
        let from = location ?? CanvasLocation(page: currentPage)
        history.push(from)
        show(target)
        return target
    }

    /// Zurück an die Stelle vor dem letzten Sprung; nil ohne.
    func goBack() -> CanvasLocation? {
        guard let target = history.back(from: location ?? CanvasLocation(page: currentPage)) else {
            return nil
        }
        show(target)
        return target
    }

    /// Wieder vorwärts an die Stelle, von der Zurück kam; nil ohne.
    func goForward() -> CanvasLocation? {
        guard let target = history.forward(from: location ?? CanvasLocation(page: currentPage)) else {
            return nil
        }
        show(target)
        return target
    }

    /// Punkt des Dokuments, an den die Ansicht für `target` scrollt (oben links). Ohne
    /// `top` die Oberkante der Seite mit Rand, ohne `left` nil: x bleibt, wie es ist.
    func scrollPoint(for target: CanvasLocation) -> (x: CGFloat?, y: CGFloat)? {
        guard let frame = layout?.pageFrames[target.page] else { return nil }
        return (
            target.left.map { frame.minX + $0 },
            target.top.map { frame.minY + $0 } ?? frame.minY - TileLayout.margin
        )
    }

    /// `value` auf `0...length` begrenzt; nil bleibt nil, nicht Endliches wird nil.
    private static func onPage(_ value: CGFloat?, _ length: CGFloat) -> CGFloat? {
        guard let value, value.isFinite else { return nil }
        return min(max(value, 0), max(length, 0))
    }

    private func isValid(_ target: CanvasLocation) -> Bool {
        document?.pageSizes.indices.contains(target.page) ?? false
    }

    /// Die Zeile mit der Seite von `target` wird die aktuelle; geblättert mit neuem Layout.
    private func show(_ target: CanvasLocation) {
        if isPaged {
            rebuild(keeping: target.page)
        } else if let index = spreads.firstIndex(where: { $0.contains(target.page) }) {
            row = index
            anchorPage = target.page
            holdAnchor = true
        }
        reportHistory()
    }

    private func reportHistory() {
        let (back, forward) = (history.canGoBack, history.canGoForward)
        let onHistoryChange = onHistoryChange
        Task { onHistoryChange(back, forward) }
    }

    /// Die Zoom-Geste ist zu Ende.
    func zoomSettled() {
        tiled.zoomSettled()
    }

    /// Seiten der Zeilen vor und nach der aktuellen, nur beim Blättern.
    private func neighbors() -> [Int] {
        guard isPaged else { return [] }
        return [row - 1, row + 1].filter { spreads.indices.contains($0) }.flatMap { spreads[$0] }
    }

    /// Zeilen und Layout neu, die Zeile mit `page` wird die aktuelle.
    private func rebuild(keeping page: Int) {
        guard let document else { return }
        let sizes = document.pageSizes
        spreads = TileLayout.spreads(
            pageCount: sizes.count, mode: settings.mode, coverAlone: settings.coverAlone)
        row = spreads.firstIndex { $0.contains(page) } ?? 0
        anchorPage = page
        holdAnchor = !isPaged
        let full = TileLayout(pageSizes: sizes, spreads: spreads)
        fullLayout = full
        if isPaged, spreads.indices.contains(row) {
            layout = TileLayout(pageSizes: sizes, spreads: [spreads[row]])
        } else {
            layout = full
        }
    }
}

/// Wohin nach dem Anordnen oder Blättern gescrollt wird.
enum CanvasAnchor {
    /// Oberkante der aktuellen Zeile.
    case top
    /// Unterkante der aktuellen Zeile (rückwärts geblättert per Scrollgeste).
    case bottom
}
