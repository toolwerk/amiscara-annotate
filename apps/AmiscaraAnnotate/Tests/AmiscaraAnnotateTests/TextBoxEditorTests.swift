import AppKit
import SwiftUI
import XCTest

/// Das Feld zum Tippen eines Textfelds in einem echten Fenster (docs/app.md, Abschnitt
/// „Notizen, Textfelder und Formen“): Es hält seinen Text beim Tippen selbst, verliert kein
/// Zeichen und zeigt nach einem Wechsel den Text des geöffneten Felds (#207).
@MainActor
final class TextBoxEditorTests: XCTestCase {
    /// Zählt Neuzeichnen von außen, ohne dass sich das Modell ändert.
    @Observable final class Ticker {
        var count = 0
    }

    /// Das Feld mit einem festen Stand des Modells, der beim Tippen veraltet: So zeichnet die
    /// App ein Feld neu, dessen `editor` noch vom Öffnen stammt.
    private struct Frozen: View {
        let model: MarkupModel
        let editor: MarkupModel.TextBoxEditor
        let ticker: Ticker

        var body: some View {
            // Die Höhe wechselt mit jedem Zählen, damit SwiftUI das Feld neu aufbaut.
            TextBoxEditorView(
                model: model, editor: editor, visible: CGSize(width: 320, height: 360 + CGFloat(ticker.count % 2)))
                .frame(width: 320, height: 360, alignment: .topLeading)
        }
    }

    /// Lässt SwiftUI zeichnen und die Meldungen ausliefern.
    private func settle(_ window: NSWindow) {
        for _ in 0..<5 {
            window.contentView?.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.02))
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

    /// Ein Fenster mit der Überlagerung der App, wie über der Kachelansicht.
    private func window(for model: MarkupModel) -> NSWindow {
        window(with: MarkupOverlay(model: model).frame(width: 320, height: 360))
    }

