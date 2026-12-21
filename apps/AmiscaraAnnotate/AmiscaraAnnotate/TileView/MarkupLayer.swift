// Ebene der Markierungen einer Seite, über den Kacheln und unter der Markierung eines
// Treffers (docs/app.md, Abschnitte „Markierungen“ und „Notizen, Textfelder und Formen“):
// Fläche, Linie unten, Linie mittig, Welle, Notizsymbol, Textfeld, Formen, Freihand, Anfasser
// der ausgewählten Form und die Auswahl. Alles in Punkten der Seite, den Zoom übernimmt die
// Scroll-Ansicht; Text und Formen sind Wege und bleiben bei jedem Zoom scharf, die Freihand
// ist ein Bild in der Skala der Kacheln (Abschnitt „Freihand“).
import CoreText
import QuartzCore

/// Die ausgewählte Notiz, das ausgewählte Textfeld oder die ausgewählte Form mit der
/// Kante ihrer Anfasser in Punkten der Seite (8 Bildschirmpunkte beim aktuellen Zoom).
struct ShapeSelectionMark: Equatable, Sendable {
    let id: String
    let handleSize: CGFloat
}

enum MarkupLayer {
    /// Farbe der Auswahl im Text.
    static let selectionColor = CGColor(srgbRed: 0.04, green: 0.52, blue: 1, alpha: 0.28)
    /// Einfügestelle der Tastatur: deckend, mindestens 3:1 auf heller und dunkler Seite.
    static let caretColor = CGColor(srgbRed: 0.04, green: 0.52, blue: 1, alpha: 1)
    /// Rahmen und Anfasser der ausgewählten Form.
    static let handleColor = CGColor(srgbRed: 0.04, green: 0.52, blue: 1, alpha: 1)
    /// Kante des Notizsymbols an einer Markierung in Punkten der Seite.
    static let noteSize: CGFloat = 7
    /// Kante des Symbols einer Pop-up-Notiz in Punkten der Seite.
    static let noteSymbolSize: CGFloat = 16
    /// Kante der Anfasser in Bildschirmpunkten.
    static let handleScreenSize: CGFloat = 8

    /// Die Ebene für `markups` und die Rechtecke der Auswahl `selection` auf einer Seite der
    /// Größe `size`, dazu Rahmen und Anfasser der Form `selected`; nil, wenn es nichts zu
    /// zeichnen gibt. `isCaret`: `selection` ist die Einfügestelle der Tastatur. Freihand zeigt ihr Bild aus `inkImage`, ohne Bild ihren Weg.
    @MainActor
    static func layer(
        markups: [MarkupItem], selection: [CGRect], isCaret: Bool = false, size: CGSize, selected: ShapeSelectionMark? = nil,
        inkImage: (MarkupItem) -> InkImage? = { _ in nil }
    ) -> CALayer? {
        guard !markups.isEmpty || !selection.isEmpty else { return nil }
        let container = CALayer()
        container.actions = TiledDocumentLayer.noAnimations
        container.anchorPoint = .zero
        container.position = .zero
        container.bounds = CGRect(origin: .zero, size: size)
        for markup in markups {
            let color = MarkupColor.cgColor(hex: markup.color)
            if markup.ink != nil {
                addInk(markup, image: inkImage(markup), color: color, to: container)
                if let selected, selected.id == markup.id, let bounds = markup.inkBounds {
                    addSelection(.rect(bounds), handleSize: selected.handleSize, handles: false, to: container)
                }
                continue
            }
            if let geometry = markup.geometry {
                addShape(markup, geometry: geometry, color: color, to: container)
                if let selected, selected.id == markup.id {
                    addSelection(geometry, handleSize: selected.handleSize, to: container)
                }
                continue
            }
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
            for rect in selection { path.addRect(isCaret ? rect.insetBy(dx: -0.5, dy: -1) : rect) }
            shape.path = path
            shape.fillColor = isCaret ? caretColor : selectionColor
            container.addSublayer(shape)
        }
        return container
    }

    /// Ob die Art als Fläche gezeichnet wird (Hervorheben und unbekannte Arten), sonst als Linie.
    static func fills(_ type: MarkupType) -> Bool {
        switch type {
        case .highlight, .other, .note, .textbox: true
        case .underline, .strikeout, .squiggly, .rect, .ellipse, .line, .arrow, .ink: false
        }
    }

