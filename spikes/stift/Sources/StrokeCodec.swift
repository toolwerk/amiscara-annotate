// Striche aus PencilKit als eigene Punktfolge und zurück (docs/spikes/stift.md).
// Lage und Größe stehen in PDF-Punkten, unabhängig von der Breite der Ansicht.
import Foundation
import PencilKit

#if canImport(UIKit)
import UIKit
typealias SpikeColor = UIColor
#else
import AppKit
typealias SpikeColor = NSColor
#endif

/// Ein Kontrollpunkt eines Strichs mit allen Werten von `PKStrokePoint`.
struct SpikePoint: Codable, Equatable, Sendable {
    /// Lage in PDF-Punkten, Ursprung oben links auf der Seite.
    var x: Double
    var y: Double
    /// Sekunden seit Beginn des Strichs.
    var t: Double
    var force: Double
    /// Größe der Spitze in PDF-Punkten.
    var width: Double
    var height: Double
    var azimuth: Double
    var altitude: Double
    var opacity: Double
    var secondaryScale: Double
}

/// Ein Strich: Art der Tinte (Kennung von PencilKit), Farbe als sRGB mit Alpha, Punkte,
/// dazu Zufallswert der Textur und Entstehungszeit. Die Maske des Radierers fehlt: Der
/// Spike radiert nicht.
struct SpikeStroke: Codable, Equatable, Sendable {
    var ink: String
    var color: [Double]
    var points: [SpikePoint]
    var randomSeed: UInt32
    /// Sekunden seit 1970.
    var created: Double
}

/// Wie viel vom gespeicherten Strich beim Rückbau verwendet wird.
enum Fidelity: String, CaseIterable, Codable, Sendable, Identifiable {
    /// Alle Werte von PencilKit.
    case full
    /// Ohne Neigung: Azimut 0, Höhe π/2.
    case noTilt
    /// Lage, Druck und Zeit wie im Datenkonzept, dazu eine Breite je Strich (mittlere
    /// Größe), Deckkraft und Zweitskala 1.
    case minimal

    var id: String { rawValue }

    var label: String {
        switch self {
        case .full: "Voll"
        case .noTilt: "Ohne Neigung"
        case .minimal: "Minimal"
        }
    }
}

enum StrokeCodec {
    /// Zeichnung in Bildschirmpunkten (`layoutScale` Punkte je PDF-Punkt) als Punktfolgen.
    static func encode(_ drawing: PKDrawing, layoutScale: CGFloat) -> [SpikeStroke] {
        guard layoutScale > 0 else { return [] }
        let scale = Double(layoutScale)
        return drawing.strokes.map { stroke in
            let transform = stroke.transform
            let sx = Double(hypot(transform.a, transform.b))
            let sy = Double(hypot(transform.c, transform.d))
            let points = stroke.path.map { point in
                let location = point.location.applying(transform)
                return SpikePoint(
                    x: Double(location.x) / scale, y: Double(location.y) / scale,
                    t: point.timeOffset, force: Double(point.force),
                    width: Double(point.size.width) * sx / scale,
                    height: Double(point.size.height) * sy / scale,
                    azimuth: Double(point.azimuth), altitude: Double(point.altitude),
                    opacity: Double(point.opacity),
                    secondaryScale: Double(point.secondaryScale))
            }
            return SpikeStroke(
                ink: stroke.ink.inkType.rawValue, color: components(of: stroke.ink.color),
                points: points, randomSeed: stroke.randomSeed,
                created: stroke.path.creationDate.timeIntervalSince1970)
        }
    }

    /// Punktfolgen als Zeichnung in Bildschirmpunkten, mit den Werten der Stufe.
    static func decode(_ strokes: [SpikeStroke], layoutScale: CGFloat, fidelity: Fidelity) -> PKDrawing {
        let scale = layoutScale > 0 ? layoutScale : 1
        let result = strokes.compactMap { stroke -> PKStroke? in
            guard !stroke.points.isEmpty else { return nil }
            let count = Double(stroke.points.count)
            let meanWidth = stroke.points.map(\.width).reduce(0, +) / count
            let meanHeight = stroke.points.map(\.height).reduce(0, +) / count
            let points = stroke.points.map { point in
                var size = CGSize(width: point.width, height: point.height)
                var opacity = point.opacity
                var azimuth = point.azimuth
                var altitude = point.altitude
                var secondary = point.secondaryScale
                if fidelity != .full {
                    azimuth = 0
                    altitude = .pi / 2
                }
                if fidelity == .minimal {
                    size = CGSize(width: meanWidth, height: meanHeight)
                    opacity = 1
                    secondary = 1
                }
                return PKStrokePoint(
                    location: CGPoint(x: CGFloat(point.x) * scale, y: CGFloat(point.y) * scale),
                    timeOffset: point.t,
                    size: CGSize(width: size.width * scale, height: size.height * scale),
                    opacity: CGFloat(opacity), force: CGFloat(point.force),
                    azimuth: CGFloat(azimuth), altitude: CGFloat(altitude),
                    secondaryScale: CGFloat(secondary))
            }
            let ink = PKInk(
                PKInk.InkType(rawValue: stroke.ink) ?? .pen, color: color(from: stroke.color))
            let path = PKStrokePath(
                controlPoints: points, creationDate: Date(timeIntervalSince1970: stroke.created))
            return PKStroke(
                ink: ink, path: path, transform: .identity, mask: nil, randomSeed: stroke.randomSeed)
        }
        return PKDrawing(strokes: result)
    }

    /// sRGB mit Alpha; Schwarz, wenn sich die Farbe nicht umrechnen lässt.
    static func components(of color: SpikeColor) -> [Double] {
        guard let srgb = CGColorSpace(name: CGColorSpace.sRGB),
            let converted = color.cgColor.converted(to: srgb, intent: .defaultIntent, options: nil),
            let parts = converted.components, parts.count == 4
        else { return [0, 0, 0, 1] }
        return parts.map(Double.init)
    }

    static func color(from components: [Double]) -> SpikeColor {
        guard components.count == 4 else { return .black }
        let c = components.map { CGFloat($0) }
        #if canImport(UIKit)
        return UIColor(red: c[0], green: c[1], blue: c[2], alpha: c[3])
        #else
        return NSColor(srgbRed: c[0], green: c[1], blue: c[2], alpha: c[3])
        #endif
    }
}
