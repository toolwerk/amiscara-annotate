// Striche der Freihand und PencilKit, auf Mac und iPad gleich (docs/app.md, Abschnitt
// „Freihand“; docs/datenkonzept.md 5.3). PencilKit zeichnet einen gespeicherten Strich nur
// nach Lage, Größe der Spitze und Neigung je Punkt, Kraft und Zeit ändern das Bild nicht:
// Gespeichert wird deshalb je Strich die größte Breite und je Punkt ihr Anteil daran als
// Druck, dazu die Neigung bei Marker und Füller.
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

    /// Ein Strich von PencilKit in Punkten der Seite: `transform` bildet die Zeichenfläche
    /// auf die Seite ab. Die Breite des Strichs ist die größte Breite der Spitze, der Druck
    /// je Punkt ihr Anteil daran. Über `maximumPoints` fällt jeder zweite innere Punkt weg,
    /// bis es passt.
    static func stroke(from pkStroke: PKStroke, toPage transform: CGAffineTransform = .identity) -> InkStroke {
        let full = pkStroke.transform.concatenating(transform)
        let scale = sqrt(abs(full.a * full.d - full.b * full.c))
        let turn = atan2(full.b, full.a)
        let controls = Array(pkStroke.path)
        let width = (controls.map(\.size.width).max() ?? 0) * scale
        let height = (controls.map(\.size.height).max() ?? 0) * scale
        let points = controls.map { point in
            InkPoint(
                location: point.location.applying(full),
                pressure: width > 0 ? min(1, point.size.width * scale / width) : 1,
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

    /// Ein Strich für PencilKit: Größe der Spitze aus Breite und Druck, die Farbe deckend
    /// (der Marker scheint selbst durch).
    static func pkStroke(_ stroke: InkStroke, tool: InkTool, color: String) -> PKStroke {
        let points = stroke.points.map { point in
            PKStrokePoint(
                location: point.location, timeOffset: point.time / 1000,
                size: CGSize(width: stroke.width * point.pressure, height: stroke.height * point.pressure),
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
