// Striche der Freihand und PencilKit, auf Mac und iPad gleich (docs/app.md, Abschnitt
// „Freihand“; docs/datenkonzept.md 5.3). PencilKit zeichnet einen gespeicherten Strich nur
// nach Lage, Größe der Spitze und Neigung je Punkt, Kraft und Zeit ändern das Bild nicht:
// Gespeichert wird deshalb je Strich die größte sichtbare Breite und je Punkt ihr Anteil
// daran als Druck, dazu die Neigung bei Marker und Füller. Sichtbare Breite und Größe der
// Spitze rechnen `lineWidth(ofTip:tool:)` und `tipSize(forLine:tool:)` ineinander um (#212).
import CoreGraphics
import Foundation
import PencilKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

enum InkCodec {
    /// Kraft des Stifts bei vollem Druck (`UITouch.maximumPossibleForce` des Apple Pencil).
    static let maximumForce: CGFloat = 4.1666667
    /// Höchstens so viele Punkte je Strich (wie im Kern).
    static let maximumPoints = 10_000
    /// Höchstens so viele Pixel hat das Bild eines Strichs; ein langer Strich bei starkem
    /// Zoom wird dafür etwas weicher.
    static let maximumPixels: CGFloat = 4_194_304

    /// Die Tinte von PencilKit zur Stiftart; eine unbekannte zeichnet wie der Stift.
    static func inkType(_ tool: InkTool) -> PKInk.InkType {
        switch tool {
        case .pen, .other: .pen
        case .marker: .marker
        case .fountainPen: .fountainPen
        }
    }

    /// Die Stiftart zur Tinte von PencilKit; nil für eine, die die App nicht anbietet.
    static func tool(_ type: PKInk.InkType) -> InkTool? {
        switch type {
        case .pen: .pen
        case .marker: .marker
        case .fountainPen: .fountainPen
        default: nil
        }
    }

    /// Sichtbare Breite und Größe der Spitze des Markers, gemessen an der breiten Seite eines
    /// geraden Strichs bei senkrechtem Stift (`InkCodecTests`): darüber wächst die Breite mit
    /// der letzten Steigung weiter.
    private static let markerTips: [(tip: CGFloat, line: CGFloat)] = [
        (0, 0), (1, 1.25), (2, 2.5), (4, 4.97), (8, 9.97), (12, 15.07), (16, 20.22), (20, 25.53),
        (24, 31.17), (28, 36.83), (32, 42.35), (48, 63.53), (64, 84.7),
    ]

    /// Breite für das Werkzeug von PencilKit, mit der der laufende Strich ohne Druck so breit
    /// ist wie `width` (an der breitesten Stelle): Der Stift malt etwa die Breite des
    /// Werkzeugs, der Marker gut vier Fünftel, der Füller das Doppelte, gemessen im
    /// iPad-Simulator (#212). Den Marker klemmt PencilKit ab 7,5: Marker fein wird so gut
    /// 6 Punkte breit.
    static func toolWidth(forLine width: CGFloat, tool: InkTool) -> CGFloat {
        switch tool {
        case .pen, .other: width
        case .marker: width * 1.2
        case .fountainPen: width / 2
        }
    }

    /// Richtung des Stifts für Maus und Trackpad, die keine haben: Der Marker liegt quer, so
    /// ist ein waagerechter Strich über einer Zeile so breit wie gewählt (bei 0 wäre er nur
    /// gut ein Drittel davon); Stift und Füller bleiben bei 0, der Füller malt damit
    /// senkrechte Striche in voller Breite und waagerechte in einem Viertel (#212).
    static func mouseAzimuth(_ tool: InkTool) -> CGFloat {
        tool == .marker ? .pi / 2 : 0
    }

    /// Unterhalb dieser sichtbaren Breite malen Stift und Füller praktisch nichts; bis dahin
    /// steht sie für die Spitzen von 0 bis `thinTip`, die PencilKit nur im Übergang zu
    /// dickeren Nachbarn zeigt (auslaufende Enden eines Pencil-Strichs). So überstehen auch
    /// sie den Hin- und Rückweg.
    static let thinLine: CGFloat = 0.1
    /// Die Spitze, die Stift und Füller `thinLine` breit malen.
    static let thinTip: CGFloat = thinLine / 2 + 2

