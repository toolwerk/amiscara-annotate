import AppKit
import SwiftUI
import XCTest

/// Der Hintergrund von Menü, Notiz und Hinweisen über der Seite (#260): deckend und mit
/// lesbarer Schrift im hellen und im dunklen Erscheinungsbild, gleich welche Seite darunter
/// liegt. Gerendert mit `ImageRenderer`, gemessen mit der relativen Luminanz nach WCAG 2.x.
@MainActor
final class OverlaySurfaceTests: XCTestCase {
    private static let size = CGSize(width: 200, height: 80)
    /// Stelle in der Fläche ohne Text, in Punkten.
    private static let plain = CGPoint(x: 30, y: 30)
    /// Bereich der Schrift, in Punkten.
    private static let textArea = CGRect(x: 40, y: 32, width: 120, height: 16)

    /// Die Fläche ist über weißem und schwarzem Grund gleich, also deckend.
    func testSurfaceIsOpaque() throws {
        for scheme in [ColorScheme.light, .dark] {
            let onWhite = try XCTUnwrap(color(render(scheme: scheme, behind: .white, secondary: false), at: Self.plain))
            let onBlack = try XCTUnwrap(color(render(scheme: scheme, behind: .black, secondary: false), at: Self.plain))
            for (a, b) in zip(onWhite, onBlack) {
                XCTAssertEqual(a, b, accuracy: 0.02, "\(scheme): Fläche scheint durch")
            }
        }
    }

    /// Schrift und Fläche haben genug Kontrast über einer weißen Seite: 4,5 für die Hauptschrift
    /// (das alte Material kam im dunklen Modus auf 2,8) und im dunklen Modus auch für die
    /// zurückgenommene (altes Material 3,0, neue Fläche 5,1). Im hellen Modus gilt für die
    /// zurückgenommene 2,8, weil die Farbe des Systems auf Weiß selbst nur etwa 3,1 erreicht.
    func testTextContrastInLightAndDark() throws {
        let minimums: [(ColorScheme, Bool, Double)] = [
            (.light, false, 4.5), (.light, true, 2.8), (.dark, false, 4.5), (.dark, true, 4.5),
        ]
        for (scheme, secondary, minimum) in minimums {
            let image = try render(scheme: scheme, behind: .white, secondary: secondary)
            let surface = try XCTUnwrap(color(image, at: Self.plain))
            let ratio = try contrast(image, background: surface)
            XCTAssertGreaterThanOrEqual(ratio, minimum, "\(scheme), sekundär: \(secondary)")
        }
    }

    // MARK: - Hilfen

    private static let scale: CGFloat = 2

    private func render(scheme: ColorScheme, behind: Color, secondary: Bool) throws -> NSBitmapImageRep {
        let text = Text(verbatim: "Kopieren Kopieren")
            .foregroundStyle(secondary ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
        let view = ZStack {
            behind
            text
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .overlaySurface(RoundedRectangle(cornerRadius: 10))
                .padding(20)
        }
        .frame(width: Self.size.width, height: Self.size.height)
        .environment(\.colorScheme, scheme)
        let renderer = ImageRenderer(content: view)
        renderer.scale = Self.scale
        let image = try XCTUnwrap(renderer.cgImage, "nicht gerendert")
        return NSBitmapImageRep(cgImage: image)
    }

    /// Farbe in sRGB an einer Stelle in Punkten (oben links).
    private func color(_ image: NSBitmapImageRep, at point: CGPoint) -> [CGFloat]? {
        guard let c = image.colorAt(x: Int(point.x * Self.scale), y: Int(point.y * Self.scale))?
            .usingColorSpace(.sRGB)
        else { return nil }
        return [c.redComponent, c.greenComponent, c.blueComponent]
    }

    /// Größter Kontrast eines Pixels im Bereich der Schrift zur Fläche.
    private func contrast(_ image: NSBitmapImageRep, background: [CGFloat]) throws -> Double {
        let base = Self.luminance(background)
        var best = 1.0
        let area = Self.textArea
        for y in stride(from: area.minY, to: area.maxY, by: 0.5) {
            for x in stride(from: area.minX, to: area.maxX, by: 0.5) {
                guard let pixel = color(image, at: CGPoint(x: x, y: y)) else { continue }
                let l = Self.luminance(pixel)
                best = max(best, (max(l, base) + 0.05) / (min(l, base) + 0.05))
            }
        }
        return best
    }

    /// Relative Luminanz nach WCAG 2.x aus sRGB-Anteilen.
    private static func luminance(_ rgb: [CGFloat]) -> Double {
        let linear = rgb.map { c -> Double in
            let v = Double(c)
            return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
    }
}
