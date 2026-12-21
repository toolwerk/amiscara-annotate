import SwiftUI
import XCTest

/// Eigene Farben für Text der Bedienung gegen die Flächen der App nach WCAG 2.x
/// (docs/barrierefreiheit.md, Abschnitt „Kontrast“): mindestens 4,5:1.
final class ContrastTests: XCTestCase {
    /// Weiß, gruppierter Hintergrund, Fenster des Mac, graue Füllung und Weiß mit der Tönung
    /// einer gewählten Fläche.
    private static let light: [UInt32] = [0xFFFFFF, 0xF2F2F7, 0xECECEC, 0xE5E5EA, 0xCCDEF4]
    private static let dark: [UInt32] = [0x000000, 0x1C1C1E, 0x1E1E1E, 0x2C2C2E, 0x323232, 0x293A4B]
    /// Akzentfarbe des iPad aus `Assets.xcassets`.
    private static func accent() throws -> (light: UInt32, dark: UInt32) {
        struct Asset: Decodable {
            struct Entry: Decodable {
                struct Appearance: Decodable { let value: String }
                struct Color: Decodable { let components: [String: String] }
                let appearances: [Appearance]?
                let color: Color
            }
            let colors: [Entry]
        }
        let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent()
        let file = app.appending(path: "AmiscaraAnnotate/Assets.xcassets/AccentColor.colorset/Contents.json")
        let colors = try JSONDecoder().decode(Asset.self, from: Data(contentsOf: file)).colors
        func hex(dark: Bool) throws -> UInt32 {
            let entry = try XCTUnwrap(colors.first { ($0.appearances?.contains { $0.value == "dark" } ?? false) == dark })
            return try ["red", "green", "blue"].reduce(0) { hex, name in
                let part = try XCTUnwrap(entry.color.components[name].flatMap { UInt32($0.dropFirst(2), radix: 16) })
                return hex << 8 | part
            }
        }
        return (try hex(dark: false), try hex(dark: true))
    }

    private func luminance(_ hex: UInt32) -> Double {
        let linear = [16, 8, 0].map { shift -> Double in
            let value = Double((hex >> UInt32(shift)) & 0xFF) / 255
            return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
    }

    private func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        let (x, y) = (luminance(a), luminance(b))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    func testReadableColorsReach45OnEverySurface() {
        for kind in ReadableStyle.Kind.allCases {
            for increased in [false, true] {
                for (isDark, surfaces) in [(false, Self.light), (true, Self.dark)] {
                    let color = ReadableStyle.hex(kind, dark: isDark, increased: increased)
                    for surface in surfaces {
                        XCTAssertGreaterThanOrEqual(
                            contrast(color, surface), 4.5,
                            "\(kind) auf \(String(surface, radix: 16)), dunkel: \(isDark), erhöht: \(increased)")
                    }
                }
            }
        }
    }

    func testAccentAndProminentButtons() throws {
        let accent = try Self.accent()
        for surface in Self.light { XCTAssertGreaterThanOrEqual(contrast(accent.light, surface), 4.5) }
        for surface in Self.dark { XCTAssertGreaterThanOrEqual(contrast(accent.dark, surface), 4.5) }
        XCTAssertGreaterThanOrEqual(contrast(0xFFFFFF, Color.prominentFillHex), 4.5)
    }

    /// „Kontrast erhöhen“ macht Nebentext stärker, nie schwächer.
    func testIncreasedContrastIsStronger() {
        for (isDark, surface) in [(false, UInt32(0xFFFFFF)), (true, 0x000000)] {
            XCTAssertGreaterThan(
                contrast(ReadableStyle.hex(.secondary, dark: isDark, increased: true), surface),
                contrast(ReadableStyle.hex(.secondary, dark: isDark), surface))
        }
    }
}
