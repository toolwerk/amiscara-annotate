import AppKit
import SwiftUI
import XCTest

/// Die Knöpfe Widerrufen und Wiederholen (docs/app.md, Abschnitt „Werkzeugleiste, Palette und
/// Rückgängig“): Sie prüfen sich nach jeder Änderung des Verlaufs neu, aber nie wegen ihrer
/// eigenen Frage an den Verlauf (#200).
@MainActor
final class UndoButtonTests: XCTestCase {
    /// Zählt die Fragen der Knöpfe. Nach `limit` Fragen fragt er den echten Verlauf nicht mehr,
    /// der dabei sonst eine Meldung sendet; so endet auch eine Schleife und der Test hängt nicht.
    private final class CountingUndoManager: UndoManager {
        private(set) var questions = 0
        let limit = 500

        override var canUndo: Bool {
            questions += 1
            return questions <= limit && super.canUndo
        }

        override var canRedo: Bool {
            questions += 1
            return questions <= limit && super.canRedo
        }
    }

    /// Gibt dem Fenster den Verlauf, den SwiftUI als `\.undoManager` weiterreicht.
    private final class History: NSObject, NSWindowDelegate {
        let manager: UndoManager

        init(_ manager: UndoManager) {
            self.manager = manager
        }

        func windowWillReturnUndoManager(_ window: NSWindow) -> UndoManager? { manager }
    }

    private final class Target {}

    /// Merkt die Meldungen, die ohne Warteschlange gleich beim Senden ankommen.
    private final class Recorder: @unchecked Sendable {
        var names: [Notification.Name] = []
    }

    /// Ein Eintrag, der beim Anwenden seinen Gegenschritt einträgt, wie `MarkupUndo`.
    private func register(_ target: Target, in manager: UndoManager) {
        manager.registerUndo(withTarget: target) { [weak self] target in
            MainActor.assumeIsolated { self?.register(target, in: manager) }
        }
    }

