// „Rein“: eine bildschirmfüllende PencilKit-Fläche auf Weiß, als Vergleich für die App.
import PencilKit
import UIKit

final class PlainCanvasView: UIView {
    let canvas = PKCanvasView()
    private let grid = GridLayer()
    private let canvasDelegate: CanvasDelegate

    init(monitor: FrameMonitor) {
        canvasDelegate = CanvasDelegate(
            began: { [weak monitor] in monitor?.begin() },
            ended: { [weak monitor] in monitor?.end() },
            changed: { _ in })
        super.init(frame: .zero)
        backgroundColor = .white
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

    func clear() {
        canvas.drawing = PKDrawing()
    }
}

/// Werkzeug und Einstellungen wie die Freihand der App mit dem Stift, nur in Schwarz mit 3 pt.
@MainActor
enum SpikeInk {
    static func configure(_ canvas: PKCanvasView) {
        canvas.drawingPolicy = .pencilOnly
        canvas.isScrollEnabled = false
        canvas.backgroundColor = .clear
        canvas.isOpaque = false
        canvas.overrideUserInterfaceStyle = .light
        canvas.tool = PKInkingTool(.pen, color: .black, width: 3)
    }
}

/// Delegate einer Zeichenfläche als eigenes Objekt: PKCanvasView ist selbst eine
/// Scroll-Ansicht, ihre Scroll-Meldungen sollen die Seitenansicht nicht erreichen.
@MainActor
final class CanvasDelegate: NSObject, PKCanvasViewDelegate {
    private let began: () -> Void
    private let ended: () -> Void
    private let changed: (PKDrawing) -> Void

    init(
        began: @escaping () -> Void, ended: @escaping () -> Void,
        changed: @escaping (PKDrawing) -> Void
    ) {
        self.began = began
        self.ended = ended
        self.changed = changed
    }

    func canvasViewDidBeginUsingTool(_ canvasView: PKCanvasView) { began() }
    func canvasViewDidEndUsingTool(_ canvasView: PKCanvasView) { ended() }
    func canvasViewDrawingDidChange(_ canvasView: PKCanvasView) { changed(canvasView.drawing) }
}
