// Ansicht, aktuelle Zeile, Layout und Blättern der Kachelansicht, ohne AppKit und UIKit,
// damit die Tests sie ohne App prüfen können (docs/app.md).
import CoreGraphics

/// Klick oder Tippen in eine Seite.
struct CanvasTap: Equatable {
    let page: Int
    /// Punkt in der Seite, oben links 0.
    let point: CGPoint
    /// Wie weit daneben ein Link noch zählt, in Punkten der Seite.
    let linkTolerance: CGFloat
    /// Wie weit daneben eine Markierung noch zählt, in Punkten der Seite.
    let markupTolerance: CGFloat
    /// `CanvasController.viewGeneration` beim Klick.
    let generation: Int
    /// Punkt in der Kachelansicht, oben links 0, für das Menü.
    let location: CGPoint
    /// Zoom beim Klick: Bildschirmpunkte je Punkt der Seite.
    var zoom: CGFloat = 1
}

/// Ziehen einer Notiz, eines Textfelds oder einer Form: anlegen mit einem Werkzeug,
/// verschieben oder an einem Anfasser die Größe ändern.
enum CanvasShapeEvent: Equatable {
    /// Beginn an `point` der Seite `page`; `location` in der Kachelansicht, `zoom` beim Beginn.
    case began(page: Int, point: CGPoint, tolerance: CGFloat, location: CGPoint, zoom: CGFloat)
    /// Weiter an `point` in Punkten der Seite, auf der das Ziehen begann.
    case moved(point: CGPoint)
    /// Losgelassen an `location` in der Kachelansicht.
    case ended(location: CGPoint)
    case cancelled
}

/// Wie die Ansicht Ziehen und Zeiger behandelt, nach dem Werkzeug der Hälfte.
enum CanvasPointer: Equatable {
    /// Auswahl, Formen und Freihand wie bisher.
    case normal
    /// Hand (Mac): Ziehen schiebt die Seiten.
    case hand
    /// Radierer: Ziehen mit Maus (Mac) oder Pencil (iPad) radiert, ein Finger scrollt.
    case eraser
}

/// Ein Zug des Radierers.
enum CanvasEraseEvent: Equatable {
    /// Aufgesetzt an `point` der Seite `page`; `zoom` beim Beginn.
    case began(page: Int, point: CGPoint, zoom: CGFloat)
    /// Weiter an `point` in Punkten der Seite, auf der der Zug begann.
    case moved(point: CGPoint)
    case ended
    case cancelled
}

/// Auswahl im Text durch Ziehen (Mac) oder langes Drücken und Ziehen (iPad).
enum CanvasSelectionEvent: Equatable {
    /// Beginn an `point` der Seite `page`; nur über Text, bis `tolerance` daneben.
    case began(page: Int, point: CGPoint, tolerance: CGFloat)
    /// Weiter an `point`, in Punkten der Seite, an der die Auswahl begann.
    case moved(point: CGPoint)
    /// Ende an `location` in der Kachelansicht (oben links 0), für das Menü.
    case ended(location: CGPoint)
    /// Abgebrochen, etwa mit Escape.
    case cancelled
}

/// Was Menü, Tasten und Hilfstechnik von der Kachelansicht brauchen, ohne Klick an einer
/// Stelle (docs/barrierefreiheit.md).
@MainActor
protocol CanvasGeometrySource: AnyObject {
    /// Bildschirmpunkte je Punkt der Seite.
    var currentZoom: CGFloat { get }
    /// Der sichtbare Teil der aktuellen Seite in Punkten der Seite; nil ohne Dokument.
    var visiblePart: (page: Int, rect: CGRect)? { get }
    /// Ob die Seite zu sehen ist, ganz oder teilweise.
    func isVisible(_ page: Int) -> Bool
    /// Ein Punkt der Seite in der Kachelansicht (oben links 0); nil, wenn die Seite nicht im
    /// Layout steht.
    func location(page: Int, point: CGPoint) -> CGPoint?
    /// Scrollt, bis `rect` (Punkte der Seite) zu sehen ist.
    func reveal(page: Int, rect: CGRect)
    /// Blättert um `delta` Zeilen des Layouts, auch fortlaufend.
    func turnPage(by delta: Int)
    /// Nimmt den Fokus für die Tasten zurück, wenn die Hälfte die aktive ist und kein anderes
    /// Feld ihn hat.
    func takeFocusBack()
}

