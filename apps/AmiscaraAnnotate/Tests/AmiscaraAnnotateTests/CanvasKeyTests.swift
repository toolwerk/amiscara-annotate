import AppKit
import SwiftUI
import XCTest

/// Tasten der Kachelansicht in einem echten Fenster (docs/app.md, Abschnitte „Blättern auf dem
/// Mac“, „Markierungen“, „Notizen, Textfelder und Formen“ und „Freihand“): Dokument öffnen, in
/// die Seite klicken oder ziehen, Taste. Ein Klick gibt der Scroll-Ansicht den Fokus; lehnte sie
/// ihn ab, bekäme ihn das Fenster und Escape, Rückschritt, Entf und ⌘C kämen nie an (#208).
@MainActor
final class CanvasKeyTests: XCTestCase {
    private let file = URL(fileURLWithPath: "/Bibliothek/Statistik/Skript.pdf")
    private var copied: [String] = []

    /// Die Hälfte wie in `PaneSplit`: Kachelansicht mit den Markierungen darüber.
    private struct Pane: View {
        let model: MarkupModel
        let document: FakeRenderer
        let queue: TileRenderQueue
        var isActive = true
        var settings = ViewSettings(zoom: .free(1))
        var onActivate: () -> Void = {}
        var onViewChange: (Int) -> Void = { _ in }
        @Environment(\.undoManager) private var undoManager

        var body: some View {
            DocumentCanvas(
                document: document, settings: settings, style: .normal, isActive: isActive, navigation: nil,
                onViewChange: { page, _ in onViewChange(page) }, onUserZoom: { _ in }, onHistoryChange: { _, _ in },
                onTap: { tap in
                    model.tapped(
                        page: tap.page, point: tap.point, tolerance: tap.markupTolerance, location: tap.location,
                        zoom: tap.zoom)
                },
                onActivate: onActivate,
                queue: queue,
                markups: model.displayed,
                selection: model.selection,
                selectedShape: model.selectionMark(zoom: 1),
                toolActive: model.placingTool,
                inkStyle: model.inkStyle,
                onInk: { page, stroke in model.addInk(page: page, stroke: stroke) },
                pointer: model.pointer,
                history: undoManager,
                onSelect: { event in
                    switch event {
                    case .began(let page, let point, let tolerance):
                        Task { await model.beginSelection(page: page, point: point, tolerance: tolerance) }
                    case .moved(let point):
                        Task { await model.moveSelection(to: point) }
                    case .ended(let location):
                        model.endSelection(at: location)
                    case .cancelled:
                        model.clearSelection()
                        model.cancelShapes()
                    }
                },
                claimsShapeDrag: { page, point, tolerance, zoom, anyShape in
                    model.claimsDrag(page: page, point: point, tolerance: tolerance, zoom: zoom, anyShape: anyShape)
                },
                onShape: { event in
                    switch event {
                    case .began(let page, let point, let tolerance, let location, let zoom):
                        model.beginShapeDrag(page: page, point: point, tolerance: tolerance, location: location, zoom: zoom)
                    case .moved(let point):
                        model.moveShapeDrag(to: point)
                    case .ended:
                        Task { await model.endShapeDrag() }
                    case .cancelled:
                        model.cancelShapes()
                    }
                },
                onDeleteKey: { model.deleteSelectedShape() },
                onSecondaryClick: { tap in
                    model.openMenu(
                        page: tap.page, point: tap.point, tolerance: tap.markupTolerance, location: tap.location,
                        zoom: tap.zoom)
                },
                onCopy: { Task { await model.copy() } },
                canCopy: { model.canCopy },
                accessibility: CanvasAccessibility(
                    colors: model.colors, lastColor: model.lastColor, canMark: model.canMark),
                onAccessibility: { model.perform($0) },
                geometry: model.canvas,
                onExtend: { model.extendSelection($0) },
                onMoveInsertion: { model.moveInsertion($0) },
                onConfirm: { model.confirm() },
                onEscape: { model.escapeNote() },
                onToolKey: { ToolKey.choose($0, in: model) }
            )
            .overlay { MarkupOverlay(model: model) }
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

    /// Lässt SwiftUI zeichnen und die Ansicht nachziehen.
    private func settle(_ window: NSWindow) {
        for _ in 0..<5 {
            window.contentView?.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        }
    }

    private func find<Found: NSView>(_ type: Found.Type, in view: NSView) -> Found? {
        if let view = view as? Found { return view }
        return view.subviews.lazy.compactMap { self.find(type, in: $0) }.first
    }

    /// Ein Rechteck auf der ersten Seite bei 100, 100 mit 200 x 150 Punkten; Dokument geladen.
    /// `copyAllowed`: ob das PDF das Kopieren erlaubt (#284).
    private func open(_ libraries: FakeLibraries, copyAllowed: Bool = true) async -> MarkupModel {
        libraries.exists = true
        libraries.store.add(
            MarkupItem(
                id: "s1", type: .rect, color: "#FF453A", opacity: 1, page: 0, corners: [], chars: 0..<0, quote: "",
                note: nil, time: Date(), author: nil, own: true,
                geometry: .rect(CGRect(x: 100, y: 100, width: 200, height: 150)), lineWidth: 2))
        let model = MarkupModel(
            libraries: libraries, undo: MarkupUndo(), copyText: { [weak self] in self?.copied.append($0) })
        let document = FakeRenderer(pages: 2)
        if !copyAllowed { await document.denyCopy() }
        model.setDocument(document, url: file)
        await eventually(model.availability == .ready && model.markups.count == 1 && model.canCopy == copyAllowed)
        return model
    }

    private func withWindow(
        _ model: MarkupModel, isActive: Bool = true, settings: ViewSettings = ViewSettings(zoom: .free(1)),
        onActivate: @escaping () -> Void = {}, onViewChange: @escaping (Int) -> Void = { _ in },
        _ body: (NSWindow, CanvasDocumentView) async -> Void
    ) async {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 700, height: 900), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(
            rootView: Pane(
                model: model, document: FakeRenderer(pages: 2), queue: TileRenderQueue(), isActive: isActive,
                settings: settings, onActivate: onActivate, onViewChange: onViewChange))
        window.orderFrontRegardless()
        settle(window)
        guard let content = window.contentView, let canvas = find(CanvasDocumentView.self, in: content) else {
            XCTFail("keine Kachelansicht")
            return
        }
        await body(window, canvas)
        window.orderOut(nil)
    }