    private func window(with view: some View) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 360), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: view)
        window.orderFrontRegardless()
        return window
    }

    private func ready(_ libraries: FakeLibraries) async -> MarkupModel {
        libraries.exists = true
        let model = MarkupModel(libraries: libraries, undo: MarkupUndo(), copyText: { _ in })
        model.setDocument(FakeRenderer(pages: 2), url: URL(fileURLWithPath: "/Bibliothek/Statistik/Skript.pdf"))
        await eventually(model.availability == .ready)
        return model
    }

    /// Schnelles Tippen in ein neues, schmales Feld, das dabei mehrmals umbricht und wächst,
    /// mit Neuzeichnen und Neuladen dazwischen: Feld, Modell und geschriebener Text sind
    /// vollständig.
    func testFastTypingIntoANewNarrowFieldKeepsEveryCharacter() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .textbox
        model.beginShapeDrag(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 112, y: 130))
        await model.endShapeDrag()
        XCTAssertEqual(model.textBox?.rect.width, 40)
        let startHeight = model.textBox?.rect.height ?? 0
        let window = window(for: model)
        defer { window.orderOut(nil) }
        settle(window)
        guard let field = find(NSTextView.self, in: window.contentView) else { return XCTFail("kein Feld zum Tippen") }
        window.makeFirstResponder(field)
        let sentence = "Dies ist ein langer Testsatz, der in diesem Textfeld ueber mehrere Zeilen umbrechen soll. abc def ghi jkl"
        // Das letzte Zeichen kommt erst nach dem Prüfen, direkt gefolgt vom Schließen.
        for (index, character) in sentence.dropLast().enumerated() {
            field.setSelectedRange(NSRange(location: (field.string as NSString).length, length: 0))
            field.insertText(String(character), replacementRange: NSRange(location: NSNotFound, length: 0))
            // Sofort im Modell, nicht erst beim nächsten Neuzeichnen: Escape gleich danach schreibt es mit.
            XCTAssertEqual(model.textBox?.text, field.string, "nach Zeichen \(index)")
            if index % 3 == 2 { settle(window) }
            if index % 7 == 6 { model.reload() }
        }
        settle(window)
        let typed = String(sentence.dropLast())
        XCTAssertEqual(field.string, typed, "das Feld")
        XCTAssertEqual(model.textBox?.text, typed, "das Modell")
        XCTAssertGreaterThan(model.textBox?.rect.height ?? 0, startHeight, "das Feld ist gewachsen")
        await eventually(model.textBox?.markup != nil)
        guard let id = model.textBox?.markup else { return XCTFail("kein Textfeld angelegt") }
        // Wie Escape gleich nach dem letzten Zeichen, ohne Neuzeichnen dazwischen.
        field.setSelectedRange(NSRange(location: (field.string as NSString).length, length: 0))
        field.insertText(String(sentence.last ?? "."), replacementRange: NSRange(location: NSNotFound, length: 0))
        model.closeTextBox()
        await eventually(libraries.store.calls.last?.hasPrefix("text \(id) \(sentence) rect ") == true)
    }

    /// Zwei Textfelder nacheinander geöffnet: Das Feld zeigt jeweils den Text des geöffneten,
    /// auch beim direkten Wechsel ohne Zwischenstand.
    func testSwitchingFieldsShowsTheTextOfTheOpenedOne() async {
        let libraries = FakeLibraries()
        for (id, y, text) in [("t1", 100.0, "Erstes Feld"), ("t2", 300.0, "Zweites Feld")] {
            libraries.store.add(
                MarkupItem(
                    id: id, type: .textbox, color: "#FF453A", opacity: 1, page: 1, corners: [], chars: 0..<0,
                    quote: "", note: text, time: Date(), author: nil, own: true,
                    geometry: .rect(CGRect(x: 100, y: y, width: 180, height: 36)), fontSize: 12))
        }
        let model = await ready(libraries)
        await eventually(model.markups.count == 2)
        let window = window(for: model)
        defer { window.orderOut(nil) }
        for (y, text) in [(110.0, "Erstes Feld"), (310.0, "Zweites Feld")] {
            XCTAssertTrue(model.openMenu(page: 1, point: CGPoint(x: 150, y: y), tolerance: 1, location: .zero))
            model.editTextBox()
            settle(window)
            XCTAssertEqual(find(NSTextView.self, in: window.contentView)?.string, text)
        }
    }

    /// Geschlossen und sofort wieder geöffnet, bevor das Schreiben ankommt: Das Feld zeigt den
    /// zuletzt getippten Text an der zuletzt geschriebenen Lage, und Weitertippen hängt an (#298).
    func testReopeningRightAfterClosingShowsTheLastTypedText() async {
        let libraries = FakeLibraries()
        libraries.store.add(
            MarkupItem(
                id: "t1", type: .textbox, color: "#FF453A", opacity: 1, page: 1, corners: [], chars: 0..<0,
                quote: "", note: "Alt", time: Date(), author: nil, own: true,
                geometry: .rect(CGRect(x: 100, y: 100, width: 60, height: 20)), fontSize: 12))
        let model = await ready(libraries)
        await eventually(model.markups.count == 1)
        XCTAssertTrue(model.openMenu(page: 1, point: CGPoint(x: 120, y: 110), tolerance: 1, location: .zero))
        model.editTextBox()
        // Lang genug, dass das schmale Feld umbricht und wächst.
        model.editText("Alt und ein neuer, langer Satz")
        guard let grown = model.textBox?.rect else { return XCTFail("kein Textfeld") }
        XCTAssertGreaterThan(grown.height, 20)
        libraries.store.holdText()
        model.closeTextBox()
        await eventually(libraries.store.textWaitingCount == 1)
        XCTAssertEqual(model.markups.first?.note, "Alt", "das Schreiben beim Schließen steht noch aus")
        XCTAssertTrue(model.openMenu(page: 1, point: CGPoint(x: 120, y: 110), tolerance: 1, location: .zero))
        model.editTextBox()
        XCTAssertEqual(model.textBox?.text, "Alt und ein neuer, langer Satz")
        XCTAssertEqual(model.textBox?.rect, grown)
        model.editText((model.textBox?.text ?? "") + "!")
        model.closeTextBox()
        libraries.store.releaseText()
        await eventually(libraries.store.calls.last?.hasPrefix("text t1 Alt und ein neuer, langer Satz! rect ") == true)
        XCTAssertEqual(model.markups.first?.note, "Alt und ein neuer, langer Satz!")
    }

    /// Dasselbe für ein neues Textfeld, das geschlossen wird, während sein erstes Zeichen es
    /// noch anlegt: Sein ausstehendes Schreiben kennt die Kennung noch nicht (#298).
    func testReopeningANewFieldClosedWhileCreatingShowsTheLastTypedText() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .textbox
        model.beginShapeDrag(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 272, y: 160))
        await model.endShapeDrag()
        libraries.store.holdText()
        // Das erste Zeichen legt das Feld an, das Schließen folgt, bevor es angelegt ist.
        model.editText("N")
        model.editText("Neu dazu")
        model.closeTextBox()
        XCTAssertTrue(model.markups.isEmpty, "das Anlegen läuft noch")
        await eventually(libraries.store.textWaitingCount == 1)
        XCTAssertEqual(model.markups.first?.note, "N", "das Schreiben beim Schließen steht noch aus")
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 100, y: 110), tolerance: 1, location: .zero))
        model.editTextBox()
        XCTAssertEqual(model.textBox?.text, "Neu dazu")
        model.editText((model.textBox?.text ?? "") + "!")
        model.closeTextBox()
        libraries.store.releaseText()
        guard let id = model.markups.first?.id else { return XCTFail("kein Textfeld angelegt") }
        await eventually(libraries.store.calls.last?.hasPrefix("text \(id) Neu dazu! rect ") == true)
        XCTAssertEqual(model.markups.first?.note, "Neu dazu!")
    }

    /// Wird das Feld mit einem veralteten Stand des Modells neu gezeichnet, behält es den
    /// getippten Text, statt auf den Stand vom Öffnen zurückzuspringen (#207).
    func testRedrawingWithAStaleEditorKeepsTheTypedText() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .textbox
        model.beginShapeDrag(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 272, y: 160))
        await model.endShapeDrag()
        guard let editor = model.textBox else { return XCTFail("kein Textfeld") }
        let ticker = Ticker()
        let window = window(with: Frozen(model: model, editor: editor, ticker: ticker))
        defer { window.orderOut(nil) }
        settle(window)
        guard let field = find(NSTextView.self, in: window.contentView) else { return XCTFail("kein Feld zum Tippen") }
        window.makeFirstResponder(field)
        let text = "abc def ghi"
        for character in text {
            field.setSelectedRange(NSRange(location: (field.string as NSString).length, length: 0))
            field.insertText(String(character), replacementRange: NSRange(location: NSNotFound, length: 0))
            ticker.count += 1
            settle(window)
        }
        XCTAssertEqual(field.string, text, "das Feld")
        XCTAssertEqual(model.textBox?.text, text, "das Modell")
    }
}
