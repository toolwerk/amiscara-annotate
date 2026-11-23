// Zurück und Vorwärts über die Sprünge mit Links, ohne AppKit und UIKit, damit die Tests
// sie ohne App prüfen können (docs/app.md, Abschnitt „Links“).
import CoreGraphics

/// Eine Stelle im Dokument: die Seite und der Punkt der Seite, der oben links in der
/// Ansicht steht, in Punkten der angezeigten Seite. `nil` lässt diese Achse der Ansicht,
/// wie sie ist.
struct CanvasLocation: Equatable, Sendable {
    var page: Int
    var left: CGFloat?
    var top: CGFloat?
}

/// Auftrag an die Kachelansicht. Jeder hat eine eigene `id`, damit die Ansicht ihn genau
/// einmal ausführt, auch wenn SwiftUI sie mehrmals mit demselben Stand aktualisiert.
struct CanvasNavigation: Equatable, Sendable {
    enum Action: Equatable, Sendable {
        /// Einem Link an die Stelle folgen. `generation` ist `CanvasController.viewGeneration`
        /// beim Klick: hat sich die Ansicht seitdem bewegt, entfällt der Sprung.
        case follow(CanvasLocation, generation: Int? = nil)
        case back
        case forward
    }

    let id: Int
    let action: Action
}

/// Verlauf der Sprünge über Links wie im Browser: nur Sprünge zählen, nicht Blättern und
/// Scrollen. Höchstens `limit` Stellen, die älteste fällt zuerst weg.
struct NavigationHistory: Equatable {
    static let limit = 100

    private(set) var backStack: [CanvasLocation] = []
    private(set) var forwardStack: [CanvasLocation] = []

    var canGoBack: Bool { !backStack.isEmpty }
    var canGoForward: Bool { !forwardStack.isEmpty }

    /// Ein Sprung ab `from`: die Stelle kommt auf den Zurück-Stapel, Vorwärts leert sich.
    mutating func push(_ from: CanvasLocation) {
        backStack.append(from)
        if backStack.count > Self.limit { backStack.removeFirst(backStack.count - Self.limit) }
        forwardStack.removeAll()
    }

    /// Zurück ab `from`: die vorige Stelle, `from` kommt auf den Vorwärts-Stapel; nil ohne.
    mutating func back(from: CanvasLocation) -> CanvasLocation? {
        guard let target = backStack.popLast() else { return nil }
        forwardStack.append(from)
        return target
    }

    /// Vorwärts ab `from`: die nächste Stelle, `from` kommt auf den Zurück-Stapel; nil ohne.
    mutating func forward(from: CanvasLocation) -> CanvasLocation? {
        guard let target = forwardStack.popLast() else { return nil }
        backStack.append(from)
        return target
    }
}
