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

    /// Notiz oder Textfeld des Modells, zum Tippen in einem eigenen Fenster.
    private struct Editors: View {
        let model: MarkupModel

        var body: some View {
            ZStack(alignment: .topLeading) {
                if let note = model.note { NotePopover(model: model, editor: note) }
                if let box = model.textBox {
                    TextBoxEditorView(model: model, editor: box, visible: CGSize(width: 320, height: 360))
                        .id(box.key)
                }
            }
            .frame(width: 320, height: 360, alignment: .topLeading)
        }
    }

    /// `groupsByEvent` wie im Fenster der App; aus, wo die Tests selbst Gruppen bilden.
    private func withButtons(groupsByEvent: Bool = false, _ body: (CountingUndoManager, NSWindow) -> Void) {
        let manager = CountingUndoManager()
        manager.groupsByEvent = groupsByEvent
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

    /// Wartet, bis `condition` gilt, höchstens fünf Sekunden.
    private func eventually(
        _ condition: @autoclosure () -> Bool, file: StaticString = #filePath, line: UInt = #line
    ) async {
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(5))
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }

    private func find<Found: NSView>(_ type: Found.Type, in view: NSView?) -> Found? {
        guard let view else { return nil }
        if let view = view as? Found { return view }
        return view.subviews.lazy.compactMap { self.find(type, in: $0) }.first
    }

    /// Der erste Fall aus #206: Was man in einer Notiz oder einem Textfeld tippt, steht im
    /// Verlauf des Fensters; „Fertig“ oder Schließen nimmt das Feld weg, und das System trägt
    /// das Tippen dabei ohne Meldung wieder aus. Die Knöpfe gehen danach aus, statt an zu
    /// bleiben und beim Klick nichts zu tun.
    func testButtonsGoOffWhenATextFieldTakesItsTypingAlong() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.add(
            MarkupItem(
                id: "m1", type: .highlight, color: "#FFD60A", opacity: 0.4, page: 0, corners: [], chars: 2..<6,
                quote: "Wort", note: "Alt", time: Date(), author: nil, own: true))
        libraries.store.add(
            MarkupItem(
                id: "t1", type: .textbox, color: "#FF453A", opacity: 1, page: 1, corners: [], chars: 0..<0, quote: "",
                note: "Feld", time: Date(), author: nil, own: true,
                geometry: .rect(CGRect(x: 100, y: 100, width: 180, height: 36)), fontSize: 12))
        let model = MarkupModel(libraries: libraries, undo: MarkupUndo(), copyText: { _ in })
        model.setDocument(FakeRenderer(pages: 2), url: URL(fileURLWithPath: "/Bibliothek/Statistik/Skript.pdf"))
        await eventually(model.availability == .ready && model.markups.count == 2)
        withButtons(groupsByEvent: true) { manager, window in
            // Ein zweites Fenster mit demselben Verlauf, wie Werkzeugleiste und Hälfte im Fenster der App.
            let history = History(manager)
            let editors = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 320, height: 360), styleMask: [.titled],
                backing: .buffered, defer: false)
            editors.isReleasedWhenClosed = false
            editors.delegate = history
            editors.contentView = NSHostingView(rootView: Editors(model: model))
            editors.orderFrontRegardless()
            let fields: [(name: String, open: () -> Void, close: () -> Void)] = [
                (
                    "Notiz",
                    {
                        model.openNote(for: "m1", at: .zero)
                        model.setNoteEditing(true)
                    }, { model.setNoteEditing(false) }
                ),
                (
                    "Textfeld",
                    {
                        _ = model.openMenu(page: 1, point: CGPoint(x: 150, y: 110), tolerance: 1, location: .zero)
                        model.editTextBox()
                    }, { model.closeTextBox() }
                ),
            ]
            for field in fields {
                field.open()
                settle(editors)
                guard let text = find(NSTextView.self, in: editors.contentView) else {
                    XCTFail("\(field.name): kein Feld zum Tippen")
                    continue
                }
                editors.makeFirstResponder(text)
                text.setSelectedRange(NSRange(location: (text.string as NSString).length, length: 0))
                text.insertText(" Wort", replacementRange: NSRange(location: NSNotFound, length: 0))
                settle(editors)
                XCTAssertTrue(manager.canUndo, "\(field.name): das Tippen steht im Verlauf")
                XCTAssertTrue(states(in: window) == (true, false), "\(field.name): beim Tippen")
                field.close()
                settle(editors)
                XCTAssertNil(find(NSTextView.self, in: editors.contentView), "\(field.name): das Feld ist weg")
                XCTAssertFalse(manager.canUndo, "\(field.name): das System trägt das Tippen aus")
                XCTAssertTrue(states(in: window) == (false, false), "\(field.name): nach dem Schließen")
            }
            XCTAssertLessThan(manager.questions, 100, "die Knöpfe fragen ohne Ende neu")
            editors.orderOut(nil)
            editors.delegate = nil
            withExtendedLifetime(history) {}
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
