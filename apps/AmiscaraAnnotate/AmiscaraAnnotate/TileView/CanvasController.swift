// Ansicht, aktuelle Zeile, Layout und Blättern der Kachelansicht, ohne AppKit und UIKit,
// damit die Tests sie ohne App prüfen können (docs/app.md).
import CoreGraphics

/// Verbindet Scroll-Ansicht und Ebenen, unabhängig von der Plattform: Ansicht,
/// aktuelle Zeile, Layout und Blättern.
@MainActor
final class CanvasController {
    let tiled = TiledDocumentLayer()
    /// Aktuelle Seite und Zoom, gemeldet außerhalb des Updates von SwiftUI.
    var onViewChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Eine Geste hat den Zoom frei gesetzt.
    var onUserZoom: (CGFloat) -> Void = { _ in }
    /// Lesestelle: Seite oben im Ausschnitt und Oberkante des Ausschnitts in ihr (in
    /// Höhen der Seite), gemeldet außerhalb des Updates von SwiftUI.
    var onPositionChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Kleinste Änderung der Stelle in der Seite, die gemeldet wird.
    static let positionStep: CGFloat = 0.005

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

    /// Ergebnis neuer Einstellungen für die Scroll-Ansicht.
    enum Change {
        case none
        /// Ansicht oder Deckblatt anders: neu anordnen, die Seite bleibt.
        case layout
        /// Nur der Zoom ist anders.
        case zoom
    }

    var isPaged: Bool { settings.mode.isPaged }

    /// Erste Seite der aktuellen Zeile.
    var currentPage: Int { spreads.indices.contains(row) ? spreads[row].first ?? 0 : 0 }

    /// Neues Dokument mit `settings`, mit `start` an einer gemerkten Lesestelle; false,
    /// wenn es dasselbe ist. Die Scroll-Ansicht scrollt dann mit `.position` dorthin.
    func setDocument(
        _ document: any TileRenderer, settings: ViewSettings,
        start: (page: Int, offset: CGFloat)? = nil
    ) -> Bool {
        guard document !== self.document else { return false }
        self.document = document
        self.settings = settings
        lastPage = nil
        lastZoom = nil
        gestureZoom = nil
        reportedPosition = nil
        row = 0
        tiled.setDocument(document)
        rebuild(keeping: start?.page ?? 0)
        pendingStart = start
        return true
    }

    /// Wohin die Scroll-Ansicht nach `setDocument` scrollt: zur Lesestelle oder nach oben.
    var startAnchor: CanvasAnchor {
        pendingStart.map { .position(page: $0.page, offset: $0.offset) } ?? .top
    }

    /// Oberkante des Ausschnitts in Punkten des Dokuments für die Stelle `offset` (in
    /// Höhen der Seite) in `page`; bei 0 mit dem Rand darüber wie `.top`. nil, wenn die
    /// Seite nicht im Layout steht.
    func top(page: Int, offset: CGFloat) -> CGFloat? {
        guard let frame = layout?.pageFrames[page] else { return nil }
        guard offset > 0 else { return frame.minY - TileLayout.margin }
        return frame.minY + min(offset, 1) * frame.height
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

    /// Neuer Ausschnitt in Punkten des Dokuments, `zoom` wie gerade angezeigt. Die
    /// Lesestelle rechnet mit der Oberkante `visible.minY + topInset`, damit sie dieselbe
    /// ist, an die die Scroll-Ansicht mit `.position` scrollt.
    func viewportChanged(
        displayScale: CGFloat, zoom: CGFloat, visible: CGRect, liveZoom: Bool, topInset: CGFloat = 0
    ) {
        guard let layout else { return }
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
        reportPosition(layout: layout, top: visible.minY + topInset, x: visible.minX)
        let page = currentPage
        guard page != lastPage || zoom != lastZoom else { return }
        lastPage = page
        lastZoom = zoom
        // Nicht mitten im Update von SwiftUI den Zustand ändern.
        let onViewChange = onViewChange
        Task { onViewChange(page, zoom) }
    }

    /// Meldet die Lesestelle: die Seite an der Oberkante des Ausschnitts (geblättert die
    /// erste der Zeile) und die Oberkante in ihr, bei neuer Seite oder einer Änderung ab
    /// `positionStep`.
    private func reportPosition(layout: TileLayout, top: CGFloat, x: CGFloat) {
        guard pendingStart == nil,
            let page = layout.currentPage(visible: CGRect(x: x, y: top, width: 0, height: 0)),
            let frame = layout.pageFrames[page], frame.height > 0
        else { return }
        let offset = min(max((top - frame.minY) / frame.height, 0), 1)
        if let last = reportedPosition, last.page == page, abs(last.offset - offset) <= Self.positionStep {
            return
        }
        reportedPosition = (page: page, offset: offset)
        let onPositionChange = onPositionChange
        Task { onPositionChange(page, offset) }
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
    /// Gemerkte Lesestelle: Oberkante des Ausschnitts `offset` Seitenhöhen in `page`.
    case position(page: Int, offset: CGFloat)
}