/// Verweis auf die Kachelansicht einer Hälfte; `DocumentCanvas` setzt sie ein.
@MainActor
final class CanvasGeometry {
    weak var source: (any CanvasGeometrySource)?
}

/// Verbindet Scroll-Ansicht und Ebenen, unabhängig von der Plattform: Ansicht,
/// aktuelle Zeile, Layout und Blättern.
@MainActor
final class CanvasController {
    let tiled: TiledDocumentLayer
    /// Aktuelle Seite und Zoom, gemeldet außerhalb des Updates von SwiftUI.
    var onViewChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Eine Geste hat den Zoom frei gesetzt.
    var onUserZoom: (CGFloat) -> Void = { _ in }
    /// Lesestelle: Seite vorn im Ausschnitt und vordere Kante des Ausschnitts in ihr
    /// (in Höhen der Seite, fortlaufend horizontal in Breiten), gemeldet außerhalb des
    /// Updates von SwiftUI.
    var onPositionChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Kleinste Änderung der Stelle in der Seite, die gemeldet wird.
    static let positionStep: CGFloat = 0.005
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
    /// Lesestelle, an die das neue Dokument noch gescrollt werden muss; solange sie
    /// aussteht, wird keine Stelle gemeldet.
    private(set) var pendingStart: (page: Int, offset: CGFloat)?
    /// Zuletzt gemeldete Lesestelle.
    private(set) var reportedPosition: (page: Int, offset: CGFloat)?
    /// Zuletzt gemeldeter Ausschnitt in Punkten des Dokuments.
    private var visible: CGRect?
    /// Sprünge über Links in diesem Dokument.
    private(set) var history = NavigationHistory()
    /// Id des zuletzt ausgeführten oder übergangenen Auftrags.
    private var lastNavigation: Int?
    /// Zuletzt gesehener Stand der übernommenen Annotationen (`setPDFRevision`).
    private var pdfRevision = 0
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

    /// Richtung, in der die Zeilen der Ansicht aufeinander folgen.
    var axis: LayoutAxis { settings.mode.axis }

    /// Erste Seite der aktuellen Zeile.
    var currentPage: Int { spreads.indices.contains(row) ? spreads[row].first ?? 0 : 0 }

    /// Neues Dokument mit `settings`, die Zeile mit `page` (begrenzt auf das Dokument) wird
    /// die aktuelle; mit `start` die Zeile einer gemerkten Lesestelle, an die die
    /// Scroll-Ansicht dann mit `.position` scrollt. false, wenn es dasselbe ist.
    func setDocument(
        _ document: any TileRenderer, settings: ViewSettings, page: Int = 0,
        start: (page: Int, offset: CGFloat)? = nil
    ) -> Bool {
        guard document !== self.document else { return false }
        self.document = document
        self.settings = settings
        lastPage = nil
        lastZoom = nil
        gestureZoom = nil
        reportedPosition = nil
        visible = nil
        row = 0
        tiled.setDocument(document)
        let last = max(document.pageSizes.count - 1, 0)
        let start = start.map { (page: min(max($0.page, 0), last), offset: $0.offset) }
        rebuild(keeping: min(max(start?.page ?? page, 0), last))
        pendingStart = start
        if history != NavigationHistory() {
            history = NavigationHistory()
            reportHistory()
        }
        return true
    }

    /// Wohin die Scroll-Ansicht nach `setDocument` scrollt: zur Lesestelle oder nach oben.
    var startAnchor: CanvasAnchor {
        pendingStart.map { .position(page: $0.page, offset: $0.offset) } ?? .top
    }

    /// Vordere Kante des Ausschnitts entlang der Achse in Punkten des Dokuments (vertikal
    /// die Oberkante, horizontal die linke Kante) für die Stelle `offset` (in Höhen bzw.
    /// Breiten der Seite) in `page`; bei 0 mit dem Rand davor wie `.top`. nil, wenn die
    /// Seite nicht im Layout steht.
    func leadingEdge(page: Int, offset: CGFloat) -> CGFloat? {
        guard let layout, let frame = layout.pageFrames[page] else { return nil }
        guard offset > 0 else { return layout.leading(frame) - TileLayout.margin }
        return layout.leading(frame) + min(offset, 1) * layout.length(frame)
    }

