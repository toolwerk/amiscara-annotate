// Werkzeugkasten der App: die Farbe für das nächste Werkzeug, die Breite je Werkzeug und
// die Favoriten aus Werkzeug, Farbe und Breite. Breiten und Favoriten bleiben auf dem Gerät
// in `settings.toml` (docs/app.md, Abschnitt „Werkzeugleiste, Palette und Rückgängig“);
// ohne die Typen des Kerns, die Tests geben eine Attrappe der Ablage.
import CoreGraphics
import Foundation
import Observation

/// Ein Werkzeug mit Breite oder als Favorit (wie `Tool` im Kern).
enum ToolChoice: String, CaseIterable, Hashable, Sendable {
    case pen, marker, fountain
    case highlight, underline, strikeout, squiggly
    case rect, ellipse, line, arrow
    case note, textbox

    /// Grundbreite in Punkten der Seite, die die Breite vervielfacht; nil ohne Breite.
    var baseWidth: CGFloat? {
        switch self {
        case .pen: 2
        case .marker: 12
        case .fountain: 3
        case .rect, .ellipse, .line, .arrow: 2
        case .highlight, .underline, .strikeout, .squiggly, .note, .textbox: nil
        }
    }

    /// Das Werkzeug der Werkzeugleiste dazu.
    var tool: MarkupModel.Tool {
        switch self {
        case .pen: .ink(.pen)
        case .marker: .ink(.marker)
        case .fountain: .ink(.fountainPen)
        case .highlight: .text(.highlight)
        case .underline: .text(.underline)
        case .strikeout: .text(.strikeout)
        case .squiggly: .text(.squiggly)
        case .rect: .shape(.rect)
        case .ellipse: .shape(.ellipse)
        case .line: .shape(.line)
        case .arrow: .shape(.arrow)
        case .note: .note
        case .textbox: .textbox
        }
    }

    /// Die Wahl zu einem Werkzeug; nil für Hand, Radierer und unbekannte Arten.
    init?(_ tool: MarkupModel.Tool) {
        switch tool {
        case .ink(.pen): self = .pen
        case .ink(.marker): self = .marker
        case .ink(.fountainPen): self = .fountain
        case .text(.highlight): self = .highlight
        case .text(.underline): self = .underline
        case .text(.strikeout): self = .strikeout
        case .text(.squiggly): self = .squiggly
        case .shape(.rect): self = .rect
        case .shape(.ellipse): self = .ellipse
        case .shape(.line): self = .line
        case .shape(.arrow): self = .arrow
        case .note: self = .note
        case .textbox: self = .textbox
        default: return nil
        }
    }

    /// Die Wahl zur Art einer Form; nil für alle anderen Arten.
    init?(shape type: MarkupType) {
        switch type {
        case .rect: self = .rect
        case .ellipse: self = .ellipse
        case .line: self = .line
        case .arrow: self = .arrow
        default: return nil
        }
    }
}

/// Breite eines Werkzeugs als Faktor auf seine Grundbreite.
enum LineWeight: String, CaseIterable, Hashable, Sendable {
    case thin, medium, thick

    var factor: CGFloat {
        switch self {
        case .thin: 0.5
        case .medium: 1
        case .thick: 2
        }
    }

    var title: String {
        switch self {
        case .thin: String(localized: "Fein")
        case .medium: String(localized: "Mittel")
        case .thick: String(localized: "Kräftig")
        }
    }

    /// Durchmesser des Punkts, der die Breite in Menü und Palette zeigt.
    var dotSize: CGFloat {
        switch self {
        case .thin: 4
        case .medium: 8
        case .thick: 13
        }
    }

    /// Die Breite, die einer Linienbreite `width` bei Grundbreite `base` am nächsten liegt.
    static func nearest(to width: CGFloat, base: CGFloat) -> LineWeight {
        allCases.min { abs($0.factor * base - width) < abs($1.factor * base - width) } ?? .medium
    }
}

