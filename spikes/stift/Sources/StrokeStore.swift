// Speichern, Laden und „Rückbau prüfen“ im Modus „Kacheln“ (docs/spikes/stift.md).
import PencilKit
import UIKit

enum StrokeStore {
    /// `[Seite: [Strich]]` als JSON in den Dokumenten der App.
    static var url: URL { URL.documentsDirectory.appending(path: "strokes.json") }

    static func save(_ pages: [Int: [SpikeStroke]]) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        try encoder.encode(pages).write(to: url, options: .atomic)
    }

    /// Gespeicherte Striche, nil wenn noch nichts gespeichert ist.
    static func load() throws -> [Int: [SpikeStroke]]? {
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        return try JSONDecoder().decode([Int: [SpikeStroke]].self, from: Data(contentsOf: url))
    }
}

/// Abweichung des Rückbaus vom Original einer Seite.
struct RebuildResult: Sendable {
    let fidelity: Fidelity
    /// Pixel mit Kanaldifferenz > 48 im Verhältnis zu allen Pixeln der Seite.
    let ofPage: Double
    /// Dieselben Pixel im Verhältnis zu den Pixeln mit Tinte in einem der Bilder.
    let ofInk: Double
}

@MainActor
enum RebuildCheck {
    static let threshold = 48

    /// Original gegen Rückbau je Stufe, gerendert mit `PKDrawing.image(from:scale: 2)`.
    static func compare(_ drawing: PKDrawing, pageSize: CGSize, layoutScale: CGFloat) -> [RebuildResult] {
        let rect = CGRect(origin: .zero, size: pageSize)
        let encoded = StrokeCodec.encode(drawing, layoutScale: layoutScale)
        guard let original = pixels(of: drawing, in: rect) else { return [] }
        return Fidelity.allCases.compactMap { fidelity in
            let rebuilt = StrokeCodec.decode(encoded, layoutScale: layoutScale, fidelity: fidelity)
            guard let other = pixels(of: rebuilt, in: rect), other.count == original.count else {
                return nil
            }
            var differing = 0
            var inked = 0
            var index = 0
            while index < original.count {
                if original[index + 3] > 0 || other[index + 3] > 0 { inked += 1 }
                for channel in 0..<4
                where abs(Int(original[index + channel]) - Int(other[index + channel])) > threshold {
                    differing += 1
                    break
                }
                index += 4
            }
            let total = original.count / 4
            return RebuildResult(
                fidelity: fidelity,
                ofPage: total > 0 ? Double(differing) / Double(total) : 0,
                ofInk: inked > 0 ? Double(differing) / Double(inked) : 0)
        }
    }

    /// RGBA8 der Zeichnung im hellen Erscheinungsbild, auf transparentem Grund.
    private static func pixels(of drawing: PKDrawing, in rect: CGRect) -> [UInt8]? {
        var image: UIImage?
        UITraitCollection(userInterfaceStyle: .light).performAsCurrent {
            image = drawing.image(from: rect, scale: 2)
        }
        guard let cgImage = image?.cgImage else { return nil }
        let width = Int((rect.width * 2).rounded())
        let height = Int((rect.height * 2).rounded())
        guard width > 0, height > 0, let space = CGColorSpace(name: CGColorSpace.sRGB) else {
            return nil
        }
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        let drawn = bytes.withUnsafeMutableBytes { buffer -> Bool in
            guard
                let context = CGContext(
                    data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                    bytesPerRow: width * 4, space: space,
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            context.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        return drawn ? bytes : nil
    }
}
