import CoreGraphics
import Foundation
import XCTest

/// Rückgängig und Wiederholen mit einem echten UndoManager, dazu Radierer, Werkzeuge zum
/// Markieren, Breiten und Favoriten (docs/app.md, Abschnitt „Werkzeugleiste, Palette und
/// Rückgängig“).
@MainActor
final class MarkupUndoTests: XCTestCase {
    private let file = URL(fileURLWithPath: "/Bibliothek/Statistik/Skript.pdf")
    private let undo = MarkupUndo()
    private let manager: UndoManager = {
        let manager = UndoManager()
        // Ohne Ereignisschleife: jeder Eintrag ist eine eigene Gruppe.
        manager.groupsByEvent = false
        return manager
    }()

    private func model(_ libraries: FakeLibraries, toolBox: ToolBox = ToolBox(store: nil)) async -> MarkupModel {
        let model = MarkupModel(libraries: libraries, toolBox: toolBox, undo: undo, copyText: { _ in })
        model.undoManager = manager
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        return model
    }

    /// Wartet, bis `condition` gilt, höchstens fünf Sekunden.
    private func eventually(
        _ condition: @autoclosure () -> Bool, file: StaticString = #filePath, line: UInt = #line
    ) async {
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(2))
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }

    private func stroke(y: CGFloat) -> InkStroke {
        InkStroke(
            points: (0..<5).map {
                InkPoint(location: CGPoint(x: 100 + CGFloat($0) * 10, y: y), pressure: 1, time: Double($0) * 8)
            }, width: 2, height: 2)
    }

    /// Ein Werkzeug zum Markieren markiert die Auswahl ohne Menü und bleibt aktiv; Widerrufen
    /// löscht die Markierung, Wiederholen bringt sie zurück, und jedes Mal zeigen alle Hälften neu.
    func testATextToolMarksAtOnceAndUndoAndRedoGoBackAndForth() async {
        let libraries = FakeLibraries()
        let model = await model(libraries)
        model.toolBox.color = "#30D158"
        model.tool = .text(.underline)
        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 400), tolerance: 3)
        await model.moveSelection(to: CGPoint(x: 132, y: 402))
        model.endSelection(at: CGPoint(x: 200, y: 300))
        await eventually(model.markups.count == 1)
        XCTAssertNil(model.menu)
        XCTAssertEqual(model.tool, .text(.underline), "das Werkzeug bleibt")
        XCTAssertEqual(libraries.store.calls.last, "create 1 2..<6 underline #30D158")
        XCTAssertTrue(manager.canUndo)
        XCTAssertEqual(manager.undoActionName, "Anlegen")

        manager.undo()
        await undo.settle()
        XCTAssertTrue(libraries.store.current.isEmpty)
        XCTAssertEqual(libraries.changes, 1)
        XCTAssertTrue(manager.canRedo)
        manager.redo()
        await undo.settle()
        XCTAssertEqual(libraries.store.current.map(\.type), [.underline])
        XCTAssertEqual(libraries.changes, 2)
        // Und noch einmal zurück: der Gegenschritt des Wiederholens.
        XCTAssertTrue(manager.canUndo)
        manager.undo()
        await undo.settle()
        XCTAssertTrue(libraries.store.current.isEmpty)
    }

    /// Ein Zug des Radierers über drei Striche löscht sie in einem Schritt; Widerrufen bringt
    /// alle drei zurück. Der Radierer bleibt aktiv.
    func testAnEraserStrokeIsOneStep() async {
        let libraries = FakeLibraries()
        let model = await model(libraries)
        model.tool = .ink(.pen)
        for y in [100, 150, 200] as [CGFloat] { model.addInk(page: 1, stroke: stroke(y: y)) }
        await eventually(libraries.store.current.count == 3 && !model.markups.contains { $0.id.hasPrefix("draft") })
        model.tool = .eraser
        XCTAssertEqual(model.pointer, .eraser)
        XCTAssertFalse(model.claimsDrag(page: 1, point: CGPoint(x: 120, y: 100), tolerance: 2, zoom: 1, anyShape: true))

        model.beginErase(page: 1, point: CGPoint(x: 120, y: 90), zoom: 1)
        model.moveErase(to: CGPoint(x: 120, y: 210))
        XCTAssertTrue(model.displayed.isEmpty, "getroffene Striche verschwinden sofort")
        XCTAssertEqual(model.markups.count, 3, "geschrieben wird erst beim Abheben")
        await model.endErase()
        XCTAssertTrue(model.markups.isEmpty)
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("deleteAll") }.count, 1)
        XCTAssertTrue(libraries.store.current.isEmpty)
        XCTAssertEqual(model.tool, .eraser)
        XCTAssertEqual(manager.undoActionName, "Radieren")

        manager.undo()
        await undo.settle()
        XCTAssertEqual(libraries.store.current.count, 3)
        XCTAssertEqual(manager.redoActionName, "Radieren")
    }

    /// Escape mitten im Zug lässt alle Striche stehen; ein Zug daneben schreibt nichts.
    func testAnEraserStrokeCancelledOrBesideWritesNothing() async {
        let libraries = FakeLibraries()
        let model = await model(libraries)
        model.tool = .ink(.pen)
        model.addInk(page: 1, stroke: stroke(y: 100))
        await eventually(libraries.store.current.count == 1 && !model.markups.contains { $0.id.hasPrefix("draft") })
        model.tool = .eraser
        model.beginErase(page: 1, point: CGPoint(x: 120, y: 90), zoom: 1)
        model.moveErase(to: CGPoint(x: 120, y: 110))
        model.cancelErase()
        XCTAssertEqual(model.displayed.count, 1)
        await model.endErase()
        model.beginErase(page: 1, point: CGPoint(x: 300, y: 300), zoom: 1)
        model.moveErase(to: CGPoint(x: 400, y: 300))
        await model.endErase()
        XCTAssertFalse(libraries.store.calls.contains { $0.hasPrefix("deleteAll") })
        XCTAssertEqual(model.markups.count, 1)
    }

    /// Hat ein anderes Gerät inzwischen geändert, lässt Widerrufen den Schritt aus und meldet
    /// es; ein Gegenschritt entsteht nicht, und die Knöpfe erfahren davon (`historyChanged`).
    func testAnOutdatedStepIsLeftOutWithAMessage() async {
        let libraries = FakeLibraries()
        let model = await model(libraries)
        model.tool = .shape(.rect)
        model.tapped(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 2, location: .zero)
        await eventually(libraries.store.current.count == 1)
        let id = libraries.store.current[0].id
        model.openMenu(page: 1, point: CGPoint(x: 100, y: 120), tolerance: 2, location: .zero)
        await model.choose(color: MarkupColor.defaults[2])
        XCTAssertEqual(manager.undoActionName, "Farbe ändern")

        libraries.store.outdated = true
        let changed = expectation(forNotification: MarkupUndo.historyChanged, object: manager)
        manager.undo()
        await undo.settle()
        await fulfillment(of: [changed], timeout: 1)
        XCTAssertEqual(model.message, MarkupUndo.outdatedMessage)
        XCTAssertEqual(libraries.store.current.first?.color, MarkupColor.defaults[2].hex)
        XCTAssertEqual(libraries.changes, 0)
        // Kein Gegenschritt; der Schritt davor (Anlegen) geht noch.
        XCTAssertFalse(manager.canRedo)
        XCTAssertEqual(manager.undoActionName, "Anlegen")
        libraries.store.outdated = false
        manager.undo()
        await undo.settle()
        XCTAssertFalse(libraries.store.current.contains { $0.id == id })
    }

    /// Ohne Verlauf wird nichts eingetragen, und ein gescheitertes Schreiben trägt nichts ein.
    func testNothingIsRegisteredWithoutAHistoryOrAfterAFailure() async {
        let libraries = FakeLibraries()
        let model = await model(libraries)
        libraries.store.failure = .failed("voll")
        model.tool = .shape(.ellipse)
        model.tapped(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 2, location: .zero)
        await eventually(model.message != nil)
        XCTAssertFalse(manager.canUndo)
        libraries.store.failure = nil
        model.undoManager = nil
        model.tool = .shape(.ellipse)
        model.tapped(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 2, location: .zero)
        await eventually(libraries.store.current.count == 1)
        XCTAssertFalse(manager.canUndo)
    }

    /// Eine Form entsteht in der Breite des Werkzeugs; das Menü einer Form ändert die Breite
    /// als eigener Schritt.
    func testShapesTakeTheWidthOfTheirTool() async {
        let libraries = FakeLibraries()
        let toolBox = ToolBox(store: nil)
        toolBox.setWeight(.thick, for: .line)
        let model = await model(libraries, toolBox: toolBox)
        model.tool = .shape(.line)
        model.tapped(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 2, location: .zero)
        await eventually(libraries.store.current.count == 1)
        XCTAssertTrue(libraries.store.calls.contains { $0.hasPrefix("shape 1 line") && $0.hasSuffix("width 4.0") })
        XCTAssertEqual(libraries.store.current[0].lineWidth, 4)
        model.openMenu(page: 1, point: CGPoint(x: 130, y: 100), tolerance: 2, location: .zero)
        await model.choose(weight: .thin)
        XCTAssertEqual(model.markups.first?.lineWidth, 1)
        XCTAssertEqual(manager.undoActionName, "Breite ändern")
        manager.undo()
        await undo.settle()
        XCTAssertEqual(libraries.store.current[0].lineWidth, 4)
    }

    /// Ein Favorit setzt Werkzeug, Farbe und Breite; die Freihand zeichnet in der Breite.
    func testAPresetSetsToolColorAndWidth() async {
        let libraries = FakeLibraries()
        let model = await model(libraries)
        model.apply(ToolPreset(tool: .marker, color: "#0A84FF", weight: .thin))
        XCTAssertEqual(model.tool, .ink(.marker))
        XCTAssertEqual(model.inkStyle, MarkupModel.InkStyle(tool: .marker, color: "#0A84FF", width: 6))
        XCTAssertEqual(model.toolBox.weight(for: .marker), .thin)
    }

    /// Doppeltipp des Pencil: zum Radierer und zurück, oder zum Werkzeug davor.
    func testPencilSwitchesBetweenEraserAndPreviousTool() async {
        let model = await model(FakeLibraries())
        model.tool = .ink(.fountainPen)
        model.toggleEraser()
        XCTAssertEqual(model.tool, .eraser)
        model.toggleEraser()
        XCTAssertEqual(model.tool, .ink(.fountainPen))
        model.tool = .shape(.rect)
        model.switchToPrevious()
        XCTAssertEqual(model.tool, .ink(.fountainPen))
    }

    /// Hand und Radierer legen mit einem Klick nichts an; die Hand gilt auch ohne Markieren.
    func testHandAndEraserPlaceNothing() async {
        let libraries = FakeLibraries()
        let model = await model(libraries)
        model.tool = .hand
        XCTAssertEqual(model.pointer, .hand)
        XCTAssertFalse(model.placingTool)
        XCTAssertFalse(model.claimsTap(page: 1, point: CGPoint(x: 10, y: 10), tolerance: 2))
        model.tool = .eraser
        XCTAssertTrue(model.tapped(page: 1, point: CGPoint(x: 10, y: 10), tolerance: 2, location: .zero))
        try? await Task.sleep(for: .milliseconds(20))
        XCTAssertFalse(libraries.store.calls.contains { $0.hasPrefix("shape") || $0.hasPrefix("deleteAll") })
    }
}

