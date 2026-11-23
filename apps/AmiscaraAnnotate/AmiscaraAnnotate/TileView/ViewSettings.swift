// Ansicht und Zoom einer Hälfte, ohne AppKit und UIKit (docs/app.md); gespeichert mit
// dem Zustand des Fensters (WorkspaceState).
import CoreGraphics

/// Wie die Seiten stehen: fortlaufend untereinander, fortlaufend nebeneinander oder
/// geblättert.
enum ViewMode: String, CaseIterable, Codable, Sendable {
    /// Alle Seiten untereinander, gescrollt.
    case continuous
    /// Alle Seiten nebeneinander, seitwärts gescrollt.
    case continuousHorizontal
    /// Eine Seite füllt das Fenster, weiter geht es per Blättern.
    case singlePage
    /// Zwei Seiten nebeneinander wie ein aufgeschlagenes Buch, geblättert.
    case twoPages

    /// Ob Einzel- oder Doppelseite: eine Zeile zur Zeit, weiter per Blättern.
    var isPaged: Bool { self == .singlePage || self == .twoPages }

    /// Richtung, in der die Zeilen aufeinander folgen: nur fortlaufend horizontal
    /// stehen sie nebeneinander.
    var axis: LayoutAxis { self == .continuousHorizontal ? .horizontal : .vertical }
}

/// Richtung, in der die Zeilen eines Layouts aufeinander folgen.
enum LayoutAxis: Sendable {
    /// Zeilen von oben nach unten.
    case vertical
    /// Zeilen von links nach rechts.
    case horizontal
}

/// Zoom als Bildschirmpunkte je PDF-Punkt; 1 entspricht 100 %.
enum ZoomMode: Hashable, Codable, Sendable {
    /// Die breiteste Zeile füllt die Fensterbreite.
    case fitWidth
    /// Die aktuelle Zeile passt ganz ins Fenster, fortlaufend jede Zeile.
    case fitPage
    /// Fester Wert aus Geste, Menü oder Tastatur.
    case free(CGFloat)
}

/// Ansicht, Deckblatt und Zoom einer Hälfte.
struct ViewSettings: Hashable, Codable, Sendable {
    var mode: ViewMode
    /// Doppelseite: die erste Seite steht allein, dann 2|3, 4|5 …
    var coverAlone: Bool
    var zoom: ZoomMode

    /// Grenzen des Zooms, 10 % bis 800 %.
    static let zoomRange: ClosedRange<CGFloat> = 0.1...8
    /// Stufen für Vergrößern und Verkleinern.
    static let zoomSteps: [CGFloat] = [0.1, 0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4, 6, 8]

    init(mode: ViewMode = .continuous, coverAlone: Bool = true, zoom: ZoomMode? = nil) {
        self.mode = mode
        self.coverAlone = coverAlone
        self.zoom = zoom ?? Self.defaultZoom(for: mode)
    }

    /// Fortlaufend (vertikal) auf Seitenbreite, fortlaufend horizontal, Einzel- und
    /// Doppelseite auf ganze Seite.
    static func defaultZoom(for mode: ViewMode) -> ZoomMode {
        mode == .continuous ? .fitWidth : .fitPage
    }

    /// Neue Ansicht: der Zoom geht auf den Standard der Ansicht zurück.
    mutating func setMode(_ mode: ViewMode) {
        self.mode = mode
        zoom = Self.defaultZoom(for: mode)
    }

    /// Nächste Stufe über `zoom`, höchstens die Obergrenze.
    static func zoomIn(from zoom: CGFloat) -> CGFloat {
        zoomSteps.first { $0 > zoom + 0.001 } ?? zoomRange.upperBound
    }

    /// Nächste Stufe unter `zoom`, mindestens die Untergrenze.
    static func zoomOut(from zoom: CGFloat) -> CGFloat {
        zoomSteps.last { $0 < zoom - 0.001 } ?? zoomRange.lowerBound
    }

    /// `zoom` in den Grenzen; nicht endliche Werte werden 1.
    static func clamp(_ zoom: CGFloat) -> CGFloat {
        guard zoom.isFinite, zoom > 0 else { return 1 }
        return min(max(zoom, zoomRange.lowerBound), zoomRange.upperBound)
    }
}