    @MainActor
    private static func shapeLayer(in container: CALayer) -> CAShapeLayer {
        let shape = CAShapeLayer()
        shape.actions = TiledDocumentLayer.noAnimations
        shape.frame = container.bounds
        container.addSublayer(shape)
        return shape
    }

    /// Notizsymbol, Text eines Textfelds oder Form, eine Form mit Notiz mit dem kleinen
    /// Notizsymbol oben rechts.
    @MainActor
    private static func addShape(_ markup: MarkupItem, geometry: ShapeGeometry, color: CGColor, to container: CALayer) {
        let shape = shapeLayer(in: container)
        shape.opacity = Float(min(max(markup.opacity, 0), 1))
        switch markup.type {
        case .note:
            guard case .point(let point) = geometry else { return }
            let symbol = ShapeGeometry.point(point).bounds()
            shape.path = CGPath(roundedRect: symbol, cornerWidth: 3, cornerHeight: 3, transform: nil)
            shape.fillColor = color
            shape.strokeColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.45)
            shape.lineWidth = 0.75
            let lines = shapeLayer(in: container)
            lines.path = noteLines(in: symbol)
            lines.strokeColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.55)
            lines.lineWidth = 1.25
            lines.lineCap = .round
            lines.fillColor = nil
        case .textbox:
            guard case .rect(let rect) = geometry else { return }
            shape.path = TextBoxLayout.path(text: markup.note ?? "", in: rect, fontSize: markup.fontSize ?? 12)
            shape.fillColor = color
        default:
            shape.path = shapePath(type: markup.type, geometry: geometry, lineWidth: markup.lineWidth ?? 2)
            shape.fillColor = nil
            shape.strokeColor = color
            shape.lineWidth = markup.lineWidth ?? 2
            shape.lineCap = .round
            shape.lineJoin = .round
            if markup.note != nil, let symbol = noteSymbol(for: markup) {
                let note = shapeLayer(in: container)
                note.path = CGPath(roundedRect: symbol, cornerWidth: 1.5, cornerHeight: 1.5, transform: nil)
                note.fillColor = color
                note.strokeColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.45)
                note.lineWidth = 0.5
            }
        }
    }

    /// Freihand: das Bild ihrer Striche, ohne Bild (es entsteht noch, oder die Freihand kommt
    /// aus dem PDF und hat nie eins, `InkImageCache.content(of:)`) der Weg in der sichtbaren
    /// Breite; mit Notiz das kleine Notizsymbol oben
    /// rechts. Der Marker scheint im Bild selbst durch, eine unbekannte Stiftart und eine
    /// Freihand aus dem PDF nehmen die Deckkraft der Annotation.
    @MainActor
    private static func addInk(_ markup: MarkupItem, image: InkImage?, color: CGColor, to container: CALayer) {
        let opacity: Float
        switch markup.inkTool {
        case .pen, .marker, .fountainPen, nil: opacity = markup.fromPDF ? Float(min(max(markup.opacity, 0), 1)) : 1
        case .other: opacity = Float(min(max(markup.opacity, 0), 1))
        }
        if let image {
            let layer = CALayer()
            layer.actions = TiledDocumentLayer.noAnimations
            layer.frame = image.frame
            layer.contentsScale = image.scale
            layer.contents = image.image
            layer.opacity = opacity
            container.addSublayer(layer)
        } else {
            let shape = shapeLayer(in: container)
            shape.path = inkPath(markup.ink ?? [])
            shape.fillColor = nil
            shape.strokeColor = color
            shape.lineWidth = markup.ink?.map(\.width).max() ?? 2
            shape.lineCap = .round
            shape.lineJoin = .round
            shape.opacity = markup.inkTool == .marker && !markup.fromPDF ? Float(InkTool.marker.opacity) : opacity
        }
        if markup.note != nil, let symbol = noteSymbol(for: markup) {
            let note = shapeLayer(in: container)
            note.path = CGPath(roundedRect: symbol, cornerWidth: 1.5, cornerHeight: 1.5, transform: nil)
            note.fillColor = color
            note.strokeColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.45)
            note.lineWidth = 0.5
        }
    }

    /// Die Mittellinien der Striche als Weg.
    static func inkPath(_ strokes: [InkStroke]) -> CGPath {
        let path = CGMutablePath()
        for stroke in strokes {
            guard let first = stroke.points.first else { continue }
            path.move(to: first.location)
            if stroke.points.count == 1 {
                path.addLine(to: first.location)
            } else {
                path.addLines(between: stroke.points.map(\.location))
            }
        }
        return path
    }

    /// Drei Zeilen im Notizsymbol.
    static func noteLines(in symbol: CGRect) -> CGPath {
        let path = CGMutablePath()
        let inset = symbol.width * 0.25
        for row in 1...3 {
            let y = symbol.minY + symbol.height * CGFloat(row) / 4
            path.move(to: CGPoint(x: symbol.minX + inset, y: y))
            path.addLine(to: CGPoint(x: symbol.maxX - inset, y: y))
        }
        return path
    }

    /// Rahmen um die ausgewählte Form und ihre Anfasser, `handleSize` Punkte der Seite; die
    /// Freihand ohne Anfasser (`handles`).
    @MainActor
    private static func addSelection(
        _ geometry: ShapeGeometry, handleSize: CGFloat, handles showsHandles: Bool = true, to container: CALayer
    ) {
        let frame = shapeLayer(in: container)
        let bounds = geometry.bounds().insetBy(dx: -handleSize / 4, dy: -handleSize / 4)
        frame.path = CGPath(rect: bounds, transform: nil)
        frame.fillColor = nil
        frame.strokeColor = handleColor
        frame.lineWidth = handleSize / 8
        frame.lineDashPattern = [NSNumber(value: Double(handleSize / 2)), NSNumber(value: Double(handleSize / 4))]
        guard showsHandles, !geometry.handles.isEmpty else { return }
        let handles = shapeLayer(in: container)
        handles.path = handlePath(geometry, handleSize: handleSize)
        handles.fillColor = CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 1)
        handles.strokeColor = handleColor
        handles.lineWidth = handleSize / 8
    }

    /// Weg der Anfasser: ein Quadrat der Kante `handleSize` je Anfasser.
    static func handlePath(_ geometry: ShapeGeometry, handleSize: CGFloat) -> CGPath {
        let path = CGMutablePath()
        for handle in geometry.handles {
            path.addRect(
                CGRect(x: handle.x - handleSize / 2, y: handle.y - handleSize / 2, width: handleSize, height: handleSize))
        }
        return path
    }

    /// Weg einer Form: Rechteck, Ellipse im Rechteck, Linie, Pfeil mit offener Spitze am Ende.
    static func shapePath(type: MarkupType, geometry: ShapeGeometry, lineWidth: CGFloat) -> CGPath {
        let path = CGMutablePath()
        switch (type, geometry) {
        case (.ellipse, .rect(let rect)):
            path.addEllipse(in: rect.standardized)
        case (_, .rect(let rect)):
            path.addRect(rect.standardized)
        case (_, .line(let from, let to)):
            path.move(to: from)
            path.addLine(to: to)
            if type == .arrow, let head = arrowHead(from: from, to: to, lineWidth: lineWidth) {
                path.move(to: head.left)
                path.addLine(to: to)
                path.addLine(to: head.right)
            }
        case (_, .point(let point)):
            path.addRect(ShapeGeometry.point(point).bounds())
        }
        return path
    }

    /// Die zwei Enden der offenen Spitze: Länge 4 Breiten und 4 Punkte, 30 Grad zur Linie;
    /// nil für eine Linie ohne Länge.
    static func arrowHead(from: CGPoint, to: CGPoint, lineWidth: CGFloat) -> (left: CGPoint, right: CGPoint)? {
        let dx = to.x - from.x
        let dy = to.y - from.y
        let length = hypot(dx, dy)
        guard length > 0 else { return nil }
        let head = 4 * lineWidth + 4
        let back = CGPoint(x: -dx / length, y: -dy / length)
        let angle = CGFloat.pi / 6
        func turned(_ by: CGFloat) -> CGPoint {
            CGPoint(
                x: to.x + head * (back.x * cos(by) - back.y * sin(by)),
                y: to.y + head * (back.x * sin(by) + back.y * cos(by)))
        }
        return (turned(angle), turned(-angle))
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
            case .highlight, .other, .note, .textbox, .rect, .ellipse, .line, .arrow, .ink:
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

/// Satz eines Textfelds mit CoreText: Klartext in der Systemschrift, an der Breite
/// umbrochen, als Weg der Glyphen in Punkten der Seite.
enum TextBoxLayout {
    /// Abstand des Texts zum Rand des Felds.
    static let padding: CGFloat = 2
    /// Größe eines neuen Textfelds.
    static let defaultSize = CGSize(width: 180, height: 36)
    /// Abstand des Felds beim Tippen zum unteren und oberen Rand der sichtbaren Ansicht.
    static let editingMargin: CGFloat = 8

    /// Oberkante des Felds beim Tippen, in Punkten der Ansicht (#258): an seiner Stelle
    /// `origin`, solange es mit seiner Höhe über den unteren Rand der sichtbaren Fläche passt
    /// (auf dem iPad über der Bildschirmtastatur); sonst so weit nach oben, dass es knapp
    /// darüber steht, höchstens bis `editingMargin` unter den oberen Rand. Nach unten rückt
    /// es nie.
    static func editingTop(origin: CGFloat, height: CGFloat, visibleHeight: CGFloat) -> CGFloat {
        if origin + height <= visibleHeight - editingMargin { return origin }
        return min(origin, max(editingMargin, visibleHeight - editingMargin - height))
    }

    private static func font(size: CGFloat) -> CTFont {
        CTFontCreateUIFontForLanguage(.system, size, nil) ?? CTFontCreateWithName("Helvetica" as CFString, size, nil)
    }

    private static func framesetter(_ text: String, fontSize: CGFloat) -> CTFramesetter {
        let attributed = NSAttributedString(
            string: text, attributes: [NSAttributedString.Key(kCTFontAttributeName as String): font(size: fontSize)])
        return CTFramesetterCreateWithAttributedString(attributed)
    }

    /// Höhe des Felds für `text` bei `width`: mindestens die Höhe eines neuen Felds.
    static func height(text: String, width: CGFloat, fontSize: CGFloat) -> CGFloat {
        let inner = max(1, width - 2 * padding)
        let size = CTFramesetterSuggestFrameSizeWithConstraints(
            framesetter(text.isEmpty ? " " : text, fontSize: fontSize), CFRange(location: 0, length: 0), nil,
            CGSize(width: inner, height: .greatestFiniteMagnitude), nil)
        return max(defaultSize.height, ceil(size.height) + 2 * padding)
    }

    /// Die Glyphen von `text` in `rect`, Zeilen von oben, an der Breite umbrochen.
    static func path(text: String, in rect: CGRect, fontSize: CGFloat) -> CGPath {
        let path = CGMutablePath()
        guard !text.isEmpty else { return path }
        let inner = max(1, rect.width - 2 * padding)
        let height: CGFloat = 100_000
        let frame = CTFramesetterCreateFrame(
            framesetter(text, fontSize: fontSize), CFRange(location: 0, length: 0),
            CGPath(rect: CGRect(x: 0, y: 0, width: inner, height: height), transform: nil), nil)
        guard let lines = CTFrameGetLines(frame) as? [CTLine] else { return path }
        var origins = [CGPoint](repeating: .zero, count: lines.count)
        CTFrameGetLineOrigins(frame, CFRange(location: 0, length: 0), &origins)
        for (line, origin) in zip(lines, origins) {
            guard let runs = CTLineGetGlyphRuns(line) as? [CTRun] else { continue }
            for run in runs {
                let count = CTRunGetGlyphCount(run)
                guard count > 0 else { continue }
                var glyphs = [CGGlyph](repeating: 0, count: count)
                var positions = [CGPoint](repeating: .zero, count: count)
                CTRunGetGlyphs(run, CFRange(location: 0, length: 0), &glyphs)
                CTRunGetPositions(run, CFRange(location: 0, length: 0), &positions)
                let attributes = CTRunGetAttributes(run) as NSDictionary
                let runFont = attributes[kCTFontAttributeName as String].map { $0 as! CTFont } ?? font(size: fontSize)
                for (glyph, position) in zip(glyphs, positions) {
                    // CoreText zählt y nach oben, die Seite nach unten.
                    var transform = CGAffineTransform(
                        a: 1, b: 0, c: 0, d: -1, tx: rect.minX + padding + origin.x + position.x,
                        ty: rect.minY + padding + height - origin.y - position.y)
                    if let outline = CTFontCreatePathForGlyph(runFont, glyph, &transform) { path.addPath(outline) }
                }
            }
        }
        return path
    }
}