/// Ablage im Speicher für den Werkzeugkasten.
final class FakeToolSettings: ToolSettingsStore, @unchecked Sendable {
    private let lock = NSLock()
    private var weights: [ToolChoice: LineWeight]
    private var presets: [ToolPreset]
    private var writes = 0

    init(weights: [ToolChoice: LineWeight] = [:], presets: [ToolPreset] = []) {
        self.weights = weights
        self.presets = presets
    }

    var written: Int { lock.withLock { writes } }

    func load() -> (weights: [ToolChoice: LineWeight], presets: [ToolPreset]) { lock.withLock { (weights, presets) } }

    func setWeight(_ weight: LineWeight, for tool: ToolChoice) {
        lock.withLock {
            weights[tool] = weight
            writes += 1
        }
    }

    func setPresets(_ presets: [ToolPreset]) {
        lock.withLock {
            self.presets = presets
            writes += 1
        }
    }
}

@MainActor
final class ToolBoxTests: XCTestCase {
    /// Breiten und Favoriten kommen aus der Ablage und gehen dorthin zurück: nach einem Neustart
    /// sind sie wieder da.
    func testWidthsAndPresetsComeBackAfterARestart() {
        let store = FakeToolSettings(weights: [.pen: .thick], presets: [])
        let box = ToolBox(store: store)
        XCTAssertEqual(box.width(for: .pen), 4)
        XCTAssertEqual(box.width(for: .marker), 12)
        XCTAssertNil(box.width(for: .highlight))
        XCTAssertEqual(box.inkWidth(.fountainPen), 3)
        box.setWeight(.thin, for: .rect)
        box.color = "#BF5AF2"
        XCTAssertTrue(box.addPreset(tool: .rect))
        XCTAssertFalse(box.addPreset(tool: .rect), "gleicher Favorit nur einmal")

        let again = ToolBox(store: store)
        XCTAssertEqual(again.width(for: .rect), 1)
        XCTAssertEqual(again.presets, [ToolPreset(tool: .rect, color: "#BF5AF2", weight: .thin)])
        again.removePreset(again.presets[0])
        XCTAssertTrue(ToolBox(store: store).presets.isEmpty)
    }