    /// Wie breit PencilKit eine Spitze der Größe `size` malt, an der breitesten Stelle bei
    /// senkrechtem Stift: Stift und Füller genau `2 × size - 4`, unter 2 Punkten nichts (der
    /// Füller quer zur breiten Seite ein Viertel davon; Spitzen unter `thinTip` stehen
    /// verhältnisgleich für Breiten unter `thinLine`), der Marker an der breiten Seite gut
    /// ein Viertel mehr als die Größe (#212).
    static func lineWidth(ofTip size: CGFloat, tool: InkTool) -> CGFloat {
        guard size > 0 else { return 0 }
        switch tool {
        case .pen, .fountainPen, .other: return size < thinTip ? size * thinLine / thinTip : 2 * size - 4
        case .marker: return interpolate(size, from: \.tip, to: \.line)
        }
    }

    /// Die Größe der Spitze, die PencilKit `width` breit malt (Umkehrung von
    /// `lineWidth(ofTip:tool:)`).
    static func tipSize(forLine width: CGFloat, tool: InkTool) -> CGFloat {
        let width = max(0, width)
        switch tool {
        case .pen, .fountainPen, .other: return width < thinLine ? width * thinTip / thinLine : width / 2 + 2
        case .marker: return interpolate(width, from: \.line, to: \.tip)
        }
    }

    /// `value` stückweise linear in der Tabelle des Markers, über ihr Ende hinaus mit der
    /// letzten Steigung.
    private static func interpolate(
        _ value: CGFloat, from source: KeyPath<(tip: CGFloat, line: CGFloat), CGFloat>,
        to target: KeyPath<(tip: CGFloat, line: CGFloat), CGFloat>
    ) -> CGFloat {
        let table = markerTips
        let upper = table.firstIndex { $0[keyPath: source] >= value } ?? table.count - 1
        let a = table[max(upper - 1, 0)]
        let b = table[max(upper, 1)]
        let span = b[keyPath: source] - a[keyPath: source]
        let share = span > 0 ? (value - a[keyPath: source]) / span : 0
        return max(0, a[keyPath: target] + share * (b[keyPath: target] - a[keyPath: target]))
    }

    /// Ein Strich von PencilKit in Punkten der Seite: `transform` bildet die Zeichenfläche
    /// auf die Seite ab. Die Breite des Strichs ist die größte sichtbare Breite seiner
    /// Spitzen, der Druck je Punkt ihr Anteil daran. Über `maximumPoints` fällt jeder zweite
    /// innere Punkt weg, bis es passt.
    static func stroke(from pkStroke: PKStroke, toPage transform: CGAffineTransform = .identity) -> InkStroke {
        let full = pkStroke.transform.concatenating(transform)
        let scale = sqrt(abs(full.a * full.d - full.b * full.c))
        let turn = atan2(full.b, full.a)
        let tool = tool(pkStroke.ink.inkType) ?? .pen
        let controls = Array(pkStroke.path)
        let lines = controls.map { lineWidth(ofTip: $0.size.width, tool: tool) * scale }
        let width = lines.max() ?? 0
        let height = (controls.map { lineWidth(ofTip: $0.size.height, tool: tool) }.max() ?? 0) * scale
        let points = zip(controls, lines).map { point, line in
            InkPoint(
                location: point.location.applying(full),
                pressure: width > 0 ? min(1, line / width) : 1,
                time: max(0, point.timeOffset * 1000),
                azimuth: normalized(point.azimuth + turn),
                altitude: min(max(point.altitude, 0), .pi / 2))
        }
        return InkStroke(points: thinned(points), width: width, height: height)
    }