    private func withButtons(_ body: (CountingUndoManager, NSWindow) -> Void) {
        let manager = CountingUndoManager()
        manager.groupsByEvent = false
        let history = History(manager)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 60), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        // Feste Darstellung, damit das Bild der Knöpfe nicht von der Einstellung des Rechners abhängt.
        window.appearance = NSAppearance(named: .aqua)
        window.delegate = history
        window.contentView = NSHostingView(rootView: HStack { UndoButton(redo: false); UndoButton(redo: true) })
        window.orderFrontRegardless()
        settle(window)
        body(manager, window)
        window.orderOut(nil)
        window.delegate = nil
        withExtendedLifetime(history) {}
    }

    /// Ob Widerrufen (links) und Wiederholen (rechts) an sind, nach dem gezeichneten Bild:
    /// Ein Knopf, der aus ist, zeichnet blass; gemessen wird die höchste Deckkraft je Hälfte.
    private func states(in window: NSWindow) -> (undo: Bool, redo: Bool) {
        settle(window)
        guard let view = window.contentView, let image = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
            XCTFail("kein Bild der Knöpfe")
            return (false, false)
        }
        view.cacheDisplay(in: view.bounds, to: image)
        var opacity = [CGFloat(0), CGFloat(0)]
        for x in 0..<image.pixelsWide {
            for y in 0..<image.pixelsHigh {
                let half = x < image.pixelsWide / 2 ? 0 : 1
                opacity[half] = max(opacity[half], image.colorAt(x: x, y: y)?.alphaComponent ?? 0)
            }
        }
        return (opacity[0] > 0.6, opacity[1] > 0.6)
    }

    /// Lässt SwiftUI zeichnen und die Meldungen ausliefern.
    private func settle(_ window: NSWindow) {
        for _ in 0..<5 {
            window.contentView?.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        }
    }

    /// Der Fehler aus #200: `canRedo` sendet `NSUndoManagerCheckpoint`. Hörte ein Knopf darauf,
    /// fragte er ohne Ende neu und die App hing beim Start mit voller Last.
    func testButtonsDoNotAskAgainBecauseOfTheirOwnQuestion() {
        withButtons { manager, _ in
            XCTAssertGreaterThan(manager.questions, 0, "die Knöpfe fragen den Verlauf des Fensters")
            XCTAssertLessThan(manager.questions, 20, "die Knöpfe fragen ohne Ende neu")
        }
    }

    /// Eine neue Änderung, Widerrufen, Wiederholen und ein ausgetragener Schritt lassen beide
    /// Knöpfe neu fragen und passend an- oder ausgehen, und danach ist wieder Ruhe.
    func testButtonsAskAgainAfterEachChangeOfTheHistory() {
        withButtons { manager, window in
            let target = Target()
            XCTAssertTrue(states(in: window) == (false, false), "zu Beginn")
            var asked = manager.questions
            manager.beginUndoGrouping()
            register(target, in: manager)
            manager.endUndoGrouping()
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
            XCTAssertGreaterThanOrEqual(manager.questions, asked + 2, "nach einer neuen Änderung")
            XCTAssertTrue(states(in: window) == (true, false), "nach einer neuen Änderung")
            asked = manager.questions
            manager.undo()
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
            XCTAssertGreaterThanOrEqual(manager.questions, asked + 2, "nach dem Widerrufen")
            XCTAssertTrue(states(in: window) == (false, true), "nach dem Widerrufen")
            asked = manager.questions
            manager.redo()
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
            XCTAssertGreaterThanOrEqual(manager.questions, asked + 2, "nach dem Wiederholen")
            XCTAssertTrue(states(in: window) == (true, false), "nach dem Wiederholen")
            asked = manager.questions
            // Wie `MarkupUndo` bei einem veralteten Schritt: austragen, dann melden.
            manager.removeAllActions(withTarget: target)
            NotificationCenter.default.post(name: MarkupUndo.historyChanged, object: manager)
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
            XCTAssertGreaterThanOrEqual(manager.questions, asked + 2, "nach einem ausgetragenen Schritt")
            XCTAssertTrue(states(in: window) == (false, false), "nach einem ausgetragenen Schritt")
            XCTAssertLessThan(manager.questions, 60, "die Knöpfe fragen ohne Ende neu")
        }
    }

    /// Fragen nach `canUndo` und `canRedo` senden keine der Meldungen, auf die die Knöpfe hören;
    /// `NSUndoManagerCheckpoint` gehört deshalb nicht dazu.
    func testQuestionsPostNoneOfTheRefreshNotifications() {
        let manager = UndoManager()
        manager.groupsByEvent = false
        manager.beginUndoGrouping()
        manager.registerUndo(withTarget: Target()) { _ in }
        manager.endUndoGrouping()
        let received = Recorder()
        let names = UndoButton.refreshNotifications + [.NSUndoManagerCheckpoint]
        let observers = names.map { name in
            NotificationCenter.default.addObserver(forName: name, object: manager, queue: nil) { note in
                received.names.append(note.name)
            }
        }
        defer { observers.forEach(NotificationCenter.default.removeObserver) }
        _ = manager.canUndo
        _ = manager.canRedo
        XCTAssertFalse(UndoButton.refreshNotifications.contains(.NSUndoManagerCheckpoint))
        XCTAssertTrue(
            received.names.allSatisfy { !UndoButton.refreshNotifications.contains($0) },
            "Fragen senden \(received.names)")
        XCTAssertTrue(received.names.contains(.NSUndoManagerCheckpoint), "canRedo sendet NSUndoManagerCheckpoint")
    }

    /// Mit Gruppen nach Ereignis (wie im Fenster) meldet ein Eintrag außerhalb einer Gruppe das
    /// Schließen seiner Gruppe am Ende des Durchlaufs, die Knöpfe erfahren also davon.
    func testAnEntryOutsideAGroupIsReportedAtTheEndOfTheRunLoop() {
        let manager = UndoManager()
        let closed = Recorder()
        let observer = NotificationCenter.default.addObserver(
            forName: .NSUndoManagerDidCloseUndoGroup, object: manager, queue: nil
        ) { note in closed.names.append(note.name) }
        defer { NotificationCenter.default.removeObserver(observer) }
        let target = Target()
        manager.registerUndo(withTarget: target) { _ in }
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        XCTAssertFalse(closed.names.isEmpty)
        XCTAssertTrue(manager.canUndo)
    }
}