    /// Maus an Punkten der ersten Seite (Zoom 1): drücken am ersten, ziehen über die mittleren,
    /// loslassen am letzten (für ein Ziehen also am selben wie der vorletzte). Die Ereignisse gehen an die Ansicht unter dem Zeiger, wie
    /// `NSWindow.sendEvent` sie verteilt: Das Fenster eines Tests ohne aktive App wird nicht
    /// Hauptfenster und gäbe den ersten Klick sonst nicht weiter.
    private func mouse(_ points: [CGPoint], in canvas: CanvasDocumentView, window: NSWindow) async {
        guard let content = window.contentView, let first = points.first else { return }
        let start = canvas.convert(NSPoint(x: TileLayout.margin + first.x, y: TileLayout.margin + first.y), to: nil)
        guard let target = content.hitTest(content.convert(start, from: nil)) else { return XCTFail("nichts getroffen") }
        XCTAssertTrue(target === canvas, "der Klick trifft die Seite, nicht \(target)")
        for (index, point) in points.enumerated() {
            let type: NSEvent.EventType =
                index == 0 ? .leftMouseDown : index == points.count - 1 ? .leftMouseUp : .leftMouseDragged
            let location = canvas.convert(
                NSPoint(x: TileLayout.margin + point.x, y: TileLayout.margin + point.y), to: nil)
            guard
                let event = NSEvent.mouseEvent(
                    with: type, location: location, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)
            else { return XCTFail("kein Ereignis") }
            switch type {
            case .leftMouseDown: target.mouseDown(with: event)
            case .leftMouseDragged: target.mouseDragged(with: event)
            default: target.mouseUp(with: event)
            }
            // Zwischen zwei Ereignissen laufen die Abfragen des Modells wie in der App.
            try? await Task.sleep(for: .milliseconds(50))
        }
        settle(window)
    }