/// Ein Favorit: Werkzeug, Farbe (`#RRGGBB`) und Breite.
struct ToolPreset: Equatable, Hashable, Identifiable, Sendable {
    var tool: ToolChoice
    var color: String
    var weight: LineWeight

    var id: String { "\(tool.rawValue)-\(color.uppercased())-\(weight.rawValue)" }
}

/// Breiten und Favoriten dieses Geräts; in der App `CoreToolStore`, in den Tests eine
/// Attrappe. Lesen gilt dem Stand beim Start, Schreiben läuft außerhalb des Main Actors.
protocol ToolSettingsStore: AnyObject, Sendable {
    func load() -> (weights: [ToolChoice: LineWeight], presets: [ToolPreset])
    func setWeight(_ weight: LineWeight, for tool: ToolChoice)
    func setPresets(_ presets: [ToolPreset])
}

@MainActor
@Observable
final class ToolBox {
    /// Höchstens so viele Favoriten (wie im Kern).
    static let maxPresets = 12

    /// Farbe für das nächste Werkzeug und die nächste Markierung: die zuletzt gewählte.
    var color = MarkupColor.defaults[0].hex
    private(set) var weights: [ToolChoice: LineWeight]
    private(set) var presets: [ToolPreset]

    @ObservationIgnored private let store: (any ToolSettingsStore)?

    /// Ohne `store` bleibt alles nur im Speicher, mit den Favoriten ab Werk.
    init(store: (any ToolSettingsStore)?) {
        self.store = store
        if let loaded = store?.load() {
            weights = loaded.weights
            presets = loaded.presets
        } else {
            weights = [:]
            presets = [
                ToolPreset(tool: .marker, color: "#FFD60A", weight: .medium),
                ToolPreset(tool: .pen, color: "#FF453A", weight: .medium),
            ]
        }
    }

    func weight(for tool: ToolChoice) -> LineWeight { weights[tool] ?? .medium }

    func setWeight(_ weight: LineWeight, for tool: ToolChoice) {
        guard self.weight(for: tool) != weight else { return }
        weights[tool] = weight
        store?.setWeight(weight, for: tool)
    }

    /// Breite des Werkzeugs in Punkten der Seite; nil ohne Breite.
    func width(for tool: ToolChoice) -> CGFloat? {
        tool.baseWidth.map { $0 * weight(for: tool).factor }
    }

    /// Breite eines Strichs der Freihand mit `tool`.
    func inkWidth(_ tool: InkTool) -> CGFloat {
        switch tool {
        case .pen: width(for: .pen) ?? tool.width
        case .marker: width(for: .marker) ?? tool.width
        case .fountainPen: width(for: .fountain) ?? tool.width
        case .other: tool.width
        }
    }

    /// Sichert Werkzeug, Farbe und Breite von jetzt als Favorit; false, wenn es ihn schon
    /// gibt oder kein Platz mehr ist.
    @discardableResult
    func addPreset(tool: ToolChoice) -> Bool {
        let preset = ToolPreset(tool: tool, color: color, weight: weight(for: tool))
        guard presets.count < Self.maxPresets, !presets.contains(where: { $0.id == preset.id }) else { return false }
        presets.append(preset)
        store?.setPresets(presets)
        return true
    }

    func removePreset(_ preset: ToolPreset) {
        presets.removeAll { $0.id == preset.id }
        store?.setPresets(presets)
    }

    /// Ob sich `preset` um `offset` Plätze verschieben lässt.
    func canMove(_ preset: ToolPreset, by offset: Int) -> Bool {
        presets.firstIndex { $0.id == preset.id }.map { presets.indices.contains($0 + offset) } ?? false
    }

    /// Verschiebt den Favoriten um `offset` Plätze, -1 nach vorn.
    func movePreset(_ preset: ToolPreset, by offset: Int) {
        guard canMove(preset, by: offset), let index = presets.firstIndex(where: { $0.id == preset.id }) else { return }
        presets.insert(presets.remove(at: index), at: index + offset)
        store?.setPresets(presets)
    }
}
