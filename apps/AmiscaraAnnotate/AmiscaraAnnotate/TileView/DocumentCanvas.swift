// Die Kachelansicht in SwiftUI: auf dem Mac ein NSScrollView, auf dem iPad ein
// UIScrollView, beide mit TiledDocumentLayer als Inhalt in PDF-Punkten; den Zoom
// übernimmt die Scroll-Ansicht (docs/app.md).
import SwiftUI

/// Verbindet Scroll-Ansicht und Ebenen, unabhängig von der Plattform: Ansicht,
/// aktuelle Zeile, Layout und Blättern.
@MainActor
final class CanvasController {
    let tiled = TiledDocumentLayer()
    /// Aktuelle Seite und Zoom, gemeldet außerhalb des Updates von SwiftUI.
    var onViewChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Eine Geste hat den Zoom frei gesetzt.
    var onUserZoom: (CGFloat) -> Void = { _ in }

    private(set) var settings = ViewSettings()
    /// Layout der Ansicht: fortlaufend alle Zeilen, geblättert nur die aktuelle.
    private(set) var layout: TileLayout?
    /// Alle Zeilen; daraus kommen die Fit-Zooms, damit sie beim Blättern gleich bleiben
    /// und die vorab gerenderten Nachbarseiten in der richtigen Skala vorliegen.
    private var fullLayout: TileLayout?
    /// Seite, die beim Wechsel der Ansicht bleibt (etwa Seite 3 aus 2|3).
    private var anchorPage = 0
    /// Fortlaufend nach dem Anordnen: die Zeile der Ankerseite bleibt die aktuelle,
    /// solange sie zu sehen ist (bei niedrigen Seiten liegt die Mitte sonst schon tiefer).
    private var holdAnchor = false
    /// Aktuelle Zeile in `spreads`.
    private(set) var row = 0
    private var spreads: [[Int]] = []
    private var document: CoreDocument?
    private var lastPage: Int?
    private var lastZoom: CGFloat?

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

    /// Neues Dokument mit `settings`; false, wenn es dasselbe ist.
    func setDocument(_ document: CoreDocument, settings: ViewSettings) -> Bool {
        guard document !== self.document else { return false }
        self.document = document
        self.settings = settings
        lastPage = nil
        lastZoom = nil
        row = 0
        tiled.setDocument(document)
        rebuild(keeping: 0)
        return true
    }