    /// Die Scroll-Ansicht steht an der Lesestelle: ab jetzt wird die Stelle gemeldet.
    /// Die Zeile folgt danach wieder der Mitte des Ausschnitts wie vor dem Schließen.
    func startApplied() {
        guard pendingStart != nil else { return }
        pendingStart = nil
        holdAnchor = false
    }

    /// Neue Farben der Seiten; false, wenn sie gleich bleiben. Die Kacheln werden neu
    /// gerendert, Layout und Ausschnitt bleiben.
    @discardableResult
    func setStyle(_ style: TileStyle) -> Bool {
        guard style != tiled.style else { return false }
        tiled.setStyle(style)
        return true
    }

    /// Stand der übernommenen Annotationen aus dem Modell (`MarkupModel.pdfRevision`): Hat er
    /// sich geändert, blendet die Engine Annotationen des PDFs aus, und alle Kacheln werden
    /// neu gerendert; Layout und Ausschnitt bleiben.
    func setPDFRevision(_ revision: Int) {
        guard revision != pdfRevision else { return }
        pdfRevision = revision
        tiled.renderAgain()
    }

    /// Markierte Stelle aus dem Modell, etwa ein Treffer der Suche; `nil` entfernt sie.
    func setHighlight(_ highlight: PageHighlight?) {
        tiled.setHighlight(highlight)
    }

    /// Markierungen und Auswahl aus dem Modell.
    func setMarkups(_ markups: [MarkupItem], selection: TextSelection?, selected: ShapeSelectionMark? = nil) {
        tiled.setMarkups(markups, selection: selection, selected: selected)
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
        // Neu angeordnet gilt die Lesestelle nicht mehr, die Seite bleibt.
        pendingStart = nil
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
        pendingStart = nil
        rebuild(keeping: currentPage)
        return true
    }

    /// Eine Zeile weiter oder zurück in jeder Ansicht, auch fortlaufend („Nächste Seite“);
    /// ohne Eintrag für Zurück. false am Anfang und Ende.
    func turn(by delta: Int) -> Bool {
        if isPaged { return flip(by: delta) }
        guard !spreads.isEmpty else { return false }
        let next = min(max(row + delta, 0), spreads.count - 1)
        guard next != row else { return false }
        row = next
        pendingStart = nil
        anchorPage = currentPage
        holdAnchor = true
        return true
    }

    /// Der sichtbare Teil der aktuellen Seite in Punkten der Seite; ist nichts von ihr zu
    /// sehen, die ganze Seite.
    var visiblePart: (page: Int, rect: CGRect)? {
        guard let visible, let frame = layout?.pageFrames[currentPage] else { return nil }
        let part = visible.intersection(frame)
        let shown = part.isNull || part.isEmpty ? frame : part
        return (currentPage, shown.offsetBy(dx: -frame.minX, dy: -frame.minY))
    }

    /// Ob `page` im Ausschnitt liegt, ganz oder teilweise.
    func isVisible(_ page: Int) -> Bool {
        guard let visible, let frame = layout?.pageFrames[page] else { return false }
        return frame.intersects(visible)
    }

    /// Sichtbare Seiten und je eine davor und danach, damit ein Vorlesen über den Rand weiter
    /// kommt; geblättert nur die der aktuellen Zeile.
    var readablePages: [Int] {
        guard let visible, let layout, let count = document?.pageSizes.count else { return [] }
        let shown = layout.pageFrames.filter { $0.value.intersects(visible) }.keys
        guard let first = shown.min(), let last = shown.max() else { return [] }
        return (max(first - 1, 0)...min(last + 1, max(count - 1, 0))).filter { layout.pageFrames[$0] != nil }
    }

    /// Sprung auf `page` aus der Seitenleiste, wie ein Link (`follow`): Ergebnis ist der
    /// Punkt, an den die Ansicht scrollt (`scrollPoint(for:)`); nil bei einer Seite, die es
    /// nicht gibt.
    func jump(page: Int, top: CGFloat?) -> (x: CGFloat?, y: CGFloat?)? {
        guard let target = follow(CanvasLocation(page: page, top: top)) else { return nil }
        return scrollPoint(for: target)
    }