    /// Die Reihenfolge der Favoriten ändert sich nur innerhalb der Liste und übersteht einen
    /// Neustart (#50).
    func testPresetsMove() {
        let presets = ["#FFD60A", "#30D158", "#0A84FF"].map { ToolPreset(tool: .pen, color: $0, weight: .medium) }
        let store = FakeToolSettings(presets: presets)
        let box = ToolBox(store: store)
        box.movePreset(presets[2], by: -1)
        XCTAssertEqual(ToolBox(store: store).presets, [presets[0], presets[2], presets[1]])
        box.movePreset(presets[0], by: -1)
        box.movePreset(presets[1], by: 1)
        XCTAssertFalse(box.canMove(presets[0], by: -1))
        XCTAssertEqual(box.presets, [presets[0], presets[2], presets[1]])
        XCTAssertEqual(store.written, 1)
    }

    /// Ohne Ablage gelten die Favoriten ab Werk; mehr als zwölf gibt es nicht, und eine
    /// unveränderte Breite schreibt nichts.
    func testDefaultsLimitAndUnchangedWidths() {
        let box = ToolBox(store: nil)
        XCTAssertEqual(box.presets.map(\.tool), [.marker, .pen])
        let store = FakeToolSettings()
        let limited = ToolBox(store: store)
        limited.setWeight(.medium, for: .pen)
        XCTAssertEqual(store.written, 0)
        for (index, color) in (0..<13).map({ ($0, String(format: "#%06X", $0)) }) {
            limited.color = color
            XCTAssertEqual(limited.addPreset(tool: .pen), index < ToolBox.maxPresets)
        }
        XCTAssertEqual(limited.presets.count, ToolBox.maxPresets)
    }

    /// Zu jedem Werkzeug mit Breite gehört eine Wahl, und zurück.
    func testChoicesMatchTheTools() {
        for choice in ToolChoice.allCases {
            XCTAssertEqual(ToolChoice(choice.tool), choice)
        }
        XCTAssertNil(ToolChoice(.hand))
        XCTAssertNil(ToolChoice(.eraser))
        XCTAssertEqual(LineWeight.nearest(to: 4, base: 2), .thick)
        XCTAssertEqual(LineWeight.nearest(to: 1.2, base: 2), .thin)
    }
}