    /// Über `maximumPoints` fällt jeder zweite innere Punkt weg, bis es passt; Anfang und
    /// Ende bleiben.
    static func thinned(_ points: [InkPoint]) -> [InkPoint] {
        var points = points
        while points.count > maximumPoints, let last = points.last {
            var kept: [InkPoint] = []
            kept.reserveCapacity(points.count / 2 + 1)
            for index in stride(from: 0, to: points.count - 1, by: 2) { kept.append(points[index]) }
            kept.append(last)
            points = kept
        }
        return points
    }

    /// Ein Strich für PencilKit: Größe der Spitze aus sichtbarer Breite und Druck, die Farbe
    /// deckend (der Marker scheint selbst durch).
    static func pkStroke(_ stroke: InkStroke, tool: InkTool, color: String) -> PKStroke {
        let points = stroke.points.map { point in
            PKStrokePoint(
                location: point.location, timeOffset: point.time / 1000,
                size: CGSize(
                    width: tipSize(forLine: stroke.width * point.pressure, tool: tool),
                    height: tipSize(forLine: stroke.height * point.pressure, tool: tool)),
                opacity: 1, force: point.pressure * maximumForce, azimuth: point.azimuth,
                altitude: point.altitude)
        }
        let path = PKStrokePath(controlPoints: points, creationDate: Date(timeIntervalSince1970: 0))
        return PKStroke(ink: PKInk(inkType(tool), color: inkColor(color)), path: path)
    }

    /// Das Bild von `strokes` mit seinem Rahmen in Punkten der Seite, `scale` Pixel je Punkt;
    /// nil ohne Fläche. Läuft auch außerhalb des Main Actors und immer im hellen
    /// Erscheinungsbild, damit dunkle Tinte im dunklen Modus nicht hell wird.
    static func image(of strokes: [InkStroke], tool: InkTool, color: String, scale: CGFloat) -> InkImage? {
        let pkStrokes = strokes.filter { !$0.points.isEmpty }.map { pkStroke($0, tool: tool, color: color) }
        let drawing = PKDrawing(strokes: pkStrokes)
        let bounds = drawing.bounds.integral
        guard !bounds.isNull, bounds.width > 0, bounds.height > 0, scale > 0 else { return nil }
        let pixels = bounds.width * bounds.height * scale * scale
        let scale = pixels > maximumPixels ? scale * sqrt(maximumPixels / pixels) : scale
        var cgImage: CGImage?
        #if os(macOS)
        let render = {
            let image = drawing.image(from: bounds, scale: scale)
            var rect = CGRect(origin: .zero, size: image.size)
            cgImage = image.cgImage(forProposedRect: &rect, context: nil, hints: nil)
        }
        if let light = NSAppearance(named: .aqua) {
            light.performAsCurrentDrawingAppearance(render)
        } else {
            render()
        }
        #else
        UITraitCollection(userInterfaceStyle: .light).performAsCurrent {
            cgImage = drawing.image(from: bounds, scale: scale).cgImage
        }
        #endif
        guard let cgImage else { return nil }
        return InkImage(image: cgImage, frame: bounds, scale: scale)
    }

    /// Die Farbe `#RRGGBB` für PencilKit.
    static func inkColor(_ hex: String) -> PlatformColor {
        #if os(macOS)
        NSColor(cgColor: MarkupColor.cgColor(hex: hex)) ?? .black
        #else
        UIColor(cgColor: MarkupColor.cgColor(hex: hex))
        #endif
    }

    /// Ein Winkel von 0 bis 2π.
    static func normalized(_ angle: CGFloat) -> CGFloat {
        let turned = angle.truncatingRemainder(dividingBy: 2 * .pi)
        return turned < 0 ? turned + 2 * .pi : turned
    }
}

#if os(macOS)
typealias PlatformColor = NSColor
#else
typealias PlatformColor = UIColor
#endif

/// Das Bild eines Strichs der Freihand: `frame` in Punkten der Seite, `scale` Pixel je Punkt.
struct InkImage: @unchecked Sendable {
    let image: CGImage
    let frame: CGRect
    let scale: CGFloat

    /// Speicher des Bilds in Byte.
    var bytes: Int { image.bytesPerRow * image.height }
}