    /// Neuer Ausschnitt in Punkten des Dokuments, `zoom` wie gerade angezeigt. Die
    /// Lesestelle rechnet mit der vorderen Kante `visible.minY + readingInset.y`
    /// (horizontal `visible.minX + readingInset.x`), an die die Scroll-Ansicht auch mit
    /// `.position` scrollt.
    func viewportChanged(displayScale: CGFloat, zoom: CGFloat, visible: CGRect, liveZoom: Bool) {
        // Ohne Fläche (die Ansicht hat noch keine Größe) bleiben Zeile und Ankerseite,
        // sonst rückte der Start an einer Seite auf die nächste.
        guard let layout, !visible.isEmpty else { return }
        if self.visible?.origin != visible.origin { viewGeneration += 1 }
        self.visible = visible
        // Bis die Lesestelle angewandt ist, bleibt ihre Zeile die aktuelle.
        if !isPaged, pendingStart == nil, let current = layout.currentRow(visible: visible), current != row {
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
        let edge =
            switch layout.axis {
            case .vertical: visible.minY + readingInset.y
            case .horizontal: visible.minX + readingInset.x
            }
        reportPosition(layout: layout, edge: edge)
        let page = currentPage
        guard page != lastPage || zoom != lastZoom else { return }
        lastPage = page
        lastZoom = zoom
        // Nicht mitten im Update von SwiftUI den Zustand ändern.
        let onViewChange = onViewChange
        Task { onViewChange(page, zoom) }
    }

    /// Meldet die Lesestelle: die Seite an der vorderen Kante `edge` des Ausschnitts
    /// entlang der Achse (geblättert die erste der Zeile) und die Kante in ihr, in Höhen
    /// bzw. Breiten der Seite, bei neuer Seite oder einer Änderung ab `positionStep`.
    private func reportPosition(layout: TileLayout, edge: CGFloat) {
        guard pendingStart == nil,
            let page = layout.firstPage(along: edge),
            let frame = layout.pageFrames[page], layout.length(frame) > 0
        else { return }
        let offset = min(max((edge - layout.leading(frame)) / layout.length(frame), 0), 1)
        if let last = reportedPosition, last.page == page, abs(last.offset - offset) <= Self.positionStep {
            return
        }
        reportedPosition = (page: page, offset: offset)
        let onPositionChange = onPositionChange
        Task { onPositionChange(page, offset) }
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

    /// Punkt des Dokuments, an den die Ansicht für `target` scrollt (oben links); nil
    /// heißt, die Koordinate bleibt, wie sie ist. Vertikal ohne `top` die Oberkante der
    /// Seite mit Rand, ohne `left` nil; horizontal ohne `left` die linke Kante der Seite
    /// mit Rand, ohne `top` nil.
    func scrollPoint(for target: CanvasLocation) -> (x: CGFloat?, y: CGFloat?)? {
        guard let layout, let frame = layout.pageFrames[target.page] else { return nil }
        switch layout.axis {
        case .vertical:
            return (
                target.left.map { frame.minX + $0 },
                target.top.map { frame.minY + $0 } ?? frame.minY - TileLayout.margin
            )
        case .horizontal:
            return (
                target.left.map { frame.minX + $0 } ?? frame.minX - TileLayout.margin,
                target.top.map { frame.minY + $0 }
            )
        }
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
        // Ein Sprung vor dem Anwenden verwirft die Lesestelle.
        pendingStart = nil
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
        let axis = settings.mode.axis
        let full = TileLayout(pageSizes: sizes, spreads: spreads, axis: axis)
        fullLayout = full
        if isPaged, spreads.indices.contains(row) {
            layout = TileLayout(pageSizes: sizes, spreads: [spreads[row]], axis: axis)
        } else {
            layout = full
        }
    }
}

/// Wohin nach dem Anordnen oder Blättern gescrollt wird.
enum CanvasAnchor {
    /// Vordere Kante der aktuellen Zeile (oben, fortlaufend horizontal links).
    case top
    /// Unterkante der aktuellen Zeile (rückwärts geblättert per Scrollgeste).
    case bottom
    /// Gemerkte Lesestelle: vordere Kante des Ausschnitts `offset` Seitenhöhen (horizontal
    /// Seitenbreiten) in `page`.
    case position(page: Int, offset: CGFloat)
}