    /// Eine Taste wie vom System: erst als Tastenkürzel, sonst an den Erstantworter.
    private func press(
        _ keyCode: UInt16, _ characters: String, _ flags: NSEvent.ModifierFlags = [], in window: NSWindow
    ) {
        guard
            let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode)
        else { return XCTFail("kein Ereignis") }
        if !window.performKeyEquivalent(with: event) { window.sendEvent(event) }
        settle(window)
    }

    private func assertCanvasHasFocus(_ window: NSWindow, line: UInt = #line) {
        XCTAssertTrue(
            window.firstResponder is CanvasScrollView,
            "Erstantworter ist \(String(describing: window.firstResponder))", line: line)
    }

    /// Nach dem Öffnen hat die aktive Hälfte den Fokus ohne Klick, für die Tasten zum Blättern;
    /// in der Einzelseite blättert → weiter.
    func testOpeningGivesTheActiveHalfFocusAndArrowsFlip() async {
        let model = await open(FakeLibraries())
        var pages: [Int] = []
        await withWindow(model, settings: ViewSettings(mode: .singlePage), onViewChange: { page in pages.append(page) }) {
            window, _ in
            assertCanvasHasFocus(window)
            press(124, "\u{f703}", in: window)
            await eventually(pages.last == 1)
        }
    }

