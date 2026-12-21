// Die Kachelansicht in SwiftUI: auf dem Mac ein NSScrollView, auf dem iPad ein
// UIScrollView, beide mit TiledDocumentLayer als Inhalt in PDF-Punkten; den Zoom
// übernimmt die Scroll-Ansicht (docs/app.md).
import SwiftUI

#if os(macOS)
import AppKit

struct DocumentCanvas: NSViewRepresentable {
    let document: any OpenedDocument
    let settings: ViewSettings
    let style: TileStyle
    /// Seite, an der ein neues Dokument beginnt; danach ohne Wirkung.
    var startPage = 0
    /// Ob die Hälfte die aktive ist: dann nimmt sie den Fokus für die Tasten zum Blättern.
    var isActive = true
    /// Jüngster Auftrag für Links, Zurück und Vorwärts; jede `id` wirkt einmal.
    let navigation: CanvasNavigation?
    let onViewChange: (Int, CGFloat) -> Void
    let onUserZoom: (CGFloat) -> Void
    /// Ob es Ziele für Zurück und Vorwärts gibt.
    let onHistoryChange: (Bool, Bool) -> Void
    /// Klick oder Tippen in eine Seite: erst für einen Link, dann für eine Markierung.
    let onTap: (CanvasTap) -> Void
    /// Klick oder Tippen in die Ansicht, macht die Hälfte zur aktiven.
    var onActivate: () -> Void = {}
    /// Warteschlange der Hälfte, geteilt mit den Miniaturen.
    let queue: TileRenderQueue
    /// Gemerkte Lesestelle, angewandt, wenn das Dokument neu ist; geht `startPage` vor.
    var start: (page: Int, offset: CGFloat)? = nil
    /// Markierte Stelle, etwa der Treffer der Suche, mit dem das Dokument geöffnet wurde.
    var highlight: PageHighlight? = nil
    /// Meldet die Lesestelle: Seite vorn im Ausschnitt und vordere Kante in ihr.
    var onPositionChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Die erste sichtbare Seite eines neuen Dokuments ist scharf (#52, docs/messwerte.md).
    var onFirstPageSharp: () -> Void = {}
    /// Markierungen und Auswahl der Hälfte (docs/app.md, Abschnitt „Markierungen“).
    var markups: [MarkupItem] = []
    var selection: TextSelection? = nil
    /// Ausgewählte Notiz, Textfeld oder Form mit Anfassern.
    var selectedShape: ShapeSelectionMark? = nil
    /// Zählt hoch, wenn die Engine Annotationen des PDFs ausgeblendet hat: alle Kacheln neu.
    var pdfRevision = 0
    /// Ob ein Werkzeug der Werkzeugleiste aktiv ist (Fadenkreuz auf dem Mac).
    var toolActive = false
    /// Stiftart und Farbe, solange die Freihand das Werkzeug ist (docs/app.md, Abschnitt „Freihand“).
    var inkStyle: MarkupModel.InkStyle? = nil
    /// Ein Strich der Freihand ist fertig: Seite und Strich in Punkten der Seite.
    var onInk: (Int, InkStroke) -> Void = { _, _ in }
    /// Hand oder Radierer, nach dem Werkzeug der Hälfte.
    var pointer: CanvasPointer = .normal
    /// Ein Zug des Radierers.
    var onErase: (CanvasEraseEvent) -> Void = { _ in }
    /// Verlauf des Fensters aus SwiftUI: Die Ansicht meldet ihn als Erstantworter, damit
    /// Menü Bearbeiten und Drei-Finger-Geste denselben Verlauf nehmen wie die Markierungen.
    var history: UndoManager? = nil
    /// Auswahl im Text durch Ziehen.
    var onSelect: (CanvasSelectionEvent) -> Void = { _ in }
    /// Ob ein Ziehen an Seite, Punkt, Toleranz und Zoom den Formen gilt; `anyShape` auf dem
    /// Mac, wo jede Form direkt gezogen wird.
    var claimsShapeDrag: (Int, CGPoint, CGFloat, CGFloat, Bool) -> Bool = { _, _, _, _, _ in false }
    /// Ziehen von Notizen, Textfeldern und Formen.
    var onShape: (CanvasShapeEvent) -> Void = { _ in }
    /// Rückschritt oder Entf: löscht die ausgewählte Form oder die Markierung mit offenem Menü;
    /// false ohne.
    var onDeleteKey: () -> Bool = { false }
    /// Rechtsklick (Mac) in eine Seite: öffnet das Menü einer Markierung.
    var onSecondaryClick: (CanvasTap) -> Void = { _ in }
    /// Die Ansicht hat sich bewegt (Scrollen, Zoom, Blättern).
    var onScroll: () -> Void = {}
    /// Kopieren (⌘C) aus der Ansicht.
    var onCopy: () -> Void = {}
    /// Ob Kopieren geht; false grau „Bearbeiten“ › „Kopieren“ aus und lässt ⌘C ins Leere
    /// gehen (PDF mit Kopierverbot, #284). Ohne Angabe gesperrt, damit eine Stelle, die den
    /// Wert vergisst, kein Kopierverbot aufhebt.
    var canCopy: () -> Bool = { false }
    /// Farben und Zustand für die Hilfstechnik (docs/barrierefreiheit.md).
    var accessibility = CanvasAccessibility()
    /// Was eine Hilfstechnik auf der Seite auslöst.
    var onAccessibility: (CanvasAccessibilityEvent) -> Void = { _ in }
    /// Verweis des Modells auf diese Ansicht, für Menü und Tasten.
    var geometry: CanvasGeometry? = nil
    /// ⇧ und Pfeil: die Auswahl im Text einen Schritt weiter.
    var onExtend: (CaretStep) -> Void = { _ in }
    var onMoveInsertion: (CaretStep) -> Void = { _ in }
    /// Eingabetaste: setzt das Werkzeug auf die Seite oder öffnet das Menü; false ohne Ziel.
    var onConfirm: () -> Bool = { false }
    var onEscape: () -> Bool = { false }
    /// Buchstabe eines Werkzeugs; false, wenn er keins ist.
    var onToolKey: (Character) -> Bool = { _ in false }

    func makeCoordinator() -> CanvasController { CanvasController(queue: queue) }

    /// Kennung der Kachelansicht für die Messläufe (`BenchTests.canvas(of:)`).
    static let accessibilityID = "document-canvas"

    /// Die Ansicht geht: das Blättern seit dem letzten Bericht ins Protokoll (#52).
    static func dismantleNSView(_ view: CanvasScrollView, coordinator: CanvasController) {
        coordinator.tiled.reportScrolling()
    }

    func makeNSView(context: Context) -> CanvasScrollView {
        let view = CanvasScrollView(controller: context.coordinator)
        // Für die Messläufe (#52), die genau diese Ansicht scrollen.
        view.setAccessibilityIdentifier(Self.accessibilityID)
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ view: CanvasScrollView, context: Context) {
        context.coordinator.onViewChange = onViewChange
        context.coordinator.onUserZoom = onUserZoom
        context.coordinator.onPositionChange = onPositionChange
        context.coordinator.tiled.onFirstPageSharp = onFirstPageSharp
        view.onActivate = onActivate
        view.isActive = isActive
        context.coordinator.onHistoryChange = onHistoryChange
        view.onTap = onTap
        view.onSelect = onSelect
        view.onSecondaryClick = onSecondaryClick
        view.onScroll = onScroll
        view.onCopy = onCopy
        view.canCopy = canCopy
        view.claimsShapeDrag = claimsShapeDrag
        view.onShape = onShape
        view.onDeleteKey = onDeleteKey
        view.toolActive = toolActive
        view.onInk = onInk
        view.inkStyle = inkStyle
        view.pointer = pointer
        view.onErase = onErase
        view.history = history
        view.onExtend = onExtend
        view.onMoveInsertion = onMoveInsertion
        view.onConfirm = onConfirm
        view.onEscape = onEscape
        view.onToolKey = onToolKey
        view.reader.onEvent = onAccessibility
        geometry?.source = view
        view.show(
            document, settings: settings, style: style, startPage: startPage, start: start,
            highlight: highlight, markups: markups, selection: selection, selectedShape: selectedShape,
            pdfRevision: pdfRevision, navigation: navigation)
        view.reader.update(markups: markups, selection: selection, state: accessibility)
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
    /// Seitentext und Annotationen für die Hilfstechnik.
    let reader = PageAccessibility()
    var onExtend: (CaretStep) -> Void = { _ in }
    var onMoveInsertion: (CaretStep) -> Void = { _ in }
    var onConfirm: () -> Bool = { false }
    var onEscape: () -> Bool = { false }
    var onToolKey: (Character) -> Bool = { _ in false }
    var onActivate: () -> Void = {}
    /// Die aktive Hälfte nimmt den Fokus, sobald sie es wird.
    /// Beginnt inaktiv, damit eine neue inaktive Hälfte beim Einhängen keinen Fokus nimmt;
    /// `DocumentCanvas` setzt den Wert vor dem Einhängen.
    var isActive = false {
        didSet {
            guard isActive != oldValue else { return }
            if isActive {
                window?.makeFirstResponder(self)
            } else if window?.firstResponder === self {
                // Die Tasten gehören der aktiven Hälfte, auch wenn sie keine Ansicht hat.
                window?.makeFirstResponder(nil)
            }
        }
    }
    /// Dokument für die Abfrage der Links unter dem Zeiger.
    private var document: (any OpenedDocument)?
    /// Zählt die Abfragen unter dem Zeiger; nur die jüngste setzt den Zeiger.
    private var hoverQuery = 0
    /// Prüft den Zeiger erst, wenn das Scrollen 150 ms ruht.
    private var cursorCheck: Task<Void, Never>?
    var onTap: (CanvasTap) -> Void = { _ in }
    var onSelect: (CanvasSelectionEvent) -> Void = { _ in }
    var onSecondaryClick: (CanvasTap) -> Void = { _ in }
    var onScroll: () -> Void = {}
    var onCopy: () -> Void = {}
    var canCopy: () -> Bool = { false }
    var claimsShapeDrag: (Int, CGPoint, CGFloat, CGFloat, Bool) -> Bool = { _, _, _, _, _ in false }
    var onShape: (CanvasShapeEvent) -> Void = { _ in }
    var onDeleteKey: () -> Bool = { false }
    /// Mit Werkzeug zeigt der Zeiger ein Fadenkreuz.
    var toolActive = false {
        didSet {
            guard toolActive != oldValue else { return }
            canvas.cursor = baseCursor
        }
    }
    /// Mit der Freihand zeichnet ein Ziehen einen Strich; der Zeiger zeigt ein Fadenkreuz.
    var inkStyle: MarkupModel.InkStyle? {
        didSet {
            guard inkStyle != oldValue else { return }
            canvas.cursor = baseCursor
            // Werkzeug mitten im Strich abgelegt (Escape): der Strich entfällt.
            if inkStyle == nil { cancelInk() }
        }
    }
    var onInk: (Int, InkStroke) -> Void = { _, _ in }
    /// Mit der Hand schiebt ein Ziehen die Seiten, mit dem Radierer radiert es.
    var pointer: CanvasPointer = .normal {
        didSet {
            guard pointer != oldValue else { return }
            canvas.cursor = baseCursor
        }
    }
    var onErase: (CanvasEraseEvent) -> Void = { _ in }
    weak var history: UndoManager?
    override var undoManager: UndoManager? { history ?? super.undoManager }
    private var drawsCrosshair: Bool { toolActive || inkStyle != nil || pointer == .eraser }
    /// Zeiger ohne Rücksicht auf Links und Text darunter.
    private var baseCursor: CanvasCursor {
        if pointer == .hand { return .hand }
        return drawsCrosshair ? .crosshair : .arrow
    }
    /// Wo das Ziehen mit der Hand begann, Punkt im Dokument.
    private var handStart: CGPoint?
    /// Seite, auf der der laufende Zug des Radierers begann.
    private var erasePage: Int?
    /// Der laufende Strich der Freihand: Seite, Stil, Punkte, Beginn; dazu, ob sein Bild
    /// neu entstehen muss, und der Takt des Bildschirms, der es höchstens einmal je Bild malt.
    private var ink: (page: Int, style: MarkupModel.InkStyle, points: [InkPoint], start: TimeInterval)?
    private var inkDirty = false
    private var inkLink: CADisplayLink?
    /// Zählt die Striche; nur der jüngste nimmt das Bild des laufenden Strichs wieder weg.
    private var inkSerial = 0
    /// Seite, auf der die laufende Auswahl begann.
    private var selectionPage: Int?
    /// Seite, auf der das laufende Ziehen einer Form begann.
    private var shapePage: Int?
    /// Wie weit neben Text das Ziehen noch eine Auswahl beginnt, in Bildschirmpunkten.
    private static let selectionTolerance: CGFloat = 3

    init(controller: CanvasController) {
        self.controller = controller
        canvas = CanvasDocumentView(root: controller.tiled.root)
        super.init(frame: .zero)
        reader.host = self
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
        canvas.accessibilityElements = { [weak self] in self?.reader.elements ?? [] }
        canvas.onBackingChange = { [weak self] in self?.refresh() }
        canvas.onClick = { [weak self] point in self?.clicked(at: point) }
        canvas.onHover = { [weak self] point in self?.hovered(at: point) }
        canvas.onDragBegan = { [weak self] point in self?.dragBegan(at: point) }
        canvas.onDragMoved = { [weak self] point in self?.dragMoved(to: point) }
        canvas.onDragEnded = { [weak self] point in self?.dragEnded(at: point) }
        canvas.onSecondaryClick = { [weak self] point in self?.secondaryClicked(at: point) ?? false }
        canvas.inkActive = { [weak self] in self?.inkStyle != nil }
        canvas.onInkBegan = { [weak self] point, time in self?.inkBegan(at: point, time: time) }
        canvas.onInkMoved = { [weak self] point, time in self?.inkMoved(to: point, time: time) }
        canvas.onInkEnded = { [weak self] point, time in self?.inkEnded(at: point, time: time) }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    /// Dokument, Einstellungen, Farben und der jüngste Auftrag zum Springen aus SwiftUI;
    /// `startPage` und die Lesestelle `start` (geht vor) gelten nur für ein neues Dokument.
    func show(
        _ document: any OpenedDocument, settings: ViewSettings, style: TileStyle, startPage: Int,
        start: (page: Int, offset: CGFloat)? = nil, highlight: PageHighlight? = nil,
        markups: [MarkupItem] = [], selection: TextSelection? = nil, selectedShape: ShapeSelectionMark? = nil,
        pdfRevision: Int = 0, navigation: CanvasNavigation?
    ) {
        // Nach einem neuen Dokument, das die Markierungen der Ebenen verwirft.
        defer {
            controller.setHighlight(highlight)
            controller.setMarkups(markups, selection: selection, selected: selectedShape)
            controller.setPDFRevision(pdfRevision)
        }
        if controller.setStyle(style) {
            backgroundColor = style.canvasColor.flatMap(NSColor.init(cgColor:)) ?? .underPageBackgroundColor
        }
        if controller.setDocument(document, settings: settings, page: startPage, start: start) {
            self.document = document
            reader.setDocument(document as? TextSelecting, pageCount: document.pageSizes.count)
            canvas.cursor = .arrow
            selectionPage = nil
            controller.skip(navigation)
            relayout(anchor: controller.startAnchor)
            if isActive { window?.makeFirstResponder(self) }
            return
        }
        let change = controller.apply(settings)
        if let navigation, let target = controller.perform(navigation) {
            relayout(to: target)
            return
        }
        switch change {
        case .none: refresh()
        case .layout: relayout(anchor: .top)
        case .zoom: applyZoom()
        }
    }

    /// Nach einem Sprung: Layout und Zoom wie beim Anordnen, dann an die Stelle.
    private func relayout(to target: CanvasLocation) {
        refreshing = true
        relayout(anchor: .top)
        if let point = controller.scrollPoint(for: target) {
            let bounds = contentView.bounds
            contentView.scroll(to: NSPoint(x: point.x ?? bounds.minX, y: point.y ?? bounds.minY))
            reflectScrolledClipView(contentView)
        }
        refreshing = false
        refresh()
    }

    // MARK: Links

    /// Ein einfacher Klick in eine Seite fragt nach einem Link genau an dieser Stelle,
    /// sonst nach einer Markierung dort.
    private func clicked(at point: CGPoint) {
        guard let tap = tap(at: point) else {
            // Daneben: eine Auswahl schließt.
            onSelect(.cancelled)
            return
        }
        onTap(tap)
    }

    /// Rechtsklick: das Menü einer Markierung dort; false ohne Seite.
    private func secondaryClicked(at point: CGPoint) -> Bool {
        guard let tap = tap(at: point) else { return false }
        onSecondaryClick(tap)
        return true
    }

    private func tap(at point: CGPoint) -> CanvasTap? {
        guard let hit = controller.layout?.page(at: point) else { return nil }
        return CanvasTap(
            page: hit.page, point: hit.point, linkTolerance: 0, markupTolerance: 2 / max(magnification, 0.01),
            generation: controller.viewGeneration, location: location(of: point), zoom: magnification)
    }

    /// Punkt in der Kachelansicht (oben links 0) zu einem Punkt des Dokuments.
    private func location(of documentPoint: CGPoint) -> CGPoint {
        let point = convert(documentPoint, from: canvas)
        return CGPoint(x: point.x, y: isFlipped ? point.y : bounds.height - point.y)
    }

    // MARK: Auswahl

    /// Ziehen mit Werkzeug, auf einer Form oder an einem Anfasser gilt den Formen, sonst
    /// der Auswahl im Text.
    private func dragBegan(at point: CGPoint) {
        if pointer == .hand {
            handStart = point
            return
        }
        guard let hit = controller.layout?.page(at: point) else {
            selectionPage = nil
            shapePage = nil
            erasePage = nil
            return
        }
        let zoom = max(magnification, 0.01)
        if pointer == .eraser {
            erasePage = hit.page
            onErase(.began(page: hit.page, point: hit.point, zoom: zoom))
            return
        }
        let tolerance = 2 / zoom
        if claimsShapeDrag(hit.page, hit.point, tolerance, zoom, true) {
            shapePage = hit.page
            onShape(.began(page: hit.page, point: hit.point, tolerance: tolerance, location: location(of: point), zoom: zoom))
            return
        }
        selectionPage = hit.page
        onSelect(.began(page: hit.page, point: hit.point, tolerance: Self.selectionTolerance / zoom))
    }

    private func dragMoved(to point: CGPoint) {
        if let start = handStart {
            // Die Stelle, an der das Ziehen begann, bleibt unter dem Zeiger.
            let origin = canvas.visibleRect.origin
            canvas.scroll(CGPoint(x: origin.x + start.x - point.x, y: origin.y + start.y - point.y))
            return
        }
        if let page = erasePage, let frame = controller.layout?.pageFrames[page] {
            onErase(.moved(point: CGPoint(x: point.x - frame.minX, y: point.y - frame.minY)))
            return
        }
        if let page = shapePage, let frame = controller.layout?.pageFrames[page] {
            onShape(.moved(point: CGPoint(x: point.x - frame.minX, y: point.y - frame.minY)))
            return
        }
        guard let page = selectionPage, let frame = controller.layout?.pageFrames[page] else { return }
        onSelect(.moved(point: CGPoint(x: point.x - frame.minX, y: point.y - frame.minY)))
    }

    private func dragEnded(at point: CGPoint) {
        if handStart != nil {
            handStart = nil
            return
        }
        if erasePage != nil {
            erasePage = nil
            onErase(.ended)
            return
        }
        if shapePage != nil {
            shapePage = nil
            onShape(.ended(location: location(of: point)))
            return
        }
        guard selectionPage != nil else { return }
        selectionPage = nil
        onSelect(.ended(location: location(of: point)))
    }

    @objc func copy(_ sender: Any?) {
        guard canCopy() else { return }
        onCopy()
    }

    // MARK: Freihand

    /// Punkt des Dokuments als Punkt der Seite `page`, auf der Seite gehalten.
    private func pagePoint(_ point: CGPoint, page: Int) -> CGPoint? {
        guard let frame = controller.layout?.pageFrames[page] else { return nil }
        return CGPoint(
            x: min(max(point.x - frame.minX, 0), frame.width), y: min(max(point.y - frame.minY, 0), frame.height))
    }

    /// Maus oder Trackpad setzt mit der Freihand auf: ein Strich beginnt, die Kacheln
    /// pausieren bis zum Loslassen. Maus und Trackpad haben keinen Druck: volle Breite.
    private func inkBegan(at point: CGPoint, time: TimeInterval) {
        // Ein zweites Aufsetzen ohne Loslassen (etwa nach einem Dialog) beginnt neu.
        cancelInk()
        guard let style = inkStyle, let hit = controller.layout?.page(at: point) else { return }
        inkSerial += 1
        let point = InkPoint(location: hit.point, pressure: 1, time: 0, azimuth: InkCodec.mouseAzimuth(style.tool))
        ink = (hit.page, style, [point], time)
        controller.tiled.pauseRendering()
        inkLink?.invalidate()
        let link = canvas.displayLink(target: self, selector: #selector(inkFrame))
        link.add(to: .main, forMode: .common)
        inkLink = link
        renderLiveInk()
    }

    private func inkMoved(to point: CGPoint, time: TimeInterval) {
        guard var current = ink, let location = pagePoint(point, page: current.page) else { return }
        current.points.append(
            InkPoint(
                location: location, pressure: 1, time: max(0, (time - current.start) * 1000),
                azimuth: InkCodec.mouseAzimuth(current.style.tool)))
        ink = current
        inkDirty = true
    }

    /// Bricht einen laufenden Strich ab: sein Bild geht, die Kacheln laufen weiter.
    private func cancelInk() {
        inkLink?.invalidate()
        inkLink = nil
        guard let current = ink else { return }
        ink = nil
        inkSerial += 1
        controller.tiled.setLiveInk(nil, page: current.page)
        controller.tiled.resumeRendering()
    }

    @objc private func inkFrame() {
        if inkDirty { renderLiveInk() }
    }

    /// Malt den laufenden Strich so, wie er gespeichert aussehen wird, in der Auflösung des
    /// Bildschirms.
    private func renderLiveInk() {
        inkDirty = false
        guard let ink else { return }
        let stroke = InkStroke(points: ink.points, width: ink.style.width, height: ink.style.width)
        let image = InkCodec.image(
            of: [stroke], tool: ink.style.tool, color: ink.style.color, scale: displayScale * max(magnification, 0.01))
        controller.tiled.setLiveInk(image, page: ink.page)
    }

    /// Losgelassen: der Strich geht an das Modell; sein Bild bleibt stehen, bis die Ebene
    /// der Markierungen ihn zeigt.
    private func inkEnded(at point: CGPoint, time: TimeInterval) {
        inkMoved(to: point, time: time)
        inkLink?.invalidate()
        inkLink = nil
        guard let current = ink else { return }
        ink = nil
        renderLiveInk(current)
        controller.tiled.resumeRendering()
        let serial = inkSerial
        let page = current.page
        controller.tiled.awaitInk(page: page) { [weak self] in
            guard let self, self.inkSerial == serial, self.ink == nil else { return }
            self.controller.tiled.setLiveInk(nil, page: page)
        }
        let stroke = InkStroke(
            points: InkCodec.thinned(current.points), width: current.style.width,
            height: current.style.width)
        onInk(page, stroke)
    }

    private func renderLiveInk(_ current: (page: Int, style: MarkupModel.InkStyle, points: [InkPoint], start: TimeInterval)) {
        ink = current
        renderLiveInk()
        ink = nil
    }

    /// Hand über einem Link, I-Balken über Text, sonst Pfeil, nach der jüngsten Abfrage.
    private func hovered(at point: CGPoint) {
        hoverQuery += 1
        let query = hoverQuery
        guard let document, let hit = controller.layout?.page(at: point) else {
            canvas.cursor = .arrow
            return
        }
        if drawsCrosshair || pointer == .hand {
            canvas.cursor = baseCursor
            return
        }
        Task { [weak self] in
            let link = await document.documentLink(page: hit.page, at: hit.point, tolerance: 0)
            var cursor: CanvasCursor = link != nil ? .link : .arrow
            if link == nil, let text = document as? TextSelecting,
                await text.textPosition(page: hit.page, at: hit.point, tolerance: 0) != nil
            {
                cursor = .text
            }
            guard let self, query == self.hoverQuery, document === self.document, !self.drawsCrosshair,
                self.pointer != .hand
            else { return }
            self.canvas.cursor = cursor
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // Ohne Fenster endet ein laufender Strich, sonst bliebe die Warteschlange pausiert.
        if window == nil { cancelInk() }
        // Ohne Fokus kommen die Tasten zum Blättern nicht an.
        if isActive { window?.makeFirstResponder(self) }
        refresh()
    }

    /// Klicks neben die Seite und solche, die die Seite weiterreicht, kommen über die
    /// Responder-Kette hier an; ein einfacher Klick in die Seite und die Freihand nicht, sie
    /// aktivieren die Hälfte über `becomeFirstResponder`.
    override func mouseDown(with event: NSEvent) {
        onActivate()
        super.mouseDown(with: event)
    }

    @objc private func viewportDidChange(_ note: Notification) {
        refresh()
        onScroll()
        // Scrollen oder ein Sprung schiebt anderes unter den Zeiger: Zeiger neu bestimmen,
        // aber erst, wenn das Scrollen ruht, damit die Abfragen nicht mit den Kacheln
        // um die Engine konkurrieren.
        cursorCheck?.cancel()
        cursorCheck = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled, let self, let window = self.window, window.isKeyWindow else { return }
            let point = self.canvas.convert(window.mouseLocationOutsideOfEventStream, from: nil)
            if self.canvas.visibleRect.contains(point) { self.hovered(at: point) }
        }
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
        let nested = refreshing
        refreshing = true
        canvas.setFrameSize(layout.contentSize)
        if let zoom = controller.targetZoom(viewport: contentView.frame.size) {
            magnification = zoom
            appliedZoom = magnification
        }
        scrollToRow(anchor)
        guard !nested else { return }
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
        let bounds = contentView.bounds
        let point: NSPoint
        switch anchor {
        case .top:
            // Horizontal an die linke Kante der Zeile, die Höhe bleibt.
            point =
                controller.axis == .horizontal
                ? NSPoint(x: frame.minX - TileLayout.margin, y: bounds.minY)
                : NSPoint(x: bounds.minX, y: frame.minY - TileLayout.margin)
        // Nur geblättert, also immer vertikal.
        case .bottom: point = NSPoint(x: bounds.minX, y: frame.maxY + TileLayout.margin - bounds.height)
        case .position(let page, let offset):
            scrollToPosition(page: page, offset: offset)
            return
        }
        contentView.scroll(to: point)
        reflectScrolledClipView(contentView)
    }

    /// Zur gemerkten Lesestelle, die vordere Kante entlang der Achse in Punkten der
    /// Clip-View, begrenzt auf das Dokument. Ohne Größe wendet der erste `refresh` mit
    /// Größe sie an.
    private func scrollToPosition(page: Int, offset: CGFloat) {
        let bounds = contentView.bounds
        guard bounds.width > 0, bounds.height > 0 else { return }
        if let edge = controller.leadingEdge(page: page, offset: offset) {
            let document = canvas.frame
            let point =
                switch controller.axis {
                case .vertical:
                    NSPoint(
                        x: bounds.minX,
                        y: min(max(edge, document.minY), max(document.minY, document.maxY - bounds.height)))
                case .horizontal:
                    NSPoint(
                        x: min(max(edge, document.minX), max(document.minX, document.maxX - bounds.width)),
                        y: bounds.minY)
                }
            contentView.scroll(to: point)
            reflectScrolledClipView(contentView)
        }
        controller.startApplied()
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
            // Seitenbreite und ganze Seite folgen dem Fenster, die vordere Kante entlang der
            // Achse bleibt (oben, horizontal links).
            let before = contentView.bounds.origin
            magnification = zoom
            appliedZoom = magnification
            let after = contentView.bounds.origin
            contentView.scroll(
                to: controller.axis == .horizontal
                    ? NSPoint(x: before.x, y: after.y) : NSPoint(x: after.x, y: before.y))
            reflectScrolledClipView(contentView)
        }
        if let start = controller.pendingStart { scrollToPosition(page: start.page, offset: start.offset) }
        // Die Stelle für Zurück ist der Ursprung der Clip-View, an den `scroll(to:)` geht.
        let visible = documentVisibleRect
        controller.readingInset = CGPoint(
            x: contentView.bounds.minX - visible.minX, y: contentView.bounds.minY - visible.minY)
        controller.viewportChanged(
            displayScale: displayScale, zoom: magnification, visible: visible,
            liveZoom: liveZoom)
        reader.changed()
    }

    // MARK: Blättern

    override var acceptsFirstResponder: Bool { true }

    /// `NSScrollView` lehnt den Fokus selbst ab (gibt ihn nur an eine Dokumentansicht weiter,
    /// die ihn annimmt); dann bekäme ihn das Fenster und keine Taste käme hier an (#208).
    /// Bekommt die inaktive Hälfte den Fokus (ein Klick in die Seite, der nicht bis
    /// `mouseDown` hier läuft, oder die Tabulatortaste), wird sie die aktive, damit die
    /// Tasten zur aktiven Hälfte gehören.
    override func becomeFirstResponder() -> Bool {
        if !isActive { onActivate() }
        return true
    }

    override func keyDown(with event: NSEvent) {
        // Escape schließt eine offene Notiz, sonst Auswahl und Menü, legt das Werkzeug ab und hebt die Auswahl einer
        // Form auf.
        if event.keyCode == 53 {
            if !onEscape() { onSelect(.cancelled) }
            return
        }
        // Rückschritt und Entf löschen die ausgewählte Form oder die Markierung mit offenem Menü.
        if event.keyCode == 51 || event.keyCode == 117, onDeleteKey() { return }
        if let step = caretStep(event) {
            onExtend(step)
            return
        }
        if let step = insertionStep(event) {
            onMoveInsertion(step)
            return
        }
        let modifiers = event.modifierFlags.intersection([.command, .option, .control])
        if modifiers.isEmpty, !event.modifierFlags.contains(.shift) {
            // Eingabetaste und Enter: Werkzeug setzen oder Menü öffnen.
            if event.keyCode == 36 || event.keyCode == 76, onConfirm() { return }
            if let key = event.charactersIgnoringModifiers?.first, key.isLetter, onToolKey(key) { return }
        }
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

    /// ⇧ mit Pfeil: die Auswahl zeichen- und zeilenweise, mit ⌥ dazu wortweise.
    private func caretStep(_ event: NSEvent) -> CaretStep? {
        let flags = event.modifierFlags
        guard flags.contains(.shift), flags.isDisjoint(with: [.command, .control]) else { return nil }
        let word = flags.contains(.option)
        switch event.specialKey {
        case .leftArrow?: return word ? .word(forward: false) : .character(forward: false)
        case .rightArrow?: return word ? .word(forward: true) : .character(forward: true)
        case .upArrow? where !word: return .line(down: false)
        case .downArrow? where !word: return .line(down: true)
        default: return nil
        }
    }

    /// ⌥ mit Pfeil: die Einfügestelle wort- und zeilenweise.
    private func insertionStep(_ event: NSEvent) -> CaretStep? {
        guard event.modifierFlags.intersection([.shift, .command, .control, .option]) == .option else { return nil }
        switch event.specialKey {
        case .leftArrow?: return .word(forward: false)
        case .rightArrow?: return .word(forward: true)
        case .upArrow?: return .line(down: false)
        case .downArrow?: return .line(down: true)
        default: return nil
        }
    }

    // MARK: Hilfstechnik

    /// Zeiger von VoiceOver und Prüfwerkzeugen: das Element unter dem Bildschirmpunkt. AppKit
    /// fragt nur im Hauptthread, auch wenn die Methoden dafür nicht ausgezeichnet sind.
    override func accessibilityHitTest(_ point: NSPoint) -> Any? {
        nonisolated(unsafe) var hit: NSAccessibilityElement?
        MainActor.assumeIsolated {
            guard let window else { return }
            let inside = contentView.convert(window.convertPoint(fromScreen: point), from: nil)
            if contentView.bounds.contains(inside) { hit = reader.element(at: point) }
        }
        return hit ?? super.accessibilityHitTest(point)
    }

    /// Mit dem Fokus der Tasten steht VoiceOver auf der Seite der Auswahl.
    override var accessibilityFocusedUIElement: Any? {
        nonisolated(unsafe) var focused: NSAccessibilityElement?
        MainActor.assumeIsolated { focused = reader.focusedElement }
        return focused ?? super.accessibilityFocusedUIElement
    }

    override func scrollWheel(with event: NSEvent) {
        if let sideways = sideways(event) { return super.scrollWheel(with: sideways) }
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

    /// Fortlaufend horizontal: Mausrad und senkrechte Trackpad-Geste scrollen seitwärts
    /// (nach unten heißt nach rechts), solange das Dokument in der Höhe ganz ins Fenster
    /// passt. Ergebnis ist eine Kopie von `event` mit getauschten Achsen, Phase und
    /// Schwungphase bleiben; nil, wenn das Ereignis unverändert gilt.
    private func sideways(_ event: NSEvent) -> NSEvent? {
        guard controller.axis == .horizontal,
            abs(event.scrollingDeltaY) > abs(event.scrollingDeltaX),
            canvas.frame.height <= contentView.bounds.height + 0.5,
            let copy = event.cgEvent?.copy()
        else { return nil }
        for (vertical, horizontal) in [
            (CGEventField.scrollWheelEventDeltaAxis1, CGEventField.scrollWheelEventDeltaAxis2),
            (.scrollWheelEventPointDeltaAxis1, .scrollWheelEventPointDeltaAxis2),
        ] {
            let dy = copy.getIntegerValueField(vertical)
            copy.setIntegerValueField(vertical, value: copy.getIntegerValueField(horizontal))
            copy.setIntegerValueField(horizontal, value: dy)
        }
        let fixedY = copy.getDoubleValueField(.scrollWheelEventFixedPtDeltaAxis1)
        copy.setDoubleValueField(
            .scrollWheelEventFixedPtDeltaAxis1, value: copy.getDoubleValueField(.scrollWheelEventFixedPtDeltaAxis2))
        copy.setDoubleValueField(.scrollWheelEventFixedPtDeltaAxis2, value: fixedY)
        return NSEvent(cgEvent: copy)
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

/// Zeiger über der Seite.
enum CanvasCursor: Equatable {
    case arrow
    case link
    case text
    /// Mit Werkzeug: Klick setzt, Ziehen zieht auf.
    case crosshair
    /// Mit der Hand: Ziehen schiebt die Seiten.
    case hand

    var nsCursor: NSCursor {
        switch self {
        case .arrow: .arrow
        case .link: .pointingHand
        case .text: .iBeam
        case .crosshair: .crosshair
        case .hand: .openHand
        }
    }
}

/// Gekippte Fläche des Dokuments: y wächst nach unten wie in TileLayout.
final class CanvasDocumentView: NSView {
    /// Weg in Punkten, ab dem ein Klick als Ziehen gilt und keinem Link folgt.
    private static let clickSlop: CGFloat = 3

    private let root: CALayer
    var onBackingChange: () -> Void = {}
    /// Seiten und Annotationen für die Hilfstechnik (`PageAccessibility`).
    var accessibilityElements: () -> [NSAccessibilityElement] = { [] }
    /// Einfacher Klick ohne Ziehen, Punkt im Dokument.
    var onClick: (CGPoint) -> Void = { _ in }
    /// Der Zeiger bewegt sich über dem Dokument, Punkt im Dokument.
    var onHover: (CGPoint) -> Void = { _ in }
    /// Ziehen ab dem Punkt des Klicks, weiter und zu Ende, Punkte im Dokument.
    var onDragBegan: (CGPoint) -> Void = { _ in }
    var onDragMoved: (CGPoint) -> Void = { _ in }
    var onDragEnded: (CGPoint) -> Void = { _ in }
    /// Rechtsklick, Punkt im Dokument; false, wenn er nichts bewirkt.
    var onSecondaryClick: (CGPoint) -> Bool = { _ in false }
    /// Ob die Freihand das Werkzeug ist: dann zeichnet die Maus, Punkte im Dokument mit der
    /// Zeit des Ereignisses.
    var inkActive: () -> Bool = { false }
    var onInkBegan: (CGPoint, TimeInterval) -> Void = { _, _ in }
    var onInkMoved: (CGPoint, TimeInterval) -> Void = { _, _ in }
    var onInkEnded: (CGPoint, TimeInterval) -> Void = { _, _ in }
    /// Ob gerade ein Strich der Freihand läuft.
    private var inking = false
    /// Zeiger über der Seite: Hand über einem Link, I-Balken über Text, sonst Pfeil.
    var cursor: CanvasCursor = .arrow {
        didSet {
            guard cursor != oldValue else { return }
            cursor.nsCursor.set()
        }
    }
    private var mouseDownPoint: CGPoint?
    /// Ob gerade gezogen wird (Auswahl im Text).
    private var dragging = false

    init(root: CALayer) {
        self.root = root
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(root)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    override var isFlipped: Bool { true }

    override func accessibilityChildren() -> [Any]? { accessibilityElements() }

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

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas where area.owner === self { removeTrackingArea(area) }
        addTrackingArea(
            NSTrackingArea(
                rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .cursorUpdate, .activeInKeyWindow, .inVisibleRect],
                owner: self))
    }

    override func mouseMoved(with event: NSEvent) {
        onHover(convert(event.locationInWindow, from: nil))
    }

    override func mouseExited(with event: NSEvent) {
        // Eine noch laufende Abfrage setzt den Zeiger danach nicht mehr.
        onHover(CGPoint(x: CGFloat.nan, y: CGFloat.nan))
    }

    override func cursorUpdate(with event: NSEvent) {
        cursor.nsCursor.set()
    }

    /// Ein Klick in die Seite gibt der Scroll-Ansicht den Fokus zurück, für die Tasten
    /// zum Blättern.
    override func mouseDown(with event: NSEvent) {
        let plain = event.modifierFlags.intersection([.command, .option, .control]).isEmpty
        dragging = false
        if plain, inkActive() {
            if let scrollView = enclosingScrollView { window?.makeFirstResponder(scrollView) }
            inking = true
            mouseDownPoint = nil
            onInkBegan(convert(event.locationInWindow, from: nil), event.timestamp)
            return
        }
        mouseDownPoint = event.clickCount == 1 && plain ? convert(event.locationInWindow, from: nil) : nil
        if let scrollView = enclosingScrollView { window?.makeFirstResponder(scrollView) }
        // Ein einfacher Klick bleibt hier, damit kein Responder darüber das Loslassen
        // abfängt; den Fokus hat die Scroll-Ansicht schon.
        guard mouseDownPoint == nil else { return }
        super.mouseDown(with: event)
    }

    /// Ziehen ab einem einfachen Klick wählt Text aus, sobald es die Schwelle überschreitet.
    override func mouseDragged(with event: NSEvent) {
        if inking {
            autoscroll(with: event)
            onInkMoved(convert(event.locationInWindow, from: nil), event.timestamp)
            return
        }
        guard let start = mouseDownPoint else { return super.mouseDragged(with: event) }
        let point = convert(event.locationInWindow, from: nil)
        if !dragging {
            let zoom = enclosingScrollView?.magnification ?? 1
            guard hypot(point.x - start.x, point.y - start.y) * zoom >= Self.clickSlop else { return }
            dragging = true
            onDragBegan(start)
        }
        autoscroll(with: event)
        onDragMoved(convert(event.locationInWindow, from: nil))
    }

    override func rightMouseDown(with event: NSEvent) {
        // Das Menü einer Markierung wählt sie aus; ihre Tasten gehören dann dieser Hälfte.
        if let scrollView = enclosingScrollView { window?.makeFirstResponder(scrollView) }
        if !onSecondaryClick(convert(event.locationInWindow, from: nil)) { super.rightMouseDown(with: event) }
    }

    /// Ein einfacher Klick ohne Ziehen folgt dem Link an der Stelle.
    override func mouseUp(with event: NSEvent) {
        if inking {
            inking = false
            onInkEnded(convert(event.locationInWindow, from: nil), event.timestamp)
            return
        }
        super.mouseUp(with: event)
        if dragging {
            dragging = false
            mouseDownPoint = nil
            onDragEnded(convert(event.locationInWindow, from: nil))
            return
        }
        guard let start = mouseDownPoint, event.clickCount == 1 else { return }
        mouseDownPoint = nil
        let point = convert(event.locationInWindow, from: nil)
        // Weg im Bildschirm, nicht im Dokument: beim Zoom bleibt die Schwelle gleich.
        let zoom = enclosingScrollView?.magnification ?? 1
        guard hypot(point.x - start.x, point.y - start.y) * zoom < Self.clickSlop else { return }
        onClick(point)
    }
}

#else
import UIKit

struct DocumentCanvas: UIViewRepresentable {
    let document: any OpenedDocument
    let settings: ViewSettings
    let style: TileStyle
    /// Seite, an der ein neues Dokument beginnt; danach ohne Wirkung.
    var startPage = 0
    /// Ob die Hälfte die aktive ist: dann nimmt sie den Fokus für die Tasten zum Blättern.
    var isActive = true
    /// Jüngster Auftrag für Links, Zurück und Vorwärts; jede `id` wirkt einmal.
    let navigation: CanvasNavigation?
    let onViewChange: (Int, CGFloat) -> Void
    let onUserZoom: (CGFloat) -> Void
    /// Ob es Ziele für Zurück und Vorwärts gibt.
    let onHistoryChange: (Bool, Bool) -> Void
    /// Klick oder Tippen in eine Seite: erst für einen Link, dann für eine Markierung.
    let onTap: (CanvasTap) -> Void
    /// Klick oder Tippen in die Ansicht, macht die Hälfte zur aktiven.
    var onActivate: () -> Void = {}
    /// Warteschlange der Hälfte, geteilt mit den Miniaturen.
    let queue: TileRenderQueue
    /// Gemerkte Lesestelle, angewandt, wenn das Dokument neu ist; geht `startPage` vor.
    var start: (page: Int, offset: CGFloat)? = nil
    /// Markierte Stelle, etwa der Treffer der Suche, mit dem das Dokument geöffnet wurde.
    var highlight: PageHighlight? = nil
    /// Meldet die Lesestelle: Seite vorn im Ausschnitt und vordere Kante in ihr.
    var onPositionChange: (Int, CGFloat) -> Void = { _, _ in }
    /// Die erste sichtbare Seite eines neuen Dokuments ist scharf (#52, docs/messwerte.md).
    var onFirstPageSharp: () -> Void = {}
    /// Markierungen und Auswahl der Hälfte (docs/app.md, Abschnitt „Markierungen“).
    var markups: [MarkupItem] = []
    var selection: TextSelection? = nil
    /// Ausgewählte Notiz, Textfeld oder Form mit Anfassern.
    var selectedShape: ShapeSelectionMark? = nil
    /// Zählt hoch, wenn die Engine Annotationen des PDFs ausgeblendet hat: alle Kacheln neu.
    var pdfRevision = 0
    /// Ob ein Werkzeug der Werkzeugleiste aktiv ist (Fadenkreuz auf dem Mac).
    var toolActive = false
    /// Stiftart und Farbe, solange die Freihand das Werkzeug ist (docs/app.md, Abschnitt „Freihand“).
    var inkStyle: MarkupModel.InkStyle? = nil
    /// Ein Strich der Freihand ist fertig: Seite und Strich in Punkten der Seite.
    var onInk: (Int, InkStroke) -> Void = { _, _ in }
    /// Hand oder Radierer, nach dem Werkzeug der Hälfte.
    var pointer: CanvasPointer = .normal
    /// Ein Zug des Radierers.
    var onErase: (CanvasEraseEvent) -> Void = { _ in }
    /// Verlauf des Fensters aus SwiftUI: Die Ansicht meldet ihn als Erstantworter, damit
    /// Menü Bearbeiten und Drei-Finger-Geste denselben Verlauf nehmen wie die Markierungen.
    var history: UndoManager? = nil
    /// Auswahl im Text durch Ziehen.
    var onSelect: (CanvasSelectionEvent) -> Void = { _ in }
    /// Ob ein Ziehen an Seite, Punkt, Toleranz und Zoom den Formen gilt; `anyShape` auf dem
    /// Mac, wo jede Form direkt gezogen wird.
    var claimsShapeDrag: (Int, CGPoint, CGFloat, CGFloat, Bool) -> Bool = { _, _, _, _, _ in false }
    /// Ziehen von Notizen, Textfeldern und Formen.
    var onShape: (CanvasShapeEvent) -> Void = { _ in }
    /// Rückschritt oder Entf: löscht die ausgewählte Form oder die Markierung mit offenem Menü;
    /// false ohne.
    var onDeleteKey: () -> Bool = { false }
    /// Rechtsklick (Mac) in eine Seite: öffnet das Menü einer Markierung.
    var onSecondaryClick: (CanvasTap) -> Void = { _ in }
    /// Die Ansicht hat sich bewegt (Scrollen, Zoom, Blättern).
    var onScroll: () -> Void = {}
    /// Kopieren (⌘C) aus der Ansicht.
    var onCopy: () -> Void = {}
    /// Ob Kopieren geht; false grau „Bearbeiten“ › „Kopieren“ aus und lässt ⌘C ins Leere
    /// gehen (PDF mit Kopierverbot, #284). Ohne Angabe gesperrt, damit eine Stelle, die den
    /// Wert vergisst, kein Kopierverbot aufhebt.
    var canCopy: () -> Bool = { false }
    /// Farben und Zustand für die Hilfstechnik (docs/barrierefreiheit.md).
    var accessibility = CanvasAccessibility()
    /// Was eine Hilfstechnik auf der Seite auslöst.
    var onAccessibility: (CanvasAccessibilityEvent) -> Void = { _ in }
    /// Verweis des Modells auf diese Ansicht, für Menü und Tasten.
    var geometry: CanvasGeometry? = nil
    /// ⇧ und Pfeil: die Auswahl im Text einen Schritt weiter.
    var onExtend: (CaretStep) -> Void = { _ in }
    var onMoveInsertion: (CaretStep) -> Void = { _ in }
    /// Eingabetaste: setzt das Werkzeug auf die Seite oder öffnet das Menü; false ohne Ziel.
    var onConfirm: () -> Bool = { false }
    var onEscape: () -> Bool = { false }
    /// Buchstabe eines Werkzeugs; false, wenn er keins ist.
    var onToolKey: (Character) -> Bool = { _ in false }

    func makeCoordinator() -> CanvasController { CanvasController(queue: queue) }

    /// Kennung der Kachelansicht für die Messläufe (`BenchTests.canvas(of:)`).
    static let accessibilityID = "document-canvas"

    /// Die Ansicht geht: das Blättern seit dem letzten Bericht ins Protokoll (#52).
    static func dismantleUIView(_ view: CanvasScrollView, coordinator: CanvasController) {
        coordinator.tiled.reportScrolling()
    }

    func makeUIView(context: Context) -> CanvasScrollView {
        let view = CanvasScrollView(controller: context.coordinator)
        // Für die Messläufe (#52), die genau diese Ansicht scrollen.
        view.accessibilityIdentifier = Self.accessibilityID
        updateUIView(view, context: context)
        return view
    }

    func updateUIView(_ view: CanvasScrollView, context: Context) {
        context.coordinator.onViewChange = onViewChange
        context.coordinator.onUserZoom = onUserZoom
        context.coordinator.onPositionChange = onPositionChange
        context.coordinator.tiled.onFirstPageSharp = onFirstPageSharp
        view.onActivate = onActivate
        view.isActive = isActive
        context.coordinator.onHistoryChange = onHistoryChange
        view.onTap = onTap
        view.onSelect = onSelect
        view.onSecondaryClick = onSecondaryClick
        view.onScroll = onScroll
        view.onCopy = onCopy
        view.canCopy = canCopy
        view.claimsShapeDrag = claimsShapeDrag
        view.onShape = onShape
        view.onDeleteKey = onDeleteKey
        view.toolActive = toolActive
        view.onInk = onInk
        view.inkStyle = inkStyle
        view.pointer = pointer
        view.onErase = onErase
        view.history = history
        view.onExtend = onExtend
        view.onMoveInsertion = onMoveInsertion
        view.onConfirm = onConfirm
        view.onEscape = onEscape
        view.onToolKey = onToolKey
        view.reader.onEvent = onAccessibility
        geometry?.source = view
        view.show(
            document, settings: settings, style: style, startPage: startPage, start: start,
            highlight: highlight, markups: markups, selection: selection, selectedShape: selectedShape,
            pdfRevision: pdfRevision, navigation: navigation)
        view.reader.update(markups: markups, selection: selection, state: accessibility)
    }
}

final class CanvasScrollView: UIScrollView, UIScrollViewDelegate {
    private let controller: CanvasController
    private let canvas = CanvasContentView()
    private let swipeGate = SwipeGate()
    private let tapGate = TapGate()
    private var refreshing = false
    private var liveZoom = false
    /// Seitentext und Annotationen für die Hilfstechnik.
    let reader = PageAccessibility()
    var onExtend: (CaretStep) -> Void = { _ in }
    var onMoveInsertion: (CaretStep) -> Void = { _ in }
    var onConfirm: () -> Bool = { false }
    var onEscape: () -> Bool = { false }
    var onToolKey: (Character) -> Bool = { _ in false }
    var onActivate: () -> Void = {}
    /// Die aktive Hälfte nimmt den Fokus, sobald sie es wird.
    /// Beginnt inaktiv, damit eine neue inaktive Hälfte beim Einhängen keinen Fokus nimmt;
    /// `DocumentCanvas` setzt den Wert vor dem Einhängen.
    var isActive = false {
        didSet {
            guard isActive != oldValue else { return }
            if isActive {
                if window != nil { becomeFirstResponder() }
            } else if isFirstResponder {
                // Die Tasten gehören der aktiven Hälfte, auch wenn sie keine Ansicht hat.
                resignFirstResponder()
            }
        }
    }
    /// Tippen in eine Seite: erst für einen Link, dann für eine Markierung.
    var onTap: (CanvasTap) -> Void = { _ in }
    var onSelect: (CanvasSelectionEvent) -> Void = { _ in }
    var onSecondaryClick: (CanvasTap) -> Void = { _ in }
    var onScroll: () -> Void = {}
    var onCopy: () -> Void = {}
    var canCopy: () -> Bool = { false }
    var claimsShapeDrag: (Int, CGPoint, CGFloat, CGFloat, Bool) -> Bool = { _, _, _, _, _ in false }
    var onShape: (CanvasShapeEvent) -> Void = { _ in }
    var onDeleteKey: () -> Bool = { false }
    /// Mit Werkzeug zieht ein Finger eine Annotation auf, statt zu blättern.
    var toolActive = false
    /// Mit der Freihand zeichnet der Stift auf je einer Fläche von PencilKit je Seite; die
    /// übrigen Gesten nehmen dann nur den Finger.
    var inkStyle: MarkupModel.InkStyle? {
        didSet {
            guard inkStyle != oldValue else { return }
            inkCapture.style = inkStyle
            updateTouchTypes()
            setNeedsLayout()
        }
    }
    /// Mit dem Radierer radiert der Stift, der Finger scrollt weiter.
    var pointer: CanvasPointer = .normal {
        didSet {
            guard pointer != oldValue else { return }
            erasePan.isEnabled = pointer == .eraser
            eraseTap.isEnabled = pointer == .eraser
            if pointer != .eraser, erasePage != nil {
                erasePage = nil
                onErase(.cancelled)
            }
            updateTouchTypes()
        }
    }
    var onErase: (CanvasEraseEvent) -> Void = { _ in }
    weak var history: UndoManager?
    override var undoManager: UndoManager? { history ?? super.undoManager }
    /// Zug des Radierers, nur mit dem Pencil; ein Tippen mit dem Pencil ist ein kurzer Zug.
    private let erasePan = UIPanGestureRecognizer()
    private let eraseTap = UITapGestureRecognizer()
    /// Seite, auf der der laufende Zug des Radierers begann.
    private var erasePage: Int?

    /// Gehört der Stift der Freihand oder dem Radierer, nehmen die übrigen Gesten nur den Finger.
    private func updateTouchTypes() {
        let pencil = inkStyle != nil || pointer == .eraser
        let types = pencil ? [NSNumber(value: UITouch.TouchType.direct.rawValue)] : nil
        for recognizer in fingerGestures {
            let id = ObjectIdentifier(recognizer)
            if originalTouchTypes[id] == nil { originalTouchTypes[id] = recognizer.allowedTouchTypes }
            recognizer.allowedTouchTypes = types ?? originalTouchTypes[id] ?? recognizer.allowedTouchTypes
        }
    }
    var onInk: (Int, InkStroke) -> Void = { _, _ in } {
        didSet { inkCapture.onInk = { [weak self] page, stroke in self?.onInk(page, stroke) } }
    }
    private lazy var inkCapture = InkCapture(tiled: controller.tiled, host: canvas)
    /// Gesten, die mit der Freihand nur den Finger nehmen, und ihre Arten von Berührung davor.
    private var fingerGestures: [UIGestureRecognizer] {
        var recognizers = (gestureRecognizers ?? []) + (canvas.gestureRecognizers ?? [])
        if let pinch = pinchGestureRecognizer { recognizers.append(pinch) }
        return recognizers.filter { $0 !== erasePan && $0 !== eraseTap }
    }
    private var originalTouchTypes: [ObjectIdentifier: [NSNumber]] = [:]
    /// Seite, auf der die laufende Auswahl begann.
    private var selectionPage: Int?
    /// Seite, auf der das laufende Ziehen einer Form begann.
    private var shapePage: Int?
    private let shapeGate = ShapeGate()
    private let pressGate = ShapeGate()
    /// Tippen und Auswahl suchen bis 6 Bildschirmpunkte daneben.
    private static let touchTolerance: CGFloat = 6

    init(controller: CanvasController) {
        self.controller = controller
        super.init(frame: .zero)
        reader.host = self
        reader.container = canvas
        canvas.provider = { [weak self] in
            guard let self else { return [] }
            return self.reader.elements(turnsPages: self.controller.isPaged)
        }
        backgroundColor = .systemGroupedBackground
        alwaysBounceVertical = true
        showsHorizontalScrollIndicator = true
        minimumZoomScale = ViewSettings.zoomRange.lowerBound
        maximumZoomScale = ViewSettings.zoomRange.upperBound
        delegate = self
        canvas.layer.addSublayer(controller.tiled.root)
        addSubview(canvas)
        // Nicht mit Werkzeug und nicht, während ein Finger eine Form zieht.
        swipeGate.shouldBegin = { [weak self] in
            guard let self else { return false }
            return self.canSwipe && !self.toolActive && self.shapePage == nil
        }
        for (direction, delta) in [(UISwipeGestureRecognizer.Direction.left, 1), (.right, -1)] {
            let swipe = UISwipeGestureRecognizer(target: self, action: delta > 0 ? #selector(swipeForward) : #selector(swipeBack))
            swipe.direction = direction
            swipe.delegate = swipeGate
            addGestureRecognizer(swipe)
        }
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped))
        // Ein Tippen, das einen Schwung anhält, folgt keinem Link.
        tapGate.shouldReceive = { [weak self] in
            guard let self else { return false }
            return !self.isDecelerating && !self.isDragging
        }
        tap.delegate = tapGate
        canvas.addGestureRecognizer(tap)
        // Langes Drücken und Ziehen wählt Text aus, ohne Anfasser.
        let press = UILongPressGestureRecognizer(target: self, action: #selector(pressed))
        press.minimumPressDuration = 0.3
        // Nicht mit Werkzeug und nicht auf der ausgewählten Form: dort zieht der Finger sie.
        pressGate.shouldBegin = { [weak self] recognizer in
            guard let self else { return false }
            guard !self.toolActive else { return false }
            guard let hit = self.controller.layout?.page(at: recognizer.location(in: self.canvas)) else { return true }
            return !self.claimsShapeDrag(hit.page, hit.point, Self.touchTolerance / self.zoomScale, self.zoomScale, false)
        }
        press.delegate = pressGate
        canvas.addGestureRecognizer(press)
        // Ein Finger zieht eine Form nur mit Werkzeug oder an der ausgewählten Form und ihren
        // Anfassern; sonst scrollt er wie immer.
        let shapePan = UIPanGestureRecognizer(target: self, action: #selector(shapePanned))
        shapePan.maximumNumberOfTouches = 1
        shapeGate.shouldBegin = { [weak self] recognizer in self?.shapePanShouldBegin(recognizer) ?? false }
        shapePan.delegate = shapeGate
        canvas.addGestureRecognizer(shapePan)
        registerForTraitChanges([UITraitDisplayScale.self]) { (view: CanvasScrollView, _) in
            view.setNeedsLayout()
        }
        // Der Radierer nimmt nur den Pencil; aus, solange er nicht das Werkzeug ist.
        erasePan.addTarget(self, action: #selector(erased))
        erasePan.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.pencil.rawValue)]
        erasePan.maximumNumberOfTouches = 1
        erasePan.isEnabled = false
        canvas.addGestureRecognizer(erasePan)
        eraseTap.addTarget(self, action: #selector(eraseTapped))
        eraseTap.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.pencil.rawValue)]
        eraseTap.isEnabled = false
        canvas.addGestureRecognizer(eraseTap)
        // Tippen macht die Hälfte zur aktiven, ohne Scrollen und Wischen zu stören.
        let activation = UITapGestureRecognizer(target: self, action: #selector(activated))
        activation.cancelsTouchesInView = false
        addGestureRecognizer(activation)
    }

    @objc private func activated() { onActivate() }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    /// Dokument, Einstellungen, Farben und der jüngste Auftrag zum Springen aus SwiftUI;
    /// `startPage` und die Lesestelle `start` (geht vor) gelten nur für ein neues Dokument.
    func show(
        _ document: any OpenedDocument, settings: ViewSettings, style: TileStyle, startPage: Int,
        start: (page: Int, offset: CGFloat)? = nil, highlight: PageHighlight? = nil,
        markups: [MarkupItem] = [], selection: TextSelection? = nil, selectedShape: ShapeSelectionMark? = nil,
        pdfRevision: Int = 0, navigation: CanvasNavigation?
    ) {
        // Nach einem neuen Dokument, das die Markierungen der Ebenen verwirft.
        defer {
            controller.setHighlight(highlight)
            controller.setMarkups(markups, selection: selection, selected: selectedShape)
            controller.setPDFRevision(pdfRevision)
        }
        if controller.setStyle(style) {
            backgroundColor = style.canvasColor.map(UIColor.init(cgColor:)) ?? .systemGroupedBackground
        }
        if controller.setDocument(document, settings: settings, page: startPage, start: start) {
            reader.setDocument(document as? TextSelecting, pageCount: document.pageSizes.count)
            controller.skip(navigation)
            relayout(anchor: controller.startAnchor)
            if isActive, window != nil { becomeFirstResponder() }
            return
        }
        let change = controller.apply(settings)
        if let navigation, let target = controller.perform(navigation) {
            relayout(to: target)
            return
        }
        switch change {
        case .none: setNeedsLayout()
        case .layout: relayout(anchor: .top)
        case .zoom: applyZoom()
        }
    }

    /// Tippen in eine Seite fragt nach einem Link in der Nähe: 6 Bildschirmpunkte, in
    /// Punkte des Dokuments umgerechnet; ohne Link nach einer Markierung dort.
    @objc private func tapped(_ recognizer: UITapGestureRecognizer) {
        guard recognizer.state == .ended else { return }
        guard let hit = controller.layout?.page(at: recognizer.location(in: canvas)) else {
            onSelect(.cancelled)
            return
        }
        let tolerance = Self.touchTolerance / zoomScale
        onTap(
            CanvasTap(
                page: hit.page, point: hit.point, linkTolerance: tolerance, markupTolerance: tolerance,
                generation: controller.viewGeneration, location: visibleLocation(recognizer), zoom: zoomScale))
    }

    /// Wo der Finger aufsetzte: der Punkt der Geste ohne den Weg bis zu ihrem Beginn.
    private func startPoint(_ recognizer: UIPanGestureRecognizer) -> CGPoint {
        let point = recognizer.location(in: canvas)
        let moved = recognizer.translation(in: canvas)
        return CGPoint(x: point.x - moved.x, y: point.y - moved.y)
    }

    private func shapePanShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
        guard let pan = recognizer as? UIPanGestureRecognizer, pan.numberOfTouches <= 1,
            let hit = controller.layout?.page(at: startPoint(pan))
        else { return false }
        return claimsShapeDrag(hit.page, hit.point, Self.touchTolerance / zoomScale, zoomScale, false)
    }

    /// Ein Finger, der eine Form zieht, scrollt nicht; zwei Finger scrollen immer.
    override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        if gestureRecognizer === panGestureRecognizer, shapePage != nil || shapePanShouldBegin(panGestureRecognizer) {
            return false
        }
        return super.gestureRecognizerShouldBegin(gestureRecognizer)
    }

    @objc private func shapePanned(_ recognizer: UIPanGestureRecognizer) {
        switch recognizer.state {
        case .began:
            guard let hit = controller.layout?.page(at: startPoint(recognizer)) else { return }
            shapePage = hit.page
            let start = startPoint(recognizer)
            let view = convert(start, from: canvas)
            onShape(
                .began(
                    page: hit.page, point: hit.point, tolerance: Self.touchTolerance / zoomScale,
                    location: CGPoint(x: view.x - bounds.minX, y: view.y - bounds.minY), zoom: zoomScale))
            fallthrough
        case .changed:
            guard let page = shapePage, let frame = controller.layout?.pageFrames[page] else { return }
            let point = recognizer.location(in: canvas)
            onShape(.moved(point: CGPoint(x: point.x - frame.minX, y: point.y - frame.minY)))
        case .ended:
            guard shapePage != nil else { return }
            shapePage = nil
            onShape(.ended(location: visibleLocation(recognizer)))
        case .cancelled, .failed:
            guard shapePage != nil else { return }
            shapePage = nil
            onShape(.cancelled)
        default:
            break
        }
    }

    @objc private func eraseTapped(_ recognizer: UITapGestureRecognizer) {
        guard recognizer.state == .ended, erasePage == nil,
            let hit = controller.layout?.page(at: recognizer.location(in: canvas))
        else { return }
        onErase(.began(page: hit.page, point: hit.point, zoom: zoomScale))
        onErase(.ended)
    }

    @objc private func erased(_ recognizer: UIPanGestureRecognizer) {
        switch recognizer.state {
        case .began:
            guard let hit = controller.layout?.page(at: startPoint(recognizer)) else { return }
            erasePage = hit.page
            onErase(.began(page: hit.page, point: hit.point, zoom: zoomScale))
            fallthrough
        case .changed:
            guard let page = erasePage, let frame = controller.layout?.pageFrames[page] else { return }
            let point = recognizer.location(in: canvas)
            onErase(.moved(point: CGPoint(x: point.x - frame.minX, y: point.y - frame.minY)))
        case .ended:
            guard erasePage != nil else { return }
            erasePage = nil
            onErase(.ended)
        case .cancelled, .failed:
            guard erasePage != nil else { return }
            erasePage = nil
            onErase(.cancelled)
        default:
            break
        }
    }

    /// Punkt der Geste in der Kachelansicht, oben links 0.
    private func visibleLocation(_ recognizer: UIGestureRecognizer) -> CGPoint {
        let point = recognizer.location(in: self)
        return CGPoint(x: point.x - bounds.minX, y: point.y - bounds.minY)
    }

    @objc private func pressed(_ recognizer: UILongPressGestureRecognizer) {
        let point = recognizer.location(in: canvas)
        switch recognizer.state {
        case .began:
            guard let hit = controller.layout?.page(at: point) else { return }
            selectionPage = hit.page
            onSelect(.began(page: hit.page, point: hit.point, tolerance: Self.touchTolerance / zoomScale))
        case .changed:
            guard let page = selectionPage, let frame = controller.layout?.pageFrames[page] else { return }
            onSelect(.moved(point: CGPoint(x: point.x - frame.minX, y: point.y - frame.minY)))
        case .ended:
            guard selectionPage != nil else { return }
            selectionPage = nil
            onSelect(.ended(location: visibleLocation(recognizer)))
        case .cancelled, .failed:
            guard selectionPage != nil else { return }
            selectionPage = nil
            onSelect(.cancelled)
        default:
            break
        }
    }

    override func copy(_ sender: Any?) {
        guard canCopy() else { return }
        onCopy()
    }

    /// „Kopieren“ im Menü und per ⌘C nur, wenn das PDF es erlaubt (#284).
    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(copy(_:)) { return canCopy() }
        return super.canPerformAction(action, withSender: sender)
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        // Ohne Fenster gehen die Zeichenflächen, sonst bliebe die Warteschlange pausiert.
        if window == nil { inkCapture.removeAll() }
        // Ohne Fokus kommen die Tasten zum Blättern nicht an.
        if isActive, window != nil { becomeFirstResponder() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        refresh()
    }

    // MARK: UIScrollViewDelegate

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { canvas }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        refresh()
        onScroll()
    }

    func scrollViewDidZoom(_ scrollView: UIScrollView) {
        refresh()
        onScroll()
    }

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
        let nested = refreshing
        refreshing = true
        alwaysBounceVertical = layout.axis == .vertical
        alwaysBounceHorizontal = layout.axis == .horizontal
        setCanvasSize(layout.contentSize)
        if let zoom = controller.targetZoom(viewport: viewport) { setZoomScale(zoom, animated: false) }
        centerContent()
        scrollToRow(anchor)
        guard !nested else { return }
        refreshing = false
        refresh()
    }

    /// Nach einem Sprung: Layout und Zoom wie beim Anordnen, dann an die Stelle, oben
    /// links unter den Leisten.
    private func relayout(to target: CanvasLocation) {
        refreshing = true
        relayout(anchor: .top)
        if let point = controller.scrollPoint(for: target) {
            let insets = adjustedContentInset
            contentOffset = clampedOffset(
                CGPoint(
                    x: point.x.map { $0 * zoomScale - insets.left } ?? contentOffset.x,
                    y: point.y.map { $0 * zoomScale - insets.top } ?? contentOffset.y))
        }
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
        let target: CGPoint
        switch anchor {
        case .top:
            // Horizontal an die linke Kante der Zeile, die Höhe bleibt.
            target =
                controller.axis == .horizontal
                ? CGPoint(x: (frame.minX - TileLayout.margin) * zoomScale - insets.left, y: contentOffset.y)
                : CGPoint(x: contentOffset.x, y: (frame.minY - TileLayout.margin) * zoomScale - insets.top)
        // Nur geblättert, also immer vertikal.
        case .bottom:
            target = CGPoint(
                x: contentOffset.x, y: (frame.maxY + TileLayout.margin) * zoomScale + insets.bottom - bounds.height)
        case .position(let page, let offset):
            scrollToPosition(page: page, offset: offset)
            return
        }
        contentOffset = clampedOffset(target)
    }

    /// Zur gemerkten Lesestelle unter den Leisten (horizontal neben ihnen), begrenzt auf
    /// den Inhalt. Ohne Größe wendet der erste `refresh` mit Größe sie an.
    private func scrollToPosition(page: Int, offset: CGFloat) {
        guard bounds.width > 0, bounds.height > 0 else { return }
        if let edge = controller.leadingEdge(page: page, offset: offset) {
            let insets = adjustedContentInset
            contentOffset = clampedOffset(
                controller.axis == .horizontal
                    ? CGPoint(x: edge * zoomScale - insets.left, y: contentOffset.y)
                    : CGPoint(x: contentOffset.x, y: edge * zoomScale - insets.top))
        }
        controller.startApplied()
    }

    private func refresh() {
        guard !refreshing, let layout = controller.layout else { return }
        refreshing = true
        defer { refreshing = false }
        setCanvasSize(layout.contentSize)
        if !liveZoom, controller.followsViewport, let zoom = controller.targetZoom(viewport: viewport),
            abs(zoom - zoomScale) > 0.0005
        {
            // Seitenbreite und ganze Seite folgen dem Fenster (Drehen), die vordere Kante
            // entlang der Achse bleibt (oben, horizontal links).
            let visible = convert(bounds, to: canvas)
            let insets = systemInsets
            let top = visible.minY + insets.top / zoomScale
            let left = visible.minX + insets.left / zoomScale
            setZoomScale(zoom, animated: false)
            centerContent()
            let adjusted = adjustedContentInset
            contentOffset = clampedOffset(
                controller.axis == .horizontal
                    ? CGPoint(x: max(0, left) * zoomScale - adjusted.left, y: contentOffset.y)
                    : CGPoint(x: contentOffset.x, y: max(0, top) * zoomScale - adjusted.top))
        }
        centerContent()
        if let start = controller.pendingStart { scrollToPosition(page: start.page, offset: start.offset) }
        let insets = systemInsets
        controller.readingInset = CGPoint(x: insets.left / zoomScale, y: insets.top / zoomScale)
        controller.viewportChanged(
            displayScale: traitCollection.displayScale, zoom: zoomScale,
            visible: convert(bounds, to: canvas), liveZoom: liveZoom)
        reader.changed()
        if inkCapture.isActive {
            inkCapture.update(
                layout: layout, visible: convert(bounds, to: canvas), zoom: zoomScale,
                displayScale: traitCollection.displayScale, liveZoom: liveZoom)
        }
    }

    // MARK: Blättern

    override var canBecomeFirstResponder: Bool { true }

    override var keyCommands: [UIKeyCommand]? {
        pagingCommands + editingCommands + (super.keyCommands ?? [])
    }

    /// Auswahl, Bestätigen, Schließen, Löschen und die Buchstaben der Werkzeuge. Sie gelten
    /// nur, solange die Seite den Fokus hat, nicht beim Tippen in einem Feld.
    private var editingCommands: [UIKeyCommand] {
        var commands: [UIKeyCommand] = []
        func add(_ input: String, _ flags: UIKeyModifierFlags, _ action: Selector, title: String? = nil) {
            let command = UIKeyCommand(input: input, modifierFlags: flags, action: action)
            command.wantsPriorityOverSystemBehavior = true
            command.discoverabilityTitle = title
            commands.append(command)
        }
        for input in [
            UIKeyCommand.inputLeftArrow, UIKeyCommand.inputRightArrow, UIKeyCommand.inputUpArrow, UIKeyCommand.inputDownArrow,
        ] {
            add(input, .shift, #selector(extendKey))
            add(input, .alternate, #selector(insertionKey))
        }
        for input in [UIKeyCommand.inputLeftArrow, UIKeyCommand.inputRightArrow] {
            add(input, [.shift, .alternate], #selector(extendKey))
        }
        add("\r", [], #selector(confirmKey))
        add(UIKeyCommand.inputEscape, [], #selector(cancelKey))
        add("\u{8}", [], #selector(deleteKey))
        add(UIKeyCommand.inputDelete, [], #selector(deleteKey))
        for key in ToolKey.all { add(String(key.key).lowercased(), [], #selector(toolKey), title: ToolLabel.of(key.tool).0) }
        return commands
    }

    @objc private func extendKey(_ command: UIKeyCommand) {
        let word = command.modifierFlags.contains(.alternate)
        switch command.input {
        case UIKeyCommand.inputLeftArrow: onExtend(word ? .word(forward: false) : .character(forward: false))
        case UIKeyCommand.inputRightArrow: onExtend(word ? .word(forward: true) : .character(forward: true))
        case UIKeyCommand.inputUpArrow: onExtend(.line(down: false))
        default: onExtend(.line(down: true))
        }
    }

    @objc private func insertionKey(_ command: UIKeyCommand) {
        switch command.input {
        case UIKeyCommand.inputLeftArrow: onMoveInsertion(.word(forward: false))
        case UIKeyCommand.inputRightArrow: onMoveInsertion(.word(forward: true))
        case UIKeyCommand.inputUpArrow: onMoveInsertion(.line(down: false))
        default: onMoveInsertion(.line(down: true))
        }
    }

    @objc private func confirmKey() { _ = onConfirm() }

    /// Escape kommt hier vor dem Schließen-Knopf einer offenen Notiz an und schließt sie zuerst.
    @objc private func cancelKey() {
        if !onEscape() { onSelect(.cancelled) }
    }

    @objc private func deleteKey() { _ = onDeleteKey() }

    @objc private func toolKey(_ command: UIKeyCommand) {
        if let key = command.input?.first { _ = onToolKey(key) }
    }

    // MARK: Hilfstechnik

    /// VoiceOver blättert: mit drei Fingern oder beim Vorlesen am Ende der Seite. Gemeldet wird
    /// erst mit dem Text der neuen Seite, damit das Vorlesen dort weitergeht.
    override func accessibilityScroll(_ direction: UIAccessibilityScrollDirection) -> Bool {
        guard controller.isPaged else { return super.accessibilityScroll(direction) }
        let delta: Int
        switch direction {
        case .left, .next, .up: delta = 1
        case .right, .previous, .down: delta = -1
        default: return super.accessibilityScroll(direction)
        }
        guard controller.flip(by: delta) else { return false }
        relayout(anchor: .top)
        let page = controller.currentPage
        Task { [reader] in
            await reader.load(reader.host?.readablePages ?? [])
            UIAccessibility.post(notification: .pageScrolled, argument: reader.pageLabel(page))
        }
        return true
    }

    private var pagingCommands: [UIKeyCommand] {
        guard controller.isPaged else { return [] }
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

/// Lässt das Tippen auf einen Link nur zu, wenn `shouldReceive` es erlaubt.
private final class TapGate: NSObject, UIGestureRecognizerDelegate {
    var shouldReceive: () -> Bool = { true }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        shouldReceive()
    }
}

/// Lässt eine Geste nur zu, wenn `shouldBegin` es erlaubt (Ziehen einer Form, langes
/// Drücken zum Auswählen).
private final class ShapeGate: NSObject, UIGestureRecognizerDelegate {
    var shouldBegin: (UIGestureRecognizer) -> Bool = { _ in false }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        shouldBegin(gestureRecognizer)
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

#if os(iOS)
/// Inhalt der Scroll-Ansicht; seine Elemente für VoiceOver liefert `PageAccessibility`.
final class CanvasContentView: UIView {
    var provider: () -> [UIAccessibilityElement] = { [] }

    override var isAccessibilityElement: Bool {
        get { false }
        set {}
    }

    override var accessibilityElements: [Any]? {
        get { provider() }
        set {}
    }
}
#endif

/// Was Menü, Tasten und Hilfstechnik von der Ansicht brauchen, auf beiden Plattformen.
extension CanvasScrollView: CanvasGeometrySource, PageAccessibility.Host {
    var visiblePart: (page: Int, rect: CGRect)? { controller.visiblePart }
    var readablePages: [Int] { controller.readablePages }
    func pageFrame(_ page: Int) -> CGRect? { controller.layout?.pageFrames[page] }
    func isVisible(_ page: Int) -> Bool { controller.isVisible(page) }

    func turnPage(by delta: Int) {
        guard controller.turn(by: delta) else { return }
        relayout(anchor: .top)
    }

    func reveal(page: Int, rect: CGRect) {
        guard let frame = pageFrame(page) else { return }
        reveal(rect.offsetBy(dx: frame.minX, dy: frame.minY))
    }

    /// Abstand zum Rand des Ausschnitts beim Hereinscrollen, in Punkten des Dokuments.
    private static let revealMargin: CGFloat = 24

    #if os(macOS)
    var currentZoom: CGFloat { max(magnification, 0.01) }

    func location(page: Int, point: CGPoint) -> CGPoint? {
        pageFrame(page).map { location(of: CGPoint(x: $0.minX + point.x, y: $0.minY + point.y)) }
    }

    func reveal(_ rect: CGRect) {
        guard !canvas.visibleRect.contains(rect) else { return }
        canvas.scrollToVisible(rect.insetBy(dx: -Self.revealMargin, dy: -Self.revealMargin).intersection(canvas.bounds))
    }

    /// Erst im nächsten Durchlauf: Das schließende Feld gibt seinen Fokus noch selbst ab.
    func takeFocusBack() {
        Task { [weak self] in
            guard let self, self.isActive, let window = self.window else { return }
            if window.firstResponder is NSText || window.firstResponder is NSTableView { return }
            window.makeFirstResponder(self)
        }
    }

    var hasKeyFocus: Bool { window?.firstResponder === self }
    func takeKeyFocus() { window?.makeFirstResponder(self) }

    func screenRect(_ rect: CGRect) -> CGRect {
        guard let window else { return .zero }
        return window.convertToScreen(canvas.convert(rect, to: nil))
    }

    func documentPoint(_ point: CGPoint) -> CGPoint {
        guard let window else { return .zero }
        return canvas.convert(window.convertPoint(fromScreen: point), from: nil)
    }

    func elementsChanged() {
        NSAccessibility.post(element: self, notification: .layoutChanged)
    }
    #else
    var currentZoom: CGFloat { max(zoomScale, 0.01) }

    func location(page: Int, point: CGPoint) -> CGPoint? {
        guard let frame = pageFrame(page) else { return nil }
        let place = convert(CGPoint(x: frame.minX + point.x, y: frame.minY + point.y), from: canvas)
        return CGPoint(x: place.x - bounds.minX, y: place.y - bounds.minY)
    }

    func reveal(_ rect: CGRect) {
        let target = convert(rect.insetBy(dx: -Self.revealMargin, dy: -Self.revealMargin), from: canvas)
        let shown = bounds.inset(by: systemInsets)
        guard !shown.contains(convert(rect, from: canvas)), shown.width > 0, shown.height > 0 else { return }
        var offset = contentOffset
        // Breiter oder höher als der Ausschnitt: sein Anfang.
        if target.minX < shown.minX || target.width > shown.width {
            offset.x += target.minX - shown.minX
        } else if target.maxX > shown.maxX {
            offset.x += target.maxX - shown.maxX
        }
        if target.minY < shown.minY || target.height > shown.height {
            offset.y += target.minY - shown.minY
        } else if target.maxY > shown.maxY {
            offset.y += target.maxY - shown.maxY
        }
        contentOffset = clampedOffset(offset)
    }

    func takeFocusBack() {
        Task { [weak self] in
            guard let self, self.isActive, let window = self.window, !Self.isTyping(in: window) else { return }
            self.becomeFirstResponder()
        }
    }

    /// Ob ein Textfeld in `view` den Fokus hat.
    private static func isTyping(in view: UIView) -> Bool {
        (view.isFirstResponder && view is any UITextInput) || view.subviews.contains(where: isTyping)
    }

    var hasKeyFocus: Bool { isFirstResponder }
    func takeKeyFocus() { becomeFirstResponder() }
    func screenRect(_ rect: CGRect) -> CGRect { rect }
    func documentPoint(_ point: CGPoint) -> CGPoint { point }

    func elementsChanged() {
        UIAccessibility.post(notification: .layoutChanged, argument: nil)
    }
    #endif
}

#if os(macOS)
extension CanvasScrollView: NSMenuItemValidation {
    /// „Bearbeiten“ › „Kopieren“ grau, wenn das PDF das Kopieren verbietet (#284).
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        if menuItem.action == #selector(copy(_:)) { return canCopy() }
        return true
    }
}
#endif
