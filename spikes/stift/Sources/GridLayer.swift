// Messraster unter der Zeichenfläche: Linien alle 10 pt, hellgrau, 0,5 pt.
import QuartzCore
import UIKit

final class GridLayer: CAShapeLayer {
    /// Abstand der Linien in Punkten, eine Rastereinheit der Messung.
    static let spacing: CGFloat = 10

    override init() {
        super.init()
        configure()
    }

    override init(layer: Any) {
        super.init(layer: layer)
        configure()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    private func configure() {
        strokeColor = UIColor(white: 0.82, alpha: 1).cgColor
        fillColor = nil
        lineWidth = 0.5
        actions = ["path": NSNull(), "bounds": NSNull(), "position": NSNull()]
    }

    /// Neues Raster für `size`, nur wenn sich die Größe geändert hat.
    func update(size: CGSize) {
        guard bounds.size != size || path == nil else { return }
        frame = CGRect(origin: .zero, size: size)
        let path = CGMutablePath()
        var x: CGFloat = 0
        while x <= size.width {
            path.move(to: CGPoint(x: x, y: 0))
            path.addLine(to: CGPoint(x: x, y: size.height))
            x += Self.spacing
        }
        var y: CGFloat = 0
        while y <= size.height {
            path.move(to: CGPoint(x: 0, y: y))
            path.addLine(to: CGPoint(x: size.width, y: y))
            y += Self.spacing
        }
        self.path = path
    }
}
