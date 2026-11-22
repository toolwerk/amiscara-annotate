// Modus „Kacheln“: die Kachelansicht der App in einer Scroll-Ansicht mit Zoom, je
// Seite im Vorlauf eine PencilKit-Fläche darüber (docs/spikes/stift.md).
import PencilKit
import UIKit

final class PageCanvasView: UIScrollView, UIScrollViewDelegate {
    static let maximumZoom: CGFloat = 4

    let tiled = TiledDocumentLayer()
    /// Zeichnung je Seite in Punkten bei Zoom 1 (Skala `drawingScale`).
    private(set) var drawings: [Int: PKDrawing] = [:]
    /// Layout-Skala, in der `drawings` vorliegen; 0 ohne Dokument.
    private(set) var drawingScale: CGFloat = 0
    private(set) var layout: TileLayout?

    private let monitor: FrameMonitor
    private let content = UIView()
    private var document: CoreDocument?
    private var overlays: [Int: PageOverlay] = [:]
    private var baseWidth: CGFloat = 0
    private var refreshing = false

    init(monitor: FrameMonitor) {
        self.monitor = monitor
        super.init(frame: .zero)
        backgroundColor = .systemGroupedBackground
        alwaysBounceVertical = true
        showsHorizontalScrollIndicator = false
        delaysContentTouches = false
        minimumZoomScale = 1
        maximumZoomScale = Self.maximumZoom
        delegate = self
        // Scrollen und Zoomen nur mit dem Finger, der Stift zeichnet.
        let direct = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        panGestureRecognizer.allowedTouchTypes = direct
        pinchGestureRecognizer?.allowedTouchTypes = direct
        content.layer.addSublayer(tiled.root)
        addSubview(content)
        registerForTraitChanges([UITraitDisplayScale.self]) { (view: PageCanvasView, _) in
            view.setNeedsLayout()
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    // MARK: Dokument und Zeichnungen

    func setDocument(_ document: CoreDocument?) {
        setZoomScale(1, animated: false)
        applyInkScale()
        self.document = document
        tiled.setDocument(document)
        for overlay in overlays.values { overlay.removeFromSuperview() }
        overlays = [:]
        drawings = [:]
        drawingScale = 0
        layout = nil
        baseWidth = 0
        content.frame = .zero
        contentSize = .zero
        contentOffset = CGPoint(x: 0, y: -adjustedContentInset.top)
        setNeedsLayout()
    }

    /// Ersetzt alle Zeichnungen (in Punkten bei Zoom 1 und `drawingScale`).
    func replaceDrawings(_ next: [Int: PKDrawing]) {
        drawings = next
        for (index, overlay) in overlays {
            overlay.canvas.drawing = next[index] ?? PKDrawing()
        }
    }

    func clearDrawings() {
        replaceDrawings([:])
    }

    /// Seite unter der Mitte des Ausschnitts.
    var currentPage: Int? {
        layout?.currentPage(visible: convert(bounds, to: content))
    }

    // MARK: Scroll-Ansicht

    override func layoutSubviews() {
        super.layoutSubviews()
        refresh()
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        refresh()
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? {
        content
    }

    func scrollViewDidZoom(_ scrollView: UIScrollView) {
        refresh()
    }

    func scrollViewDidEndZooming(_ scrollView: UIScrollView, with view: UIView?, atScale scale: CGFloat) {
        applyInkScale()
    }

    private func refresh() {
        guard !refreshing, let document else { return }
        refreshing = true
        defer { refreshing = false }
        let width = bounds.width
        guard width > 0 else { return }
        let displayScale = traitCollection.displayScale
        if width != baseWidth, zoomScale != 1 {
            // Neue Breite (Drehen) nur bei Zoom 1 übernehmen, sonst stimmt der Rahmen nicht.
            setZoomScale(1, animated: false)
            applyInkScale()
        }
        let height = TileLayout(pageSizes: document.pageSizes, width: width, displayScale: displayScale)
            .contentHeight
        let size = CGSize(width: width, height: height)
        if content.bounds.size != size {
            baseWidth = width
            content.frame = CGRect(origin: .zero, size: size)
            contentSize = size
        }
        // Breite bei Zoom 1 und Ausschnitt in Punkten des Inhalts: die Kacheln werden
        // beim Zoomen nur vergrößert, scharfer Zoom kommt mit #10.
        let visible = convert(bounds, to: content)
        guard let layout = tiled.update(width: width, displayScale: displayScale, visible: visible)
        else { return }
        self.layout = layout
        rescaleDrawings(to: layout.layoutScale)
        updateOverlays(layout: layout, visible: visible)
    }

    /// Neue Breite: Zeichnungen über den Hin- und Rückweg auf die neue Skala bringen.
    private func rescaleDrawings(to scale: CGFloat) {
        // Ohne Platz (Skala 0) bleibt die bisherige Skala, damit später richtig umgerechnet wird.
        guard scale > 0 else { return }
        defer { drawingScale = scale }
        guard drawingScale > 0, drawingScale != scale else { return }
        let old = drawingScale
        let next = drawings.mapValues { drawing in
            StrokeCodec.decode(
                StrokeCodec.encode(drawing, layoutScale: old), layoutScale: scale, fidelity: .full)
        }
        drawingScale = scale
        replaceDrawings(next)
    }

    /// Je Seite im Vorlauf (sichtbar plus eine halbe Höhe) eine Zeichenfläche.
    private func updateOverlays(layout: TileLayout, visible: CGRect) {
        let area = visible.insetBy(dx: 0, dy: -visible.height / 2)
        let shown = Set(layout.pages(in: area))
        for (index, overlay) in overlays where !shown.contains(index) {
            drawings[index] = overlay.canvas.drawing
            overlay.removeFromSuperview()
            overlays[index] = nil
        }
        for index in shown.sorted() {
            let overlay = overlays[index] ?? makeOverlay(index)
            let frame = layout.pageFrames[index]
            if overlay.frame != frame { overlay.frame = frame }
        }
    }

    private func makeOverlay(_ index: Int) -> PageOverlay {
        let overlay = PageOverlay(
            began: { [weak monitor] in monitor?.begin(.tiles) },
            ended: { [weak monitor] in monitor?.end() },
            changed: { [weak self] drawing in self?.drawings[index] = drawing })
        overlay.canvas.drawing = drawings[index] ?? PKDrawing()
        content.addSubview(overlay)
        overlays[index] = overlay
        overlay.setInkScale(zoomScale * traitCollection.displayScale)
        return overlay
    }

    /// Nach dem Zoomen zeichnet PencilKit in der Auflösung des Zooms.
    private func applyInkScale() {
        let scale = zoomScale * traitCollection.displayScale
        for overlay in overlays.values { overlay.setInkScale(scale) }
    }
}

/// Eine Seite: Raster und durchsichtige Zeichenfläche, Striche enden am Seitenrand.
final class PageOverlay: UIView {
    let canvas = PKCanvasView()
    private let grid = GridLayer()
    private var canvasDelegate: CanvasDelegate?
    private var inkScale: CGFloat?

    init(began: @escaping () -> Void, ended: @escaping () -> Void, changed: @escaping (PKDrawing) -> Void) {
        super.init(frame: .zero)
        // Vor jedem Strich die Skala erneut setzen: PencilKit legt intern neue Ansichten an.
        canvasDelegate = CanvasDelegate(
            began: { [weak self] in
                self?.reapplyInkScale()
                began()
            },
            ended: ended, changed: changed)
        clipsToBounds = true
        backgroundColor = .clear
        isOpaque = false
        layer.addSublayer(grid)
        SpikeInk.configure(canvas)
        canvas.delegate = canvasDelegate
        addSubview(canvas)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    override func layoutSubviews() {
        super.layoutSubviews()
        grid.update(size: bounds.size)
        canvas.frame = bounds
    }

    func setInkScale(_ scale: CGFloat) {
        inkScale = scale
        Self.setScale(scale, on: canvas)
    }

    private func reapplyInkScale() {
        if let inkScale { Self.setScale(inkScale, on: canvas) }
    }

    private static func setScale(_ scale: CGFloat, on view: UIView) {
        // Nur bei neuem Wert, damit der Beginn eines Strichs keine Arbeit macht.
        if view.contentScaleFactor != scale { view.contentScaleFactor = scale }
        for subview in view.subviews { setScale(scale, on: subview) }
    }
}
