// Schwebende Palette des iPad: Werkzeuge, Farben, Breiten, Favoriten, Widerrufen und
// Wiederholen über den Hälften, an jeden Rand ziehbar und einklappbar (docs/app.md,
// Abschnitt „Werkzeugleiste, Palette und Rückgängig“). Doppeltipp und Squeeze des Pencil
// folgen der Einstellung des Systems.
#if os(iOS)
import SwiftUI

/// Rand, an dem die Palette steht.
enum PaletteEdge: String, CaseIterable {
    case leading, trailing, top, bottom

    var isVertical: Bool { self == .leading || self == .trailing }

    /// Der Rand, dem `point` in einer Fläche der Größe `size` am nächsten liegt.
    static func nearest(to point: CGPoint, in size: CGSize) -> PaletteEdge {
        let distances: [(PaletteEdge, CGFloat)] = [
            (.leading, point.x), (.trailing, size.width - point.x), (.top, point.y), (.bottom, size.height - point.y),
        ]
        return distances.min { $0.1 < $1.1 }?.0 ?? .leading
    }

    var alignment: Alignment {
        switch self {
        case .leading: .leading
        case .trailing: .trailing
        case .top: .top
        case .bottom: .bottom
        }
    }
}

extension PaletteEdge {
    /// Lage und Einklappen der Palette in `UserDefaults`, auch für die Einstellungen.
    static let storageKey = "toolPaletteEdge"
    static let collapsedKey = "toolPaletteCollapsed"
}

struct ToolPalette: View {
    /// Markierungen der aktiven Hälfte; die Palette steht nur, wenn sie markieren kann.
    let markups: MarkupModel?

    @AppStorage(PaletteEdge.storageKey) private var edgeName = PaletteEdge.leading.rawValue
    @AppStorage(PaletteEdge.collapsedKey) private var collapsed = false
    @Environment(\.preferredPencilDoubleTapAction) private var doubleTapAction
    @Environment(\.preferredPencilSqueezeAction) private var squeezeAction
    /// Weg der Palette beim Ziehen am Griff.
    @State private var drag: CGSize = .zero
    @State private var showsPresets = false

    private var edge: PaletteEdge { PaletteEdge(rawValue: edgeName) ?? .leading }

    var body: some View {
        GeometryReader { proxy in
            if let markups, markups.canMark {
                palette(markups)
                    .offset(drag)
                    .padding(12)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: edge.alignment)
                    .gesture(
                        DragGesture(coordinateSpace: .named("toolPalette"))
                            .onChanged { value in drag = value.translation }
                            .onEnded { value in
                                // Am Rand, dem das Ende des Ziehens am nächsten liegt, rastet sie ein.
                                edgeName = PaletteEdge.nearest(to: value.location, in: proxy.size).rawValue
                                drag = .zero
                            })
                    .onPencilDoubleTap { _ in doubleTap(markups) }
                    .onPencilSqueeze { phase in
                        if case .ended = phase { squeeze(markups) }
                    }
                    .animation(.snappy, value: edgeName)
                    .animation(.snappy, value: collapsed)
            }
        }
        .coordinateSpace(.named("toolPalette"))
    }

    @ViewBuilder private func palette(_ markups: MarkupModel) -> some View {
        if collapsed {
            Button {
                collapsed = false
            } label: {
                Image(systemName: ToolLabel.of(markups.tool).1)
                    .font(.title3)
                    .frame(width: 44, height: 44)
                    .overlaySurface(Circle())
                    .shadow(radius: 4, y: 1)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Werkzeuge zeigen")
        } else {
            let layout = edge.isVertical ? AnyLayout(VStackLayout(spacing: 6)) : AnyLayout(HStackLayout(spacing: 6))
            layout {
                Button {
                    collapsed = true
                } label: {
                    Capsule()
                        .fill(.readableSecondary)
                        .frame(width: edge.isVertical ? 28 : 5, height: edge.isVertical ? 5 : 28)
                        .frame(width: 36, height: 36)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Werkzeuge einklappen")
                InkToolMenu(markups: markups, tools: [.pen, .fountainPen])
                ToolToggle(markups: markups, tool: .ink(.marker))
                ToolToggle(markups: markups, tool: .eraser)
                ShapeToolMenu(markups: markups)
                ToolToggle(markups: markups, tool: .note)
                ToolToggle(markups: markups, tool: .textbox)
                divider
                ColorSwatches(markups: markups, size: 22)
                divider
                WeightPicker(markups: markups)
                divider
                Button {
                    showsPresets = true
                } label: {
                    Label("Favoriten", systemImage: "star").labelStyle(.iconOnly)
                }
                .popover(isPresented: $showsPresets) {
                    VStack(alignment: .leading, spacing: 8) {
                        Menu("Favoriten") { PresetMenuItems(markups: markups) }
                        ForEach(markups.toolBox.presets) { preset in
                            Button(ToolLabel.of(preset)) {
                                markups.apply(preset)
                                showsPresets = false
                            }
                            .disabled(!markups.canMark)
                        }
                    }
                    .padding()
                    .opaquePopover()
                }
                UndoButton(redo: false)
                UndoButton(redo: true)
            }
            .buttonStyle(.borderless)
            .padding(6)
            .overlaySurface(RoundedRectangle(cornerRadius: 14))
            .shadow(radius: 6, y: 2)
        }
    }

    private var divider: some View {
        Divider().frame(width: edge.isVertical ? 28 : nil, height: edge.isVertical ? nil : 28)
    }

    /// Doppeltipp auf den Pencil nach der Einstellung des Systems.
    private func doubleTap(_ markups: MarkupModel) {
        switch doubleTapAction {
        case .switchEraser: markups.toggleEraser()
        case .switchPrevious: markups.switchToPrevious()
        case .showColorPalette, .showInkAttributes, .showContextualPalette: collapsed = false
        default: break
        }
    }

    /// Squeeze des Pencil: die Favoriten, sonst wie die Einstellung des Systems.
    private func squeeze(_ markups: MarkupModel) {
        switch squeezeAction {
        case .switchEraser: markups.toggleEraser()
        case .switchPrevious: markups.switchToPrevious()
        case .showContextualPalette, .showColorPalette, .showInkAttributes:
            collapsed = false
            showsPresets = true
        default: break
        }
    }
}
#endif
