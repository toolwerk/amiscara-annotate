// Ebene der Markierungen einer Seite, über den Kacheln und unter der Markierung eines
// Treffers (docs/app.md, Abschnitt „Markierungen“): Fläche, Linie unten, Linie mittig,
// Welle, Notizsymbol und die Auswahl. Alles in Punkten der Seite, den Zoom übernimmt die
// Scroll-Ansicht.
import QuartzCore

enum MarkupLayer {
    /// Farbe der Auswahl im Text.
    static let selectionColor = CGColor(srgbRed: 0.04, green: 0.52, blue: 1, alpha: 0.28)
    /// Kante des Notizsymbols in Punkten der Seite.
    static let noteSize: CGFloat = 7

    /// Die Ebene für `markups` und die Rechtecke der Auswahl `selection` auf einer Seite der
    /// Größe `size`; nil, wenn es nichts zu zeichnen gibt.
    @MainActor
    static func layer(markups: [MarkupItem], selection: [CGRect], size: CGSize) -> CALayer? {
        guard !markups.isEmpty || !selection.isEmpty else { return nil }
        let container = CALayer()
        container.actions = TiledDocumentLayer.noAnimations
        container.anchorPoint = .zero
        container.position = .zero
        container.bounds = CGRect(origin: .zero, size: size)
        for markup in markups {
            let color = MarkupColor.cgColor(hex: markup.color)
            let shape = CAShapeLayer()
            shape.actions = TiledDocumentLayer.noAnimations
            shape.frame = container.bounds
            shape.path = path(for: markup)
            shape.opacity = Float(min(max(markup.opacity, 0), 1))
            if fills(markup.type) {
                shape.fillColor = color
                shape.strokeColor = nil
            } else {
                shape.fillColor = nil
                shape.strokeColor = color
                shape.lineWidth = lineWidth(for: markup)
                shape.lineCap = .butt
            }
            container.addSublayer(shape)
            if markup.note != nil, let symbol = noteSymbol(for: markup) {
                let note = CAShapeLayer()
                note.actions = TiledDocumentLayer.noAnimations
                note.frame = container.bounds
                note.path = CGPath(roundedRect: symbol, cornerWidth: 1.5, cornerHeight: 1.5, transform: nil)
                note.fillColor = color
                note.strokeColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.45)
                note.lineWidth = 0.5
                container.addSublayer(note)
            }
        }
        if !selection.isEmpty {
            let shape = CAShapeLayer()
            shape.actions = TiledDocumentLayer.noAnimations
            shape.frame = container.bounds
            let path = CGMutablePath()
            for rect in selection { path.addRect(rect) }
            shape.path = path
            shape.fillColor = selectionColor
            container.addSublayer(shape)
        }
        return container
    }

    /// Ob die Art als Fläche gezeichnet wird (Hervorheben und unbekannte Arten), sonst als Linie.
    static func fills(_ type: MarkupType) -> Bool {
        switch type {
        case .highlight, .other: true
        case .underline, .strikeout, .squiggly: false
        }
    }

    /// Stärke einer Linie: ein Zwölftel der Zeilenhöhe, mindestens ein halber Punkt.
    static func lineWidth(for markup: MarkupItem) -> CGFloat {
        let height = markup.corners.map(\.height).max() ?? 0
        return max(0.5, height / 12)
    }

    /// Weg einer Markierung: je Viereck die Fläche, die Linie an der unteren Kante, die Linie
    /// durch die Mitte oder die Welle an der unteren Kante, jeweils in der Lage des Vierecks,
    /// auch bei gedrehtem Text.
    static func path(for markup: MarkupItem) -> CGPath {
        let path = CGMutablePath()
        let width = lineWidth(for: markup)
        for corners in markup.corners {
            switch markup.type {
            case .highlight, .other:
                path.addLines(between: corners.outline)
                path.closeSubpath()
            case .underline:
                // Knapp über der unteren Kante, damit die Linie in der Zeile bleibt.
                let (from, to) = shifted(corners.bottomLeft, corners.bottomRight, toward: corners, by: width / 2)
                path.move(to: from)
                path.addLine(to: to)
            case .strikeout:
                path.move(to: middle(corners.topLeft, corners.bottomLeft))
                path.addLine(to: middle(corners.topRight, corners.bottomRight))
            case .squiggly:
                addWave(to: path, corners: corners, amplitude: max(width, corners.height / 14))
            }
        }
        return path
    }

    /// Rechteck des Notizsymbols: rechts neben der oberen rechten Ecke des letzten Vierecks.
    static func noteSymbol(for markup: MarkupItem) -> CGRect? {
        guard let end = markup.end else { return nil }
        return CGRect(x: end.x + 1, y: end.y - noteSize / 2, width: noteSize, height: noteSize)
    }

    private static func middle(_ a: CGPoint, _ b: CGPoint) -> CGPoint {
        CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
    }

    /// Die Strecke `a`-`b` um `distance` in Richtung der oberen Kante von `corners` verschoben.
    private static func shifted(_ a: CGPoint, _ b: CGPoint, toward corners: MarkupCorners, by distance: CGFloat)
        -> (CGPoint, CGPoint)
    {
        let dx = corners.topLeft.x - corners.bottomLeft.x
        let dy = corners.topLeft.y - corners.bottomLeft.y
        let length = hypot(dx, dy)
        guard length > 0 else { return (a, b) }
        let shift = CGPoint(x: dx / length * distance, y: dy / length * distance)
        return (CGPoint(x: a.x + shift.x, y: a.y + shift.y), CGPoint(x: b.x + shift.x, y: b.y + shift.y))
    }

    /// Welle entlang der unteren Kante, eine Welle je vier Höhen der Ausschläge.
    private static func addWave(to path: CGMutablePath, corners: MarkupCorners, amplitude: CGFloat) {
        let start = corners.bottomLeft
        let end = corners.bottomRight
        let dx = end.x - start.x
        let dy = end.y - start.y
        let length = hypot(dx, dy)
        guard length > 0 else { return }
        // Einheiten entlang der Kante und zur Zeile hin.
        let along = CGPoint(x: dx / length, y: dy / length)
        let up = CGPoint(x: along.y, y: -along.x)
        // Die Mittellinie liegt eine Ausschlagshöhe über der Kante, so bleibt die Welle in
        // der Zeile.
        let base = CGPoint(x: start.x + up.x * amplitude, y: start.y + up.y * amplitude)
        let step = amplitude * 2
        var distance: CGFloat = 0
        var sign: CGFloat = 1
        path.move(to: base)
        while distance < length {
            let next = min(distance + step, length)
            let control = (distance + next) / 2
            let point = CGPoint(x: base.x + along.x * next, y: base.y + along.y * next)
            let bend = CGPoint(
                x: base.x + along.x * control + up.x * amplitude * sign,
                y: base.y + along.y * control + up.y * amplitude * sign)
            path.addQuadCurve(to: point, control: bend)
            distance = next
            sign = -sign
        }
    }
}
