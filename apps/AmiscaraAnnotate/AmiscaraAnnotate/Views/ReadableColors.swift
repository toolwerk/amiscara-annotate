// Farben für Text und Symbole der Bedienung, die auf den Flächen der App mindestens 4,5:1
// erreichen (docs/barrierefreiheit.md, Abschnitt „Kontrast“). Die Systemfarben für Nebentext,
// Rot, Orange und Gelb liegen im hellen Modus darunter. Die Farben der Markierungen auf der
// Seite gehören zum Inhalt und bleiben, wie sie sind.
import SwiftUI

/// Eine lesbare Farbe je Erscheinungsbild; mit „Kontrast erhöhen“ eine stärkere, wo es sie gibt.
/// In einer gewählten Zeile mit farbigem Grund ist sie weiß wie der übrige Text.
struct ReadableStyle: ShapeStyle, Equatable {
    enum Kind: CaseIterable {
        case primary, secondary, red, orange, yellow
    }

    let kind: Kind

    func resolve(in environment: EnvironmentValues) -> Color {
        if kind == .primary { return .primary }
        if environment.backgroundProminence == .increased { return .white }
        return Color(
            hex: Self.hex(
                kind, dark: environment.colorScheme == .dark, increased: environment.colorSchemeContrast == .increased))
    }

    /// Die Werte als `RRGGBB`; `ContrastTests` misst sie gegen die Flächen der App.
    static func hex(_ kind: Kind, dark: Bool, increased: Bool = false) -> UInt32 {
        switch kind {
        case .primary: dark ? 0xFFFFFF : 0x000000
        case .secondary: increased ? (dark ? 0xDADAE0 : 0x3A3A3C) : (dark ? 0xBCBCC2 : 0x54545A)
        case .red: dark ? 0xFF918A : 0xB3170D
        case .orange: dark ? 0xFFB340 : 0x8A4600
        case .yellow: dark ? 0xFFD60A : 0x7A5900
        }
    }
}

extension ShapeStyle where Self == ReadableStyle {
    /// Wie `.primary`, für Ausdrücke, die zwischen beiden wählen.
    static var readablePrimary: ReadableStyle { ReadableStyle(kind: .primary) }
    static var readableSecondary: ReadableStyle { ReadableStyle(kind: .secondary) }
    static var readableRed: ReadableStyle { ReadableStyle(kind: .red) }
    static var readableOrange: ReadableStyle { ReadableStyle(kind: .orange) }
    static var readableYellow: ReadableStyle { ReadableStyle(kind: .yellow) }
}

extension Color {
    init(hex: UInt32) {
        self.init(
            .sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255)
    }

    /// Füllung der hervorgehobenen Knöpfe auf dem iPad, auf der weißer Text lesbar ist. Die
    /// Akzentfarbe des dunklen Modus ist für Text auf dunklem Grund gemacht und dafür zu hell.
    static let prominentFillHex: UInt32 = 0x0058C7
}

extension View {
    /// Zahl am Ende einer Zeile in lesbarem Grau, ohne Zahl bei 0 wie `badge(_: Int)`.
    func readableBadge(_ count: Int) -> some View {
        badge(count == 0 ? nil : Text(count, format: .number).foregroundStyle(.readableSecondary))
    }

    /// Der gewählte Wert einer Auswahl in einem Formular in lesbarem Grau; auf dem iPad hat er
    /// sonst nur 3,4:1.
    @ViewBuilder func readablePicker() -> some View {
        #if os(iOS)
        tint(ReadableStyle(kind: .secondary))
        #else
        self
        #endif
    }

    /// Hervorgehobener Knopf mit lesbarer Schrift; auf dem Mac in der Akzentfarbe des Nutzers.
    @ViewBuilder func prominentButton() -> some View {
        #if os(iOS)
        buttonStyle(.borderedProminent).tint(Color(hex: Color.prominentFillHex))
        #else
        buttonStyle(.borderedProminent)
        #endif
    }

    /// Gewählter Zustand einer eigenen Schaltfläche: getönter Grund und ein Rahmen, der ihn auch
    /// ohne die Tönung zeigt (3:1).
    func chosenBackground(_ chosen: Bool, cornerRadius: CGFloat) -> some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius)
        return background(chosen ? Color.accentColor.opacity(0.2) : .clear, in: shape)
            .overlay(shape.strokeBorder(chosen ? Color.accentColor : .clear, lineWidth: 1))
    }
}

/// Knopf zum Löschen auf einer eigenen Fläche. Das Rot des Systems erreicht auf Weiß nur 3,5:1;
/// in Menüs und Rückfragen des Systems bleibt es.
struct DestructiveButton: View {
    let title: LocalizedStringKey
    let action: () -> Void
    @Environment(\.isEnabled) private var isEnabled

    init(_ title: LocalizedStringKey, action: @escaping () -> Void) {
        self.title = title
        self.action = action
    }

    var body: some View {
        Button(role: .destructive, action: action) {
            Text(title).foregroundStyle(isEnabled ? .readableRed : .readableSecondary)
        }
    }
}

/// Abschnitt mit einer Überschrift in lesbarem Grau; das Grau des Systems erreicht für
/// Überschriften in Listen und Formularen nur 3,2:1.
struct TitledSection<Content: View>: View {
    let title: LocalizedStringKey
    @ViewBuilder let content: Content

    init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        Section {
            content
        } header: {
            Text(title).foregroundStyle(.readableSecondary)
        }
    }
}