    /// Übernimmt Einstellungen aus dem Modell.
    func apply(_ next: ViewSettings) -> Change {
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

    /// Neuer Ausschnitt in Punkten des Dokuments, `zoom` wie gerade angezeigt.
    func viewportChanged(displayScale: CGFloat, zoom: CGFloat, visible: CGRect, liveZoom: Bool) {
        guard let layout else { return }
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

#if os(macOS)
import AppKit

struct DocumentCanvas: NSViewRepresentable {
    let document: CoreDocument
    let settings: ViewSettings
    let onViewChange: (Int, CGFloat) -> Void
    let onUserZoom: (CGFloat) -> Void

    func makeCoordinator() -> CanvasController { CanvasController() }

    func makeNSView(context: Context) -> CanvasScrollView {
        let view = CanvasScrollView(controller: context.coordinator)
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ view: CanvasScrollView, context: Context) {
        context.coordinator.onViewChange = onViewChange
        context.coordinator.onUserZoom = onUserZoom
        view.show(document, settings: settings)
    }
}

final class CanvasScrollView: NSScrollView {
    /// Mindestweg einer Trackpad-Geste am Rand, bevor sie blättert.
    private static let flipDistance: CGFloat = 40
    /// Mindestabstand zwischen zwei Blättervorgängen per Mausrad.
    private static let wheelInterval: TimeInterval = 0.25

    private let controller: CanvasController
    private let canvas: CanvasDocumentView
    private var refreshing = false
    private var liveZoom = false
    /// Zoom, den die Ansicht zuletzt selbst gesetzt oder übernommen hat.
    private var appliedZoom: CGFloat = 1
    private var gestureDistance: CGFloat = 0
    private var gestureFlipped = false
    private var ignoreMomentum = false
    private var lastWheelFlip: TimeInterval = 0

    init(controller: CanvasController) {
        self.controller = controller
        canvas = CanvasDocumentView(root: controller.tiled.root)
        super.init(frame: .zero)
        contentView = CenteringClipView()
        hasVerticalScroller = true
        hasHorizontalScroller = true
        autohidesScrollers = true
        drawsBackground = true
        backgroundColor = .underPageBackgroundColor
        allowsMagnification = true
        minMagnification = ViewSettings.zoomRange.lowerBound
        maxMagnification = ViewSettings.zoomRange.upperBound
        documentView = canvas
        contentView.postsBoundsChangedNotifications = true
        contentView.postsFrameChangedNotifications = true
        let center = NotificationCenter.default
        for name in [NSView.boundsDidChangeNotification, NSView.frameDidChangeNotification] {
            center.addObserver(
                self, selector: #selector(viewportDidChange), name: name, object: contentView)
        }
        center.addObserver(
            self, selector: #selector(liveMagnifyWillStart),
            name: NSScrollView.willStartLiveMagnifyNotification, object: self)
        center.addObserver(
            self, selector: #selector(liveMagnifyDidEnd),
            name: NSScrollView.didEndLiveMagnifyNotification, object: self)
        canvas.onBackingChange = { [weak self] in self?.refresh() }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    /// Dokument und Einstellungen aus SwiftUI.
    func show(_ document: CoreDocument, settings: ViewSettings) {
        if controller.setDocument(document, settings: settings) {
            relayout(anchor: .top)
            window?.makeFirstResponder(self)
            return
        }
        switch controller.apply(settings) {
        case .none: refresh()
        case .layout: relayout(anchor: .top)
        case .zoom: applyZoom()
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // Ohne Fokus kommen die Tasten zum Blättern nicht an.
        window?.makeFirstResponder(self)
        refresh()
    }

    @objc private func viewportDidChange(_ note: Notification) {
        refresh()
    }

    @objc private func liveMagnifyWillStart(_ note: Notification) {
        liveZoom = true
    }

    @objc private func liveMagnifyDidEnd(_ note: Notification) {
        liveZoom = false
        appliedZoom = magnification
        controller.userZoomed(magnification)
        controller.zoomSettled()
        refresh()
    }

    private var displayScale: CGFloat {
        window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
    }

    /// Größe, Zoom und Lage neu, etwa nach anderer Ansicht oder nach dem Blättern.
    private func relayout(anchor: CanvasAnchor) {
        guard let layout = controller.layout else { return }
        refreshing = true
        canvas.setFrameSize(layout.contentSize)
        if let zoom = controller.targetZoom(viewport: contentView.frame.size) {
            magnification = zoom
            appliedZoom = magnification
        }
        scrollToRow(anchor)
        refreshing = false
        refresh()
    }

    /// Zoom aus Menü oder Tastatur, um die Mitte des Ausschnitts.
    private func applyZoom() {
        guard let zoom = controller.targetZoom(viewport: contentView.frame.size) else { return }
        refreshing = true
        let visible = documentVisibleRect
        setMagnification(zoom, centeredAt: NSPoint(x: visible.midX, y: visible.midY))
        appliedZoom = magnification
        refreshing = false
        refresh()
    }

    private func scrollToRow(_ anchor: CanvasAnchor) {
        guard let frame = controller.currentRowFrame else { return }
        let height = contentView.bounds.height
        let y: CGFloat
        switch anchor {
        case .top: y = frame.minY - TileLayout.margin
        case .bottom: y = frame.maxY + TileLayout.margin - height
        }
        contentView.scroll(to: NSPoint(x: contentView.bounds.minX, y: y))
        reflectScrolledClipView(contentView)
    }

    /// Größe des Dokuments und Zoom nachziehen, Ausschnitt an die Ebenen geben.
    func refresh() {
        guard !refreshing, let layout = controller.layout else { return }
        refreshing = true
        defer { refreshing = false }
        if canvas.frame.size != layout.contentSize { canvas.setFrameSize(layout.contentSize) }
        if !liveZoom, abs(magnification - appliedZoom) > 0.0005 {
            // Zoom ohne Live-Geste (etwa Doppeltippen mit zwei Fingern): fest übernehmen.
            appliedZoom = magnification
            controller.userZoomed(magnification)
        }
        if !liveZoom, controller.followsViewport,
            let zoom = controller.targetZoom(viewport: contentView.frame.size),
            abs(zoom - magnification) > 0.0005
        {
            // Seitenbreite und ganze Seite folgen dem Fenster, die Oberkante bleibt.
            let top = contentView.bounds.minY
            magnification = zoom
            appliedZoom = magnification
            contentView.scroll(to: NSPoint(x: contentView.bounds.minX, y: top))
            reflectScrolledClipView(contentView)
        }
        controller.viewportChanged(
            displayScale: displayScale, zoom: magnification, visible: documentVisibleRect,
            liveZoom: liveZoom)
    }

    // MARK: Blättern

    override var acceptsFirstResponder: Bool { true }

    override func keyDown(with event: NSEvent) {
        let modifiers = event.modifierFlags.intersection([.command, .option, .control])
        guard controller.isPaged, modifiers.isEmpty else { return super.keyDown(with: event) }
        switch event.specialKey {
        case .leftArrow?, .pageUp?: flip(by: -1, anchor: .top)
        case .rightArrow?, .pageDown?: flip(by: 1, anchor: .top)
        default:
            if event.charactersIgnoringModifiers == " " {
                flip(by: event.modifierFlags.contains(.shift) ? -1 : 1, anchor: .top)
            } else {
                super.keyDown(with: event)
            }
        }
    }

    override func scrollWheel(with event: NSEvent) {
        guard controller.isPaged else { return super.scrollWheel(with: event) }
        if event.phase.contains(.began) || event.phase.contains(.mayBegin) {
            gestureDistance = 0
            gestureFlipped = false
            ignoreMomentum = false
        }
        if !event.momentumPhase.isEmpty, ignoreMomentum { return }
        let dx = event.scrollingDeltaX
        let dy = event.scrollingDeltaY
        let vertical = abs(dy) >= abs(dx)
        let delta = vertical ? dy : dx
        guard delta != 0 else { return super.scrollWheel(with: event) }
        // Negativ heißt: der Inhalt wandert nach oben bzw. links, also vorwärts.
        let forward = delta < 0
        guard !hasRoom(forward: forward, vertical: vertical) else { return super.scrollWheel(with: event) }
        if event.hasPreciseScrollingDeltas {
            // Trackpad: einmal je Geste, Schwung danach zählt nicht.
            guard event.momentumPhase.isEmpty, !gestureFlipped else { return }
            if gestureDistance != 0, (gestureDistance < 0) != (delta < 0) { gestureDistance = 0 }
            gestureDistance += delta
            guard abs(gestureDistance) >= Self.flipDistance else { return }
            gestureFlipped = true
            ignoreMomentum = true
            flip(by: forward ? 1 : -1, anchor: forward || !vertical ? .top : .bottom)
        } else {
            let now = ProcessInfo.processInfo.systemUptime
            guard now - lastWheelFlip >= Self.wheelInterval else { return }
            lastWheelFlip = now
            flip(by: forward ? 1 : -1, anchor: forward || !vertical ? .top : .bottom)
        }
    }

    /// Ob in Richtung noch Platz zum Scrollen in der Seite ist.
    private func hasRoom(forward: Bool, vertical: Bool) -> Bool {
        let bounds = contentView.bounds
        let document = canvas.frame
        if vertical {
            return forward ? bounds.maxY < document.maxY - 0.5 : bounds.minY > document.minY + 0.5
        }
        return forward ? bounds.maxX < document.maxX - 0.5 : bounds.minX > document.minX + 0.5
    }

    private func flip(by delta: Int, anchor: CanvasAnchor) {
        guard controller.flip(by: delta) else { return }
        relayout(anchor: anchor)
    }
}

/// Clip-View, die ein Dokument zentriert, das kleiner ist als der sichtbare Bereich.
final class CenteringClipView: NSClipView {
    /// Ein Klick neben die Seite gibt der Scroll-Ansicht den Fokus zurück.
    override func mouseDown(with event: NSEvent) {
        if let scrollView = enclosingScrollView { window?.makeFirstResponder(scrollView) }
        super.mouseDown(with: event)
    }

    override func constrainBoundsRect(_ proposedBounds: NSRect) -> NSRect {
        var rect = super.constrainBoundsRect(proposedBounds)
        guard let document = documentView?.frame else { return rect }
        if rect.width > document.width { rect.origin.x = document.minX - (rect.width - document.width) / 2 }
        if rect.height > document.height {
            rect.origin.y = document.minY - (rect.height - document.height) / 2
        }
        return rect
    }
}

/// Gekippte Fläche des Dokuments: y wächst nach unten wie in TileLayout.
final class CanvasDocumentView: NSView {
    private let root: CALayer
    var onBackingChange: () -> Void = {}

    init(root: CALayer) {
        self.root = root
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(root)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        // AppKit kippt die Ebene einer gekippten Ansicht selbst; nur wenn nicht,
        // kippt die Wurzel, damit ihre Seiten oben links beginnen.
        if let layer {
            root.isGeometryFlipped = !layer.contentsAreFlipped()
        }
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        onBackingChange()
    }

    /// Ein Klick in die Seite gibt der Scroll-Ansicht den Fokus zurück, für die Tasten
    /// zum Blättern.
    override func mouseDown(with event: NSEvent) {
        if let scrollView = enclosingScrollView { window?.makeFirstResponder(scrollView) }
        super.mouseDown(with: event)
    }
}

#else
import UIKit

struct DocumentCanvas: UIViewRepresentable {
    let document: CoreDocument
    let settings: ViewSettings
    let onViewChange: (Int, CGFloat) -> Void
    let onUserZoom: (CGFloat) -> Void

    func makeCoordinator() -> CanvasController { CanvasController() }

    func makeUIView(context: Context) -> CanvasScrollView {
        let view = CanvasScrollView(controller: context.coordinator)
        updateUIView(view, context: context)
        return view
    }

    func updateUIView(_ view: CanvasScrollView, context: Context) {
        context.coordinator.onViewChange = onViewChange
        context.coordinator.onUserZoom = onUserZoom
        view.show(document, settings: settings)
    }
}

final class CanvasScrollView: UIScrollView, UIScrollViewDelegate {
    private let controller: CanvasController
    private let canvas = UIView()
    private let swipeGate = SwipeGate()
    private var refreshing = false
    private var liveZoom = false

    init(controller: CanvasController) {
        self.controller = controller
        super.init(frame: .zero)
        backgroundColor = .systemGroupedBackground
        alwaysBounceVertical = true
        showsHorizontalScrollIndicator = true
        minimumZoomScale = ViewSettings.zoomRange.lowerBound
        maximumZoomScale = ViewSettings.zoomRange.upperBound
        delegate = self
        canvas.layer.addSublayer(controller.tiled.root)
        addSubview(canvas)
        swipeGate.shouldBegin = { [weak self] in self?.canSwipe ?? false }
        for (direction, delta) in [(UISwipeGestureRecognizer.Direction.left, 1), (.right, -1)] {
            let swipe = UISwipeGestureRecognizer(target: self, action: delta > 0 ? #selector(swipeForward) : #selector(swipeBack))
            swipe.direction = direction
            swipe.delegate = swipeGate
            addGestureRecognizer(swipe)
        }
        registerForTraitChanges([UITraitDisplayScale.self]) { (view: CanvasScrollView, _) in
            view.setNeedsLayout()
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    /// Dokument und Einstellungen aus SwiftUI.
    func show(_ document: CoreDocument, settings: ViewSettings) {
        if controller.setDocument(document, settings: settings) {
            relayout(anchor: .top)
            if window != nil { becomeFirstResponder() }
            return
        }
        switch controller.apply(settings) {
        case .none: setNeedsLayout()
        case .layout: relayout(anchor: .top)
        case .zoom: applyZoom()
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        // Ohne Fokus kommen die Tasten zum Blättern nicht an.
        if window != nil { becomeFirstResponder() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        refresh()
    }

    // MARK: UIScrollViewDelegate

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { canvas }

    func scrollViewDidScroll(_ scrollView: UIScrollView) { refresh() }

    func scrollViewDidZoom(_ scrollView: UIScrollView) { refresh() }

    func scrollViewWillBeginZooming(_ scrollView: UIScrollView, with view: UIView?) {
        liveZoom = true
    }

    func scrollViewDidEndZooming(_ scrollView: UIScrollView, with view: UIView?, atScale scale: CGFloat) {
        liveZoom = false
        controller.userZoomed(zoomScale)
        controller.zoomSettled()
        refresh()
    }

    // MARK: Geometrie

    /// Einzüge des Systems (Leisten, sichere Bereiche) ohne die eigenen zum Zentrieren.
    private var systemInsets: UIEdgeInsets {
        let adjusted = adjustedContentInset
        return UIEdgeInsets(
            top: adjusted.top - contentInset.top, left: adjusted.left - contentInset.left,
            bottom: adjusted.bottom - contentInset.bottom, right: adjusted.right - contentInset.right)
    }

    /// Sichtbare Fläche ohne Leisten, in Bildschirmpunkten.
    private var viewport: CGSize {
        let insets = systemInsets
        return CGSize(
            width: max(0, bounds.width - insets.left - insets.right),
            height: max(0, bounds.height - insets.top - insets.bottom))
    }

    /// Größe der Leinwand in PDF-Punkten; Rahmen und contentSize folgen dem Zoom.
    private func setCanvasSize(_ size: CGSize) {
        guard canvas.bounds.size != size else { return }
        canvas.bounds = CGRect(origin: .zero, size: size)
        canvas.center = CGPoint(x: size.width * zoomScale / 2, y: size.height * zoomScale / 2)
        contentSize = CGSize(width: size.width * zoomScale, height: size.height * zoomScale)
    }

    /// Kleineren Inhalt mit Einzügen in die Mitte setzen.
    private func centerContent() {
        let available = viewport
        let x = max(0, (available.width - contentSize.width) / 2)
        let y = max(0, (available.height - contentSize.height) / 2)
        let insets = UIEdgeInsets(top: y, left: x, bottom: y, right: x)
        if contentInset != insets { contentInset = insets }
    }

    private func clampedOffset(_ offset: CGPoint) -> CGPoint {
        let insets = adjustedContentInset
        let minX = -insets.left
        let minY = -insets.top
        let maxX = max(minX, contentSize.width + insets.right - bounds.width)
        let maxY = max(minY, contentSize.height + insets.bottom - bounds.height)
        return CGPoint(x: min(max(offset.x, minX), maxX), y: min(max(offset.y, minY), maxY))
    }

    /// Größe, Zoom und Lage neu, etwa nach anderer Ansicht oder nach dem Blättern.
    private func relayout(anchor: CanvasAnchor) {
        guard let layout = controller.layout else { return }
        refreshing = true
        setCanvasSize(layout.contentSize)
        if let zoom = controller.targetZoom(viewport: viewport) { setZoomScale(zoom, animated: false) }
        centerContent()
        scrollToRow(anchor)
        refreshing = false
        refresh()
    }

    /// Zoom aus Menü oder Tastatur, um die Mitte des Ausschnitts.
    private func applyZoom() {
        guard let zoom = controller.targetZoom(viewport: viewport) else { return }
        refreshing = true
        let visible = convert(bounds, to: canvas)
        let center = CGPoint(x: visible.midX, y: visible.midY)
        setZoomScale(zoom, animated: false)
        centerContent()
        contentOffset = clampedOffset(
            CGPoint(x: center.x * zoomScale - bounds.width / 2, y: center.y * zoomScale - bounds.height / 2))
        refreshing = false
        refresh()
    }

    private func scrollToRow(_ anchor: CanvasAnchor) {
        guard let frame = controller.currentRowFrame else { return }
        let insets = adjustedContentInset
        let y: CGFloat
        switch anchor {
        case .top: y = (frame.minY - TileLayout.margin) * zoomScale - insets.top
        case .bottom: y = (frame.maxY + TileLayout.margin) * zoomScale + insets.bottom - bounds.height
        }
        contentOffset = clampedOffset(CGPoint(x: contentOffset.x, y: y))
    }

    private func refresh() {
        guard !refreshing, let layout = controller.layout else { return }
        refreshing = true
        defer { refreshing = false }
        setCanvasSize(layout.contentSize)
        if !liveZoom, controller.followsViewport, let zoom = controller.targetZoom(viewport: viewport),
            abs(zoom - zoomScale) > 0.0005
        {
            // Seitenbreite und ganze Seite folgen dem Fenster (Drehen), die Oberkante bleibt.
            let top = convert(bounds, to: canvas).minY + systemInsets.top / zoomScale
            setZoomScale(zoom, animated: false)
            centerContent()
            let y = max(0, top) * zoomScale - adjustedContentInset.top
            contentOffset = clampedOffset(CGPoint(x: contentOffset.x, y: y))
        }
        centerContent()
        controller.viewportChanged(
            displayScale: traitCollection.displayScale, zoom: zoomScale,
            visible: convert(bounds, to: canvas), liveZoom: liveZoom)
    }

    // MARK: Blättern

    override var canBecomeFirstResponder: Bool { true }

    override var keyCommands: [UIKeyCommand]? {
        guard controller.isPaged else { return super.keyCommands }
        let inputs: [(String, UIKeyModifierFlags)] = [
            (UIKeyCommand.inputLeftArrow, []), (UIKeyCommand.inputRightArrow, []),
            (UIKeyCommand.inputPageUp, []), (UIKeyCommand.inputPageDown, []),
            (" ", []), (" ", .shift),
        ]
        return inputs.map { input, flags in
            let command = UIKeyCommand(input: input, modifierFlags: flags, action: #selector(flipKey))
            command.wantsPriorityOverSystemBehavior = true
            return command
        }
    }

    @objc private func flipKey(_ command: UIKeyCommand) {
        switch command.input {
        case UIKeyCommand.inputLeftArrow, UIKeyCommand.inputPageUp: flip(by: -1)
        case " ": flip(by: command.modifierFlags.contains(.shift) ? -1 : 1)
        default: flip(by: 1)
        }
    }

    /// Wischen blättert nur, wenn der Inhalt in die Breite passt.
    private var canSwipe: Bool {
        controller.isPaged && contentSize.width <= viewport.width + 0.5
    }

    @objc private func swipeForward() { flip(by: 1) }

    @objc private func swipeBack() { flip(by: -1) }

    private func flip(by delta: Int) {
        guard controller.flip(by: delta) else { return }
        relayout(anchor: .top)
    }
}

/// Lässt das Wischen neben dem Scrollen zu, aber nur, wenn `shouldBegin` es erlaubt.
private final class SwipeGate: NSObject, UIGestureRecognizerDelegate {
    var shouldBegin: () -> Bool = { false }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        shouldBegin()
    }

    func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
    ) -> Bool {
        true
    }
}
#endif