    /// Klick auf den Rand der Form wählt sie aus; Escape hebt Auswahl und Menü auf.
    func testEscapeDeselectsAClickedShape() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, canvas in
            await mouse([CGPoint(x: 100, y: 175), CGPoint(x: 100, y: 175)], in: canvas, window: window)
            XCTAssertEqual(model.selectedShape, "s1")
            XCTAssertNotNil(model.menu)
            assertCanvasHasFocus(window)
            press(53, "\u{1b}", in: window)
            XCTAssertNil(model.selectedShape)
            XCTAssertNil(model.menu)
        }
    }

    /// Rückschritt und Entf löschen die angeklickte Form.
    func testBackspaceAndForwardDeleteDeleteAClickedShape() async {
        for (keyCode, characters) in [(UInt16(51), "\u{7f}"), (117, "\u{f728}")] {
            let libraries = FakeLibraries()
            let model = await open(libraries)
            await withWindow(model) { window, canvas in
                await mouse([CGPoint(x: 100, y: 175), CGPoint(x: 100, y: 175)], in: canvas, window: window)
                XCTAssertEqual(model.selectedShape, "s1")
                assertCanvasHasFocus(window)
                press(keyCode, characters, in: window)
                await eventually(model.markups.isEmpty)
                XCTAssertTrue(libraries.store.calls.contains("delete s1"), "\(libraries.store.calls)")
            }
        }
    }

    /// Mit der Freihand zeichnet Ziehen einen Strich; Escape legt das Werkzeug danach ab.
    func testEscapePutsTheInkToolAwayAfterAStroke() async {
        let libraries = FakeLibraries()
        let model = await open(libraries)
        model.tool = .ink(.pen)
        await withWindow(model) { window, canvas in
            XCTAssertNotNil(model.inkStyle)
            await mouse(
                [CGPoint(x: 350, y: 500), CGPoint(x: 380, y: 520), CGPoint(x: 420, y: 540)], in: canvas,
                window: window)
            await eventually(libraries.store.calls.contains { $0.hasPrefix("ink 0") })
            assertCanvasHasFocus(window)
            press(53, "\u{1b}", in: window)
            XCTAssertNil(model.tool)
        }
    }

    /// Ziehen über Text wählt aus; ⌘C (Menü Bearbeiten an den Erstantworter) kopiert, Escape
    /// schließt Auswahl und Menü.
    func testCopyAndEscapeAfterSelectingText() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, canvas in
            await mouse(
                [CGPoint(x: 92, y: 400), CGPoint(x: 112, y: 401), CGPoint(x: 132, y: 402), CGPoint(x: 132, y: 402)],
                in: canvas,
                window: window)
            await eventually(model.selection?.range == 2..<6 && model.menu != nil)
            assertCanvasHasFocus(window)
            let item = NSMenuItem(title: "Kopieren", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
            XCTAssertTrue((window.firstResponder as? CanvasScrollView)?.validateMenuItem(item) == true)
            // So schickt das Menü Bearbeiten „Kopieren“: entlang der Kette ab dem Erstantworter.
            XCTAssertTrue(window.firstResponder?.tryToPerform(#selector(NSText.copy(_:)), with: nil) == true)
            await eventually(copied == ["Zeichen 2 bis 6"])
            press(53, "\u{1b}", in: window)
            XCTAssertNil(model.selection)
            XCTAssertNil(model.menu)
        }
    }

    /// Verbietet das PDF das Kopieren, ist „Bearbeiten“ › „Kopieren“ grau und ⌘C kopiert
    /// nichts (#284).
    func testCopyIsLockedWhenThePDFDeniesIt() async {
        let model = await open(FakeLibraries(), copyAllowed: false)
        await withWindow(model) { window, canvas in
            await mouse(
                [CGPoint(x: 92, y: 400), CGPoint(x: 112, y: 401), CGPoint(x: 132, y: 402), CGPoint(x: 132, y: 402)],
                in: canvas,
                window: window)
            await eventually(model.selection?.range == 2..<6 && model.menu != nil)
            assertCanvasHasFocus(window)
            guard let scroll = window.firstResponder as? CanvasScrollView else {
                return XCTFail("kein Fokus in der Ansicht")
            }
            let item = NSMenuItem(title: "Kopieren", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
            XCTAssertFalse(scroll.validateMenuItem(item))
            _ = window.firstResponder?.tryToPerform(#selector(NSText.copy(_:)), with: nil)
            settle(window)
            XCTAssertEqual(copied, [])
        }
    }

    // MARK: Barrierefreiheit (docs/barrierefreiheit.md)

    /// ⇧→ wählt ab dem Anfang der sichtbaren Zeile aus, ⌥⇧→ wortweise, ⇧↓ bis zum Ende der
    /// Seite; Eingabetaste öffnet das Menü, „Hervorheben“ markiert die Auswahl.
    func testShiftArrowsSelectAndReturnOpensTheMenu() async {
        let libraries = FakeLibraries()
        let model = await open(libraries)
        await withWindow(model) { window, _ in
            assertCanvasHasFocus(window)
            press(124, "\u{f703}", .shift, in: window)
            await eventually(model.selection?.range == 0..<1)
            press(124, "\u{f703}", [.shift, .option], in: window)
            await eventually(model.selection?.range == 0..<3)
            press(123, "\u{f702}", .shift, in: window)
            await eventually(model.selection?.range == 0..<2)
            press(125, "\u{f701}", .shift, in: window)
            await eventually(model.selection?.range == 0..<40)
            XCTAssertNil(model.menu)
            press(36, "\r", in: window)
            XCTAssertEqual(model.menu?.target, .selection)
            XCTAssertEqual(model.menu?.fromKeyboard, true)
            model.mark(.underline)
            await eventually(model.markups.contains { $0.type == .underline })
            XCTAssertNil(model.selection)
        }
    }

    /// Escape verwirft auch Schritte, die noch warten.
    func testEscapeDropsWaitingSteps() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, _ in
            for _ in 0..<5 { model.extendSelection(.character(forward: true)) }
            press(53, "\u{1b}", in: window)
            await model.finishCaretSteps()
            XCTAssertNil(model.selection)
        }
    }

    /// Befehle direkt nach den Tasten warten auf die Schritte und gelten der ganzen Auswahl.
    func testCommandsWaitForTheSteps() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { _, _ in
            for _ in 0..<3 { model.extendSelection(.character(forward: true)) }
            model.mark(.highlight)
            await eventually(model.markups.contains { $0.type == .highlight })
            XCTAssertEqual(model.markups.first { $0.type == .highlight }?.chars, 0..<3)

            for _ in 0..<2 { model.extendSelection(.character(forward: true)) }
            XCTAssertTrue(model.confirm())
            await eventually(model.menu?.target == .selection)
            XCTAssertEqual(model.selection?.range.count, 2)
        }
    }

    /// Eine leere Auswahl der Hilfstechnik ist ihre Einfügestelle: Sie liest sich zurück, und ⇧→
    /// beginnt dort.
    func testTheSelectionStartsAtTheInsertionPoint() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, canvas in
            _ = canvas.accessibilityChildren()
            try? await Task.sleep(for: .milliseconds(100))
            guard let page = canvas.accessibilityChildren()?.first as? PageTextElement else {
                return XCTFail("keine Seite")
            }
            page.setAccessibilitySelectedTextRange(NSRange(location: 12, length: 0))
            settle(window)
            XCTAssertNil(model.selection)
            XCTAssertEqual(page.accessibilitySelectedTextRange(), NSRange(location: 12, length: 0))
            press(124, "\u{f703}", .shift, in: window)
            await eventually(model.selection?.range == 12..<13)
        }
    }

    /// Escape mit offener Notiz schließt nur sie (auf dem iPad kommt die Taste bei der Seite an).
    func testEscapeClosesTheNoteFirst() async {
        let model = await open(FakeLibraries())
        XCTAssertFalse(model.escapeNote())
        model.tool = .ink(.pen)
        await withWindow(model) { window, canvas in
            model.editNote(of: "s1")
            settle(window)
            XCTAssertNotNil(model.note)
            // Direkt an die Seite, wie auf dem iPad: vorbei am Knopf der Notiz, der ⎋ als Kürzel hat.
            guard let scroll = canvas.enclosingScrollView as? CanvasScrollView,
                let event = NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
                    characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53)
            else { return XCTFail("kein Ereignis") }
            scroll.keyDown(with: event)
            XCTAssertNil(model.note)
            XCTAssertEqual(model.tool, .ink(.pen), "nur die Notiz")
            scroll.keyDown(with: event)
            XCTAssertNil(model.tool)
        }
    }

    /// Eine Farbe markiert die Auswahl, auch ohne offenes Menü.
    func testAColorMarksTheSelectionWithoutAMenu() async {
        let model = await open(FakeLibraries())
        guard model.colors.count > 1 else { return XCTFail("Farben: \(model.colors)") }
        await withWindow(model) { _, _ in
            model.extendSelection(.character(forward: true))
            await model.finishCaretSteps()
            XCTAssertNil(model.menu)
            model.chooseColor(at: 1)
            await eventually(model.markups.count == 2)
            XCTAssertEqual(model.markups.first { $0.id != "s1" }?.color, model.colors[1].hex)
        }
    }

    /// Nach einem Sprung aus der Liste öffnet die Eingabetaste das Menü dieser Annotation, nicht
    /// das einer vorher ausgewählten Form.
    func testReturnOpensTheMarkupShownFromTheList() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, canvas in
            model.extendSelection(.character(forward: true))
            await model.finishCaretSteps()
            model.mark(.highlight)
            await eventually(model.markups.count == 2)
            guard let id = model.markups.first(where: { $0.id != "s1" })?.id else {
                return XCTFail("keine Markierung")
            }
            await mouse([CGPoint(x: 100, y: 175), CGPoint(x: 100, y: 175)], in: canvas, window: window)
            XCTAssertEqual(model.selectedShape, "s1")
            model.shown(fromList: id)
            XCTAssertNil(model.selectedShape)
            press(36, "\r", in: window)
            XCTAssertEqual(model.menu?.target, .markup(id))
        }
    }

    /// Zeile der Linkliste: der Text, ohne Text das Ziel.
    func testLinkListTitles() {
        let page = PageLinkEntry(text: "", target: .page(4, left: nil, top: nil))
        XCTAssertEqual(page.title, "Seite 5")
        XCTAssertEqual(PageLinkEntry(text: "Kapitel 2", target: page.target).title, "Kapitel 2")
    }

    /// Buchstaben wählen Werkzeuge; mit „N“ setzt die Eingabetaste eine Notiz in die Mitte der
    /// sichtbaren Seite. Nach dem Schließen hat die Seite die Tasten wieder.
    func testLettersChooseToolsAndReturnPlacesANote() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, _ in
            press(35, "p", in: window)
            XCTAssertEqual(model.tool, .ink(.pen))
            press(9, "v", in: window)
            XCTAssertNil(model.tool)
            press(45, "n", in: window)
            XCTAssertEqual(model.tool, .note)
            press(36, "\r", in: window)
            await eventually(model.note != nil)
            XCTAssertEqual(model.note?.place?.page, 0)
            settle(window)
            window.makeFirstResponder(nil)
            XCTAssertFalse(window.firstResponder is CanvasScrollView)
            model.closeNote()
            settle(window)
            await eventually(window.firstResponder is CanvasScrollView)
        }
    }

    /// Seite als Textbereich mit Auswahl, dahinter die Form als Knopf mit ihren Aktionen.
    func testPagesAndMarkupsAreAccessible() async throws {
        let libraries = FakeLibraries()
        let model = await open(libraries)
        await withWindow(model) { window, canvas in
            _ = canvas.accessibilityChildren()
            try? await Task.sleep(for: .milliseconds(100))
            let children = canvas.accessibilityChildren() ?? []
            guard let page = children.first as? PageTextElement, let shape = children.dropFirst().first as? MarkupElement
            else { return XCTFail("Elemente: \(children)") }
            XCTAssertEqual(page.accessibilityLabel(), "Seite 1 von 2")
            XCTAssertEqual(page.accessibilityValue() as? String, FakeRenderer.line)
            XCTAssertEqual(page.accessibilityString(for: NSRange(location: 4, length: 7)), "Varianz")
            XCTAssertEqual(shape.accessibilityLabel(), "Rechteck, Rot, Widerspruch")
            XCTAssertEqual(shape.accessibilityCustomActions()?.map(\.name), ["Notiz bearbeiten", "Löschen"])

            // Rahmen in Bildschirmkoordinaten: Das Zeichen unter seiner Mitte ist wieder dasselbe.
            let frame = page.accessibilityFrame(for: NSRange(location: 4, length: 1))
            assertFrame(frame, ofPagePoint: CGRect(x: 112, y: 396, width: 10, height: 12), in: canvas)
            XCTAssertEqual(
                page.accessibilityRange(for: NSPoint(x: frame.midX, y: frame.midY)), NSRange(location: 4, length: 1))

            page.setAccessibilitySelectedTextRange(NSRange(location: 4, length: 7))
            XCTAssertEqual(model.selection?.range, 4..<11)
            settle(window)
            XCTAssertEqual(page.accessibilitySelectedText(), "Varianz")
            model.mark(.highlight)
            await eventually(model.markups.contains { $0.type == .highlight })

            XCTAssertTrue(shape.accessibilityPerformPress())
            XCTAssertEqual(model.menu?.target, .markup("s1"))
            _ = shape.accessibilityCustomActions()?.last?.handler?()
            await eventually(!model.markups.contains { $0.id == "s1" })
        }
    }

    /// Vergleicht `frame` auf dem Bildschirm mit dem Rechteck `rect` der ersten Seite, hier über
    /// die Ansicht selbst gerechnet: Rand, Zoom und Ausschnitt stecken in ihrer Umrechnung.
    private func assertFrame(
        _ frame: NSRect, ofPagePoint rect: CGRect, in canvas: CanvasDocumentView, line: UInt = #line
    ) {
        guard let window = canvas.window, let scroll = canvas.enclosingScrollView, let content = window.contentView else {
            return XCTFail("kein Fenster", line: line)
        }
        let zoom = scroll.magnification
        let visible = scroll.contentView.bounds.origin
        let clip = scroll.contentView.convert(scroll.contentView.bounds, to: nil)
        // Von Hand: Abstand zur Ecke oben links des Ausschnitts, im Fenster von unten gezählt.
        let left = clip.minX + (TileLayout.margin + rect.minX - visible.x) * zoom
        let top = clip.maxY - (TileLayout.margin + rect.minY - visible.y) * zoom
        XCTAssertGreaterThan(content.frame.height, 0, line: line)
        XCTAssertEqual(frame.minX, window.frame.minX + left, accuracy: 0.6, line: line)
        XCTAssertEqual(frame.maxY, window.frame.minY + top, accuracy: 0.6, line: line)
        XCTAssertEqual(frame.width, rect.width * zoom, accuracy: 0.6, line: line)
        XCTAssertEqual(frame.height, rect.height * zoom, accuracy: 0.6, line: line)
    }

    /// Der Rahmen von VoiceOver stimmt auch gezoomt und gescrollt.
    func testFramesFollowZoomAndScrolling() async {
        let model = await open(FakeLibraries())
        await withWindow(model, settings: ViewSettings(zoom: .free(1.5))) { window, canvas in
            _ = canvas.accessibilityChildren()
            try? await Task.sleep(for: .milliseconds(100))
            guard let page = canvas.accessibilityChildren()?.first as? PageTextElement,
                let clip = canvas.enclosingScrollView?.contentView
            else { return XCTFail("keine Seite") }
            let rect = CGRect(x: 112, y: 396, width: 70, height: 12)
            let range = NSRange(location: 4, length: 7)
            assertFrame(page.accessibilityFrame(for: range), ofPagePoint: rect, in: canvas)
            let before = page.accessibilityFrame(for: range)
            clip.scroll(to: NSPoint(x: clip.bounds.minX + 20, y: clip.bounds.minY + 100))
            canvas.enclosingScrollView?.reflectScrolledClipView(clip)
            settle(window)
            assertFrame(page.accessibilityFrame(for: range), ofPagePoint: rect, in: canvas)
            XCTAssertNotEqual(page.accessibilityFrame(for: range), before)
        }
    }

    /// ⌥ und Pfeile versetzen die Einfügestelle, ⇧ wählt ab dort aus: ein Wort mitten in der
    /// Zeile. Ohne Auswahl markiert kein Befehl etwas.
    func testOptionArrowsMoveTheInsertionPoint() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, _ in
            press(124, "\u{f703}", .option, in: window)
            await eventually(model.selection?.range == 0..<0)
            XCTAssertEqual(model.selection?.rects, [CGRect(x: 72, y: 396, width: 1, height: 12)])
            press(124, "\u{f703}", .option, in: window)
            press(124, "\u{f703}", .option, in: window)
            await model.finishCaretSteps()
            guard let start = model.selection?.focus, model.selection?.isEmpty == true, start > 0 else {
                return XCTFail("Einfügestelle: \(String(describing: model.selection))")
            }
            XCTAssertFalse(model.hasNoteTarget)
            // Ohne Auswahl schaltet „Unterstreichen“ nur das Werkzeug.
            model.mark(.underline)
            XCTAssertEqual(model.tool, .text(.underline))
            XCTAssertEqual(model.markups.count, 1)
            model.tool = nil
            press(124, "\u{f703}", .shift, in: window)
            await eventually(model.selection?.range == start..<start + 1)
            // Ohne ⇧ geht es vom beweglichen Ende weiter.
            press(124, "\u{f703}", .option, in: window)
            await model.finishCaretSteps()
            XCTAssertEqual(model.selection?.isEmpty, true)
            XCTAssertGreaterThan(model.selection?.focus ?? 0, start + 1)
            press(53, "\u{1b}", in: window)
            XCTAssertNil(model.selection)
        }
    }

    /// Nach dem Markieren geht die nächste Auswahl hinter der Markierung weiter.
    func testTheNextSelectionStartsBehindTheMarkup() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, _ in
            for _ in 0..<3 { press(124, "\u{f703}", .shift, in: window) }
            await eventually(model.selection?.range == 0..<3)
            model.mark(.highlight)
            await eventually(model.markups.count == 2 && model.selection == nil)
            press(124, "\u{f703}", .shift, in: window)
            await eventually(model.selection?.range == 3..<4)
        }
    }

    /// Was VoiceOver auf dem iPad an einer Zeile auslöst: hervorheben in der gewählten Farbe,
    /// „Notiz“ öffnet dazu die Notiz.
    func testAssistiveMarksUseTheirColorAndOpenTheNote() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { _, _ in
            guard let line = await FakeRenderer(pages: 1).pageLines(page: 0).first else { return XCTFail("keine Zeile") }
            let state = CanvasAccessibility(colors: model.colors, lastColor: model.lastColor, canMark: true)
            let actions = state.actions(for: line, page: 0)
            guard actions.count > 2, let note = actions.last else { return XCTFail("Aktionen: \(actions)") }
            model.perform(actions[1].1)
            await eventually(model.markups.count == 2)
            let marked = model.markups.first { $0.id != "s1" }
            XCTAssertEqual(marked?.color, model.colors.first { $0.hex != state.lastColor }?.hex)
            XCTAssertEqual(marked?.chars, 0..<40)
            XCTAssertNil(model.note)
            model.perform(note.1)
            await eventually(model.note != nil)
        }
    }

    /// Rückschritt löscht auch eine Markierung an Text, solange ihr Menü offen ist, sonst nichts.
    func testBackspaceDeletesTheMarkupOfAnOpenMenu() async {
        let model = await open(FakeLibraries())
        await withWindow(model) { window, _ in
            model.extendSelection(.character(forward: true))
            await model.finishCaretSteps()
            model.mark(.highlight)
            await eventually(model.markups.count == 2)
            guard let id = model.markups.first(where: { $0.id != "s1" })?.id else { return XCTFail("keine Markierung") }
            press(51, "\u{7f}", in: window)
            XCTAssertFalse(model.deleteSelectedShape())
            model.shown(fromList: id)
            press(36, "\r", in: window)
            XCTAssertEqual(model.menu?.target, .markup(id))
            press(51, "\u{7f}", in: window)
            await eventually(model.markups.map(\.id) == ["s1"])
        }
    }

    /// Geteilt hat die inaktive Hälfte keinen Fokus; ein einfacher Klick in ihre Seite macht
    /// sie zur aktiven, bevor sie Tasten bekommt.
    func testClickInTheInactiveHalfActivatesIt() async {
        let model = await open(FakeLibraries())
        var activated = 0
        await withWindow(model, isActive: false, onActivate: { activated += 1 }) { window, canvas in
            XCTAssertFalse(window.firstResponder is CanvasScrollView, "die inaktive Hälfte nimmt keinen Fokus")
            await mouse([CGPoint(x: 400, y: 600), CGPoint(x: 400, y: 600)], in: canvas, window: window)
            assertCanvasHasFocus(window)
            XCTAssertGreaterThan(activated, 0, "der Klick macht die Hälfte zur aktiven")
        }
    }

    /// Ein Rechtsklick auf eine Form der inaktiven Hälfte wählt sie aus, öffnet ihr Menü und
    /// macht die Hälfte zur aktiven; Rückschritt löscht dann diese Form.
    func testRightClickOnAShapeTakesFocusAndActivates() async {
        let libraries = FakeLibraries()
        let model = await open(libraries)
        var activated = 0
        await withWindow(model, isActive: false, onActivate: { activated += 1 }) { window, canvas in
            let location = canvas.convert(
                NSPoint(x: TileLayout.margin + 100, y: TileLayout.margin + 175), to: nil)
            guard
                let event = NSEvent.mouseEvent(
                    with: .rightMouseDown, location: location, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
                    eventNumber: 0, clickCount: 1, pressure: 1)
            else { return XCTFail("kein Ereignis") }
            canvas.rightMouseDown(with: event)
            settle(window)
            XCTAssertEqual(model.selectedShape, "s1")
            XCTAssertNotNil(model.menu)
            assertCanvasHasFocus(window)
            XCTAssertGreaterThan(activated, 0, "der Rechtsklick macht die Hälfte zur aktiven")
            press(51, "\u{7f}", in: window)
            await eventually(model.markups.isEmpty)
        }
    }
}
