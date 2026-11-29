// Freihand auf dem iPad: je Seite im Vorlauf eine durchsichtige Zeichenfläche von PencilKit
// im gezoomten Inhalt, nur für den Stift und nur mit dem Freihand-Werkzeug (docs/app.md,
// Abschnitt „Freihand“; docs/spikes/stift.md). Die Fläche nimmt nur den laufenden Strich auf:
// Nach dem Abheben geht er an das Modell und verschwindet, sobald die Ebene der Markierungen
// ihn zeigt. Ein späterer Ausweg bei zu viel Latenz ändert nur diese Datei.
#if os(iOS)
import PencilKit
import UIKit

@MainActor
final class InkCapture: NSObject, PKCanvasViewDelegate {
    /// Stiftart und Farbe; nil nimmt alle Zeichenflächen weg.
    var style: MarkupModel.InkStyle? {
        didSet {
            guard style != oldValue else { return }
            if style == nil {
                removeAll()
            } else {
                for canvas in canvases.values { configure(canvas) }
            }
        }
    }
    /// Ein Strich ist fertig: Seite und Strich in Punkten der Seite.
    var onInk: (Int, InkStroke) -> Void = { _, _ in }

    private let tiled: TiledDocumentLayer
    private weak var host: UIView?
    private var canvases: [Int: PKCanvasView] = [:]
    /// Striche je Fläche, die schon gemeldet sind; Änderungen darunter sind eigene.
    private var reported: [ObjectIdentifier: Int] = [:]
    /// Striche je Fläche, die schon wieder weggenommen sind, seit es die Fläche gibt.
    private var removed: [ObjectIdentifier: Int] = [:]
    /// Ob gerade ein Strich läuft und die Kacheln pausieren.
    private var drawing: PKCanvasView?

    init(tiled: TiledDocumentLayer, host: UIView) {
        self.tiled = tiled
        self.host = host
    }

    /// Ob es Zeichenflächen gibt.
    var isActive: Bool { style != nil }

    /// Flächen für die Seiten im Vorlauf (sichtbar plus eine halbe Bildschirmhöhe) mit dem
    /// Rahmen der Seite; nach einem Zoom (nicht währenddessen) scharf für `zoom`.
    func update(layout: TileLayout, visible: CGRect, zoom: CGFloat, displayScale: CGFloat, liveZoom: Bool) {
        guard style != nil, let host else { return }
        let wanted = Set(layout.pages(in: layout.ahead(of: visible, by: 0.5)))
        for (page, canvas) in canvases where !wanted.contains(page) && canvas !== drawing {
            remove(page)
        }
        for page in wanted {
            guard let frame = layout.pageFrames[page] else { continue }
            let canvas = canvases[page] ?? makeCanvas(page: page)
            if canvas.superview !== host { host.addSubview(canvas) }
            if canvas.frame != frame { canvas.frame = frame }
            let scale = zoom * displayScale
            if !liveZoom, abs(canvas.contentScaleFactor - scale) > 0.01 { canvas.contentScaleFactor = scale }
        }
    }

    private func makeCanvas(page: Int) -> PKCanvasView {
        let canvas = PKCanvasView()
        canvas.backgroundColor = .clear
        canvas.isOpaque = false
        canvas.drawingPolicy = .pencilOnly
        canvas.isScrollEnabled = false
        // Hell wie die Bilder der gespeicherten Striche, sonst färbte der dunkle Modus die Tinte um.
        canvas.overrideUserInterfaceStyle = .light
        canvas.delegate = self
        configure(canvas)
        canvases[page] = canvas
        reported[ObjectIdentifier(canvas)] = 0
        removed[ObjectIdentifier(canvas)] = 0
        return canvas
    }

    private func configure(_ canvas: PKCanvasView) {
        guard let style else { return }
        // Der laufende Strich so breit wie gewählt; gespeichert sieht er gleich aus, weil
        // `InkCodec` die Spitzen hin und zurück umrechnet (#212).
        canvas.tool = PKInkingTool(
            InkCodec.inkType(style.tool), color: InkCodec.inkColor(style.color),
            width: InkCodec.toolWidth(forLine: style.width, tool: style.tool))
    }

    private func remove(_ page: Int) {
        guard let canvas = canvases.removeValue(forKey: page) else { return }
        if canvas === drawing { endDrawing() }
        reported[ObjectIdentifier(canvas)] = nil
        removed[ObjectIdentifier(canvas)] = nil
        canvas.delegate = nil
        canvas.removeFromSuperview()
    }

    /// Nimmt alle Flächen weg; ein laufender Strich endet. Die nächste Aktualisierung legt sie
    /// mit Werkzeug neu an.
    func removeAll() {
        for page in Array(canvases.keys) { remove(page) }
    }

    private func page(of canvas: PKCanvasView) -> Int? {
        canvases.first { $0.value === canvas }?.key
    }

    private func endDrawing() {
        guard drawing != nil else { return }
        drawing = nil
        tiled.resumeRendering()
    }

    // MARK: PKCanvasViewDelegate

    func canvasViewDidBeginUsingTool(_ canvasView: PKCanvasView) {
        guard drawing == nil else { return }
        drawing = canvasView
        tiled.pauseRendering()
    }

    func canvasViewDidEndUsingTool(_ canvasView: PKCanvasView) {
        if drawing === canvasView { endDrawing() }
    }

    func canvasViewDrawingDidChange(_ canvasView: PKCanvasView) {
        let key = ObjectIdentifier(canvasView)
        let strokes = canvasView.drawing.strokes
        let known = reported[key] ?? 0
        guard strokes.count > known, let page = page(of: canvasView) else {
            reported[key] = min(known, strokes.count)
            return
        }
        reported[key] = strokes.count
        for stroke in strokes[known...] {
            let ink = InkCodec.stroke(from: stroke)
            guard !ink.points.isEmpty else { continue }
            onInk(page, ink)
        }
        // Gezählt seit Beginn der Fläche: so nimmt jeder Aufruf nur die Striche bis zu seinem.
        let shown = (removed[key] ?? 0) + strokes.count
        tiled.awaitInk(page: page) { [weak self, weak canvasView] in
            guard let self, let canvasView else { return }
            let key = ObjectIdentifier(canvasView)
            let gone = self.removed[key] ?? 0
            let count = max(0, min(shown - gone, canvasView.drawing.strokes.count))
            guard count > 0 else { return }
            // Ein neuerer Strich bleibt, bis auch er in der Ebene steht.
            let rest = Array(canvasView.drawing.strokes.dropFirst(count))
            self.removed[key] = gone + count
            self.reported[key] = rest.count
            canvasView.drawing = PKDrawing(strokes: rest)
        }
    }
}
#endif
