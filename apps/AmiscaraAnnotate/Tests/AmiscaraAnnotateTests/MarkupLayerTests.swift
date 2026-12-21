import CoreGraphics
import QuartzCore
import XCTest

@MainActor
final class MarkupLayerTests: XCTestCase {
    /// Eine Zeile von x 72 bis 172, y 396 bis 408.
    private let line = MarkupCorners(
        topLeft: CGPoint(x: 72, y: 396), topRight: CGPoint(x: 172, y: 396),
        bottomLeft: CGPoint(x: 72, y: 408), bottomRight: CGPoint(x: 172, y: 408))

    private func item(
        _ type: MarkupType, corners: [MarkupCorners]? = nil, note: String? = nil, page: Int = 3
    ) -> MarkupItem {
        MarkupItem(
            id: "m", type: type, color: "#FF453A", opacity: type.opacity, page: page, corners: corners ?? [line],
            chars: 0..<10, quote: "Wort", note: note, time: nil, author: nil, own: true)
    }

    /// Hervorheben füllt das Viereck, Unterstreichen liegt an der unteren Kante, Durchstreichen
    /// in der Mitte, die Welle an der unteren Kante.
    func testPathsFollowTheKind() {
        let highlight = MarkupLayer.path(for: item(.highlight))
        XCTAssertEqual(highlight.boundingBoxOfPath, line.bounds)
        XCTAssertTrue(MarkupLayer.fills(.highlight))
        XCTAssertTrue(MarkupLayer.fills(.other("hexagon")))

        let width = MarkupLayer.lineWidth(for: item(.underline))
        XCTAssertEqual(width, 1)
        let under = MarkupLayer.path(for: item(.underline)).boundingBoxOfPath
        XCTAssertEqual(under.minX, 72)
        XCTAssertEqual(under.maxX, 172)
        XCTAssertEqual(under.midY, 408 - width / 2, accuracy: 0.001)
        XCTAssertFalse(MarkupLayer.fills(.underline))

        let strike = MarkupLayer.path(for: item(.strikeout)).boundingBoxOfPath
        XCTAssertEqual(strike.midY, 402, accuracy: 0.001)

        let wave = MarkupLayer.path(for: item(.squiggly)).boundingBoxOfPath
        XCTAssertEqual(wave.minX, 72, accuracy: 0.001)
        XCTAssertEqual(wave.maxX, 172, accuracy: 0.001)
        XCTAssertLessThanOrEqual(wave.maxY, 408.001, "die Welle bleibt in der Zeile")
        XCTAssertGreaterThan(wave.height, 0.2)
    }

    /// Gedrehter Text (Seite um 90 Grad): die Linie läuft entlang der unteren Kante des
    /// Vierecks, also senkrecht.
    func testTurnedQuadsDrawAlongTheirEdges() {
        let turned = MarkupCorners(
            topLeft: CGPoint(x: 112, y: 100), topRight: CGPoint(x: 112, y: 200),
            bottomLeft: CGPoint(x: 100, y: 100), bottomRight: CGPoint(x: 100, y: 200))
        let under = MarkupLayer.path(for: item(.underline, corners: [turned])).boundingBoxOfPath
        XCTAssertEqual(under.minY, 100)
        XCTAssertEqual(under.maxY, 200)
        XCTAssertEqual(under.midX, 100.5, accuracy: 0.001, "einen halben Strich zur Zeile hin")
        let strike = MarkupLayer.path(for: item(.strikeout, corners: [turned])).boundingBoxOfPath
        XCTAssertEqual(strike.midX, 106, accuracy: 0.001)
        XCTAssertEqual(MarkupLayer.path(for: item(.highlight, corners: [turned])).boundingBoxOfPath, turned.bounds)
    }

    /// Ohne Markierung und Auswahl keine Ebene; mit Notiz ein Symbol am Ende; die Auswahl
    /// zuoberst.
    func testLayerHasMarkupsNoteAndSelection() throws {
        XCTAssertNil(MarkupLayer.layer(markups: [], selection: [], size: CGSize(width: 612, height: 792)))
        let selection = [CGRect(x: 72, y: 420, width: 50, height: 12)]
        let layer = try XCTUnwrap(
            MarkupLayer.layer(
                markups: [item(.highlight, note: "Notiz")], selection: selection,
                size: CGSize(width: 612, height: 792)))
        let shapes = (layer.sublayers ?? []).compactMap { $0 as? CAShapeLayer }
        XCTAssertEqual(shapes.count, 3, "Fläche, Notizsymbol, Auswahl")
        XCTAssertEqual(shapes[0].opacity, 0.4, accuracy: 0.001)
        XCTAssertEqual(shapes[0].fillColor, MarkupColor.cgColor(hex: "#FF453A"))
        XCTAssertEqual(shapes[1].path?.boundingBoxOfPath.minX, 173)
        XCTAssertEqual(shapes[2].fillColor, MarkupLayer.selectionColor)
        XCTAssertEqual(shapes[2].path?.boundingBoxOfPath, selection[0])
    }

    /// Die Einfügestelle ist ein deckender Strich, breiter als ihr Rechteck, damit sie auffällt.
    func testTheInsertionPointIsAnOpaqueStroke() throws {
        let caret = CGRect(x: 72, y: 420, width: 1, height: 12)
        let layer = try XCTUnwrap(
            MarkupLayer.layer(
                markups: [], selection: [caret], isCaret: true, size: CGSize(width: 612, height: 792)))
        let shape = try XCTUnwrap(layer.sublayers?.first as? CAShapeLayer)
        XCTAssertEqual(shape.fillColor, MarkupLayer.caretColor)
        XCTAssertEqual(shape.fillColor?.alpha, 1)
        XCTAssertEqual(shape.path?.boundingBoxOfPath, CGRect(x: 71.5, y: 419, width: 2, height: 14))
    }

    private func shape(_ type: MarkupType, _ geometry: ShapeGeometry, note: String? = nil) -> MarkupItem {
        MarkupItem(
            id: "s", type: type, color: "#0A84FF", opacity: 1, page: 0, corners: [], chars: 0..<0, quote: "",
            note: note, time: nil, author: nil, own: true, geometry: geometry, lineWidth: type == .textbox ? nil : 2,
            fontSize: type == .textbox ? 12 : nil)
    }

    /// Rechteck, Ellipse, Linie und Pfeil als Strich in der Linienbreite; der Pfeil hat die
    /// offene Spitze am Ende, 4 Breiten und 4 Punkte lang, 30 Grad zur Linie.
    func testShapePathsAndArrowHead() {
        let box = CGRect(x: 100, y: 100, width: 72, height: 48)
        XCTAssertEqual(MarkupLayer.shapePath(type: .rect, geometry: .rect(box), lineWidth: 2).boundingBoxOfPath, box)
        XCTAssertEqual(MarkupLayer.shapePath(type: .ellipse, geometry: .rect(box), lineWidth: 2).boundingBoxOfPath, box)
        let head = MarkupLayer.arrowHead(from: CGPoint(x: 0, y: 50), to: CGPoint(x: 100, y: 50), lineWidth: 2)
        XCTAssertEqual(head?.left.x ?? 0, 100 - 12 * cos(.pi / 6), accuracy: 0.001)
        XCTAssertEqual(abs((head?.left.y ?? 0) - 50), 6, accuracy: 0.001)
        XCTAssertEqual((head?.left.y ?? 0) + (head?.right.y ?? 0), 100, accuracy: 0.001)
        XCTAssertNil(MarkupLayer.arrowHead(from: .zero, to: .zero, lineWidth: 2))
        let arrow = MarkupLayer.shapePath(
            type: .arrow, geometry: .line(from: CGPoint(x: 0, y: 50), to: CGPoint(x: 100, y: 50)), lineWidth: 2)
        XCTAssertEqual(arrow.boundingBoxOfPath.height, 12, accuracy: 0.001)
        XCTAssertFalse(MarkupLayer.fills(.rect))
        XCTAssertTrue(MarkupLayer.fills(.textbox))
    }

    /// Treffer: Formen am Strich, ausgewählt auch innen; Notizsymbol und Textfeld ganz.
    func testHitsOfShapes() {
        let rect = shape(.rect, .rect(CGRect(x: 100, y: 100, width: 72, height: 48)))
        XCTAssertTrue(rect.contains(CGPoint(x: 101, y: 120)))
        XCTAssertFalse(rect.contains(CGPoint(x: 130, y: 120)))
        XCTAssertTrue(rect.contains(CGPoint(x: 130, y: 120), selected: true))
        let ellipse = shape(.ellipse, .rect(CGRect(x: 100, y: 100, width: 72, height: 48)))
        XCTAssertFalse(ellipse.contains(CGPoint(x: 101, y: 101)), "die Ecke liegt neben der Ellipse")
        XCTAssertTrue(ellipse.contains(CGPoint(x: 100, y: 124)))
        let line = shape(.line, .line(from: CGPoint(x: 0, y: 0), to: CGPoint(x: 100, y: 100)))
        XCTAssertTrue(line.contains(CGPoint(x: 50, y: 52), tolerance: 2))
        XCTAssertFalse(line.contains(CGPoint(x: 50, y: 60), tolerance: 2))
        // Die Stelle einer Notiz ist die Mitte ihres Symbols.
        let note = shape(.note, .point(CGPoint(x: 18, y: 18)))
        XCTAssertTrue(note.contains(CGPoint(x: 25, y: 25)))
        XCTAssertFalse(note.contains(CGPoint(x: 27, y: 27)))
        let text = shape(.textbox, .rect(CGRect(x: 0, y: 0, width: 180, height: 36)), note: "Text")
        XCTAssertTrue(text.contains(CGPoint(x: 90, y: 18)))
        // Anfasser: Ecken, Enden, eine Ecke gegen die gegenüberliegende gezogen.
        let geometry = ShapeGeometry.rect(CGRect(x: 0, y: 0, width: 10, height: 10))
        XCTAssertEqual(geometry.handles.count, 4)
        XCTAssertEqual(geometry.dragging(handle: 0, to: CGPoint(x: 20, y: 20)), .rect(CGRect(x: 10, y: 10, width: 10, height: 10)))
        XCTAssertEqual(ShapeGeometry.point(.zero).handles, [])
    }

    /// Das Textfeld zeichnet seinen Text als Glyphen in seiner Breite, umbrochen und von
    /// oben; seine Höhe wächst mit dem Text.
    func testTextBoxGlyphsWrapAndGrow() {
        let rect = CGRect(x: 72, y: 100, width: 180, height: 36)
        let short = TextBoxLayout.path(text: "Klausur", in: rect, fontSize: 12).boundingBoxOfPath
        XCTAssertGreaterThan(short.width, 10)
        XCTAssertGreaterThanOrEqual(short.minX, rect.minX)
        XCTAssertGreaterThanOrEqual(short.minY, rect.minY)
        XCTAssertLessThan(short.maxY, rect.minY + 20, "die erste Zeile steht oben")
        let long = String(repeating: "Kapitel drei bis fünf ", count: 6)
        let wrapped = TextBoxLayout.path(text: long, in: rect, fontSize: 12).boundingBoxOfPath
        XCTAssertLessThanOrEqual(wrapped.maxX, rect.maxX + 0.5, "umbrochen an der Breite")
        XCTAssertGreaterThan(wrapped.height, 30)
        XCTAssertEqual(TextBoxLayout.height(text: "", width: 180, fontSize: 12), 36)
        XCTAssertGreaterThan(TextBoxLayout.height(text: long, width: 180, fontSize: 12), 36)
        XCTAssertTrue(TextBoxLayout.path(text: "", in: rect, fontSize: 12).isEmpty)
    }

    /// Beim Tippen rückt das Textfeld über den unteren Rand der sichtbaren Fläche (auf dem
    /// iPad über die Tastatur), nie nach unten und höchstens bis knapp unter den oberen Rand.
    func testTextBoxRisesAboveTheKeyboard() {
        XCTAssertEqual(TextBoxLayout.editingTop(origin: 100, height: 36, visibleHeight: 500), 100, "passt")
        XCTAssertEqual(TextBoxLayout.editingTop(origin: 480, height: 36, visibleHeight: 500), 456, "verdeckt")
        XCTAssertEqual(TextBoxLayout.editingTop(origin: 300, height: 600, visibleHeight: 500), 8, "höher als der Platz")
        XCTAssertEqual(TextBoxLayout.editingTop(origin: 4, height: 36, visibleHeight: 500), 4, "nahe oben")
        XCTAssertEqual(TextBoxLayout.editingTop(origin: 400, height: 120, visibleHeight: 500), 372, "gewachsen")
        XCTAssertEqual(TextBoxLayout.editingTop(origin: 4, height: 600, visibleHeight: 500), 4, "nie nach unten")
        XCTAssertEqual(TextBoxLayout.editingTop(origin: 460, height: 36, visibleHeight: 500), 456, "im Rand unten")
    }

    /// Die ausgewählte Form bekommt Rahmen und Anfasser in der Kante der Auswahl.
    func testSelectedShapeHasFrameAndHandles() throws {
        let rect = shape(.rect, .rect(CGRect(x: 100, y: 100, width: 72, height: 48)))
        let plain = try XCTUnwrap(MarkupLayer.layer(markups: [rect], selection: [], size: CGSize(width: 612, height: 792)))
        XCTAssertEqual(plain.sublayers?.count, 1)
        let layer = try XCTUnwrap(
            MarkupLayer.layer(
                markups: [rect], selection: [], size: CGSize(width: 612, height: 792),
                selected: ShapeSelectionMark(id: "s", handleSize: 4)))
        let shapes = (layer.sublayers ?? []).compactMap { $0 as? CAShapeLayer }
        XCTAssertEqual(shapes.count, 3, "Form, Rahmen, Anfasser")
        XCTAssertEqual(shapes[0].lineWidth, 2)
        XCTAssertNil(shapes[0].fillColor)
        XCTAssertEqual(shapes[2].path?.boundingBoxOfPath, CGRect(x: 98, y: 98, width: 76, height: 52))
    }

    /// Die Markierungen liegen über den Kacheln ihrer Seite und unter der Markierung eines
    /// Treffers, auch nach neuer Skala und neuem Stil; sie hängen an einer Seite, deren Ebene
    /// später entsteht, und gehen mit einem neuen Dokument.
    func testMarkupsStayAboveTilesAcrossScaleAndStyle() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer()
        layer.setDocument(renderer)
        let visible = CGRect(x: 0, y: 16 + 3 * 808, width: 644, height: 400)
        let layout = TileLayout(
            pageSizes: renderer.pageSizes,
            spreads: TileLayout.spreads(pageCount: renderer.pageSizes.count, mode: .continuous, coverAlone: true))
        layer.setMarkups([item(.underline)], selection: nil)
        layer.setHighlight(PageHighlight(page: 3, rects: [CGRect(x: 10, y: 10, width: 10, height: 10)]))
        layer.update(layout: layout, displayScale: 1, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertNotNil(layer.markupLayer(page: 3))
        XCTAssertTrue(layer.markupsAreAboveTiles(page: 3))
        XCTAssertTrue(layer.highlightIsOnTop(page: 3))
        XCTAssertNil(layer.markupLayer(page: 4))

        layer.update(layout: layout, displayScale: 2, zoom: 1, visible: visible)
        await waitUntilIdle(layer)
        XCTAssertTrue(layer.markupsAreAboveTiles(page: 3))
        XCTAssertTrue(layer.highlightIsOnTop(page: 3))

        layer.setStyle(.night)
        await waitUntilIdle(layer)
        XCTAssertTrue(layer.markupsAreAboveTiles(page: 3))

        // Eine Auswahl auf einer anderen Seite zeichnet dort, ohne die Markierungen zu ändern.
        let before = layer.markupLayer(page: 3)
        layer.setMarkups(
            [item(.underline)], selection: TextSelection(page: 4, anchor: 0, focus: 3, rects: [line.bounds]))
        XCTAssertTrue(layer.markupLayer(page: 3) === before)
        XCTAssertNotNil(layer.markupLayer(page: 4))
        layer.setMarkups([], selection: nil)
        XCTAssertNil(layer.markupLayer(page: 3))
        XCTAssertNil(layer.markupLayer(page: 4))

        layer.setMarkups([item(.highlight)], selection: nil)
        layer.setDocument(FakeRenderer(pages: 10))
        XCTAssertTrue(layer.markups.isEmpty)
    }

    private func waitUntilIdle(_ layer: TiledDocumentLayer, file: StaticString = #filePath, line: UInt = #line) async {
        for _ in 0..<2000 {
            await Task.yield()
            if !layer.isRendering { return }
            try? await Task.sleep(for: .milliseconds(1))
        }
        XCTFail("Warteschlange wird nicht fertig", file: file, line: line)
    }
}

final class LibraryFileWriterTests: XCTestCase {
    private var folder: URL!

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("amiscara-annotate-writer-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: folder)
    }

    /// Fehlende Ordner entstehen, jedes Anhängen kommt hinten dran.
    func testAppendCreatesFoldersAndAppends() throws {
        let file = folder.appendingPathComponent("Amiscara Annotate/log/gerät/2026-11.jsonl")
        try LibraryFileWriter.append(url: file, data: Data("eins\n".utf8))
        try LibraryFileWriter.append(url: file, data: Data("zwei\n".utf8))
        try LibraryFileWriter.append(url: file, data: Data())
        XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), "eins\nzwei\n")
    }

    /// Zwei Threads hängen zugleich an dieselbe Datei an: jede Zeile steht ganz da.
    func testTwoThreadsKeepTheirLinesWhole() async throws {
        let file = folder.appendingPathComponent("log.jsonl")
        await withTaskGroup(of: Void.self) { group in
            for thread in ["a", "b"] {
                group.addTask {
                    for index in 0..<100 {
                        let line = "\(thread)-\(index)-" + String(repeating: "x", count: 200) + "\n"
                        try? LibraryFileWriter.append(url: file, data: Data(line.utf8))
                    }
                }
            }
        }
        let lines = try String(contentsOf: file, encoding: .utf8).split(separator: "\n")
        XCTAssertEqual(lines.count, 200)
        XCTAssertTrue(lines.allSatisfy { $0.hasSuffix(String(repeating: "x", count: 200)) && $0.count >= 203 })
        XCTAssertEqual(Set(lines.map { $0.prefix(while: { $0 != "x" }) }).count, 200)
    }

    /// Exklusiv anlegen: samt Ordnern beim ersten Mal, danach nie wieder (#157).
    func testCreateNewCreatesOnce() throws {
        let file = folder.appendingPathComponent("Amiscara Annotate/library.json")
        XCTAssertTrue(try LibraryFileWriter.createNew(url: file, data: Data("eins\n".utf8)))
        XCTAssertFalse(try LibraryFileWriter.createNew(url: file, data: Data("eins\n".utf8)))
        XCTAssertFalse(try LibraryFileWriter.createNew(url: file, data: Data("zwei\n".utf8)))
        XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), "eins\n")
    }

    /// Ganz ersetzen (#36): samt Ordnern angelegt, danach kürzer und länger ersetzt, ohne
    /// temporäre Datei daneben.
    func testReplaceWritesTheWholeFile() throws {
        let file = folder.appendingPathComponent("Amiscara Annotate/devices/geraet.json")
        try LibraryFileWriter.replace(url: file, data: Data("eins, lang\n".utf8))
        XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), "eins, lang\n")
        try LibraryFileWriter.replace(url: file, data: Data("zwei\n".utf8))
        XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), "zwei\n")
        try LibraryFileWriter.replace(url: file, data: Data("drei, noch länger\n".utf8))
        XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), "drei, noch länger\n")
        XCTAssertEqual(
            try FileManager.default.contentsOfDirectory(atPath: file.deletingLastPathComponent().path), ["geraet.json"])
    }

    /// Der Platzhalter einer ausgelagerten iCloud-Datei zählt als vorhanden.
    func testCreateNewKeepsAnEvictedFile() throws {
        let file = folder.appendingPathComponent("library.json")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data().write(to: folder.appendingPathComponent(".library.json.icloud"))
        XCTAssertFalse(try LibraryFileWriter.createNew(url: file, data: Data("x\n".utf8)))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    /// Acht Threads legen zugleich an: genau einer bekommt `true`, eine Zeile bleibt.
    func testOneOfEightCreatorsWins() async throws {
        for round in 0..<20 {
            let file = folder.appendingPathComponent("runde-\(round)/library.json")
            let created = await withTaskGroup(of: Bool.self) { group in
                for thread in 0..<8 {
                    group.addTask {
                        (try? LibraryFileWriter.createNew(url: file, data: Data("\(thread)\n".utf8))) ?? false
                    }
                }
                var all: [Bool] = []
                for await made in group { all.append(made) }
                return all
            }
            XCTAssertEqual(created.filter { $0 }.count, 1, "Runde \(round)")
            XCTAssertEqual(try String(contentsOf: file, encoding: .utf8).split(separator: "\n").count, 1)
        }
    }

    /// Ein Ordner, wo die Datei hin soll, scheitert mit Meldung.
    func testFolderInTheWayFails() throws {
        let file = folder.appendingPathComponent("im-weg")
        try FileManager.default.createDirectory(at: file, withIntermediateDirectories: true)
        XCTAssertThrowsError(try LibraryFileWriter.append(url: file, data: Data("x".utf8)))
    }
}

final class BackupExclusionTests: XCTestCase {
    /// Datei und Ordner sind danach von Sicherungen ausgeschlossen.
    func testExcludesFilesAndFolders() throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("amiscara-annotate-backup-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent("device.json")
        try Data("{}".utf8).write(to: file)
        XCTAssertFalse(BackupExclusion.isExcluded(file))
        try BackupExclusion.exclude(file)
        XCTAssertTrue(BackupExclusion.isExcluded(file))
        // Eine neue Datei an derselben Stelle (neue Kennung) hat den Ausschluss nicht mehr;
        // die App setzt ihn deshalb nach jedem Wechsel der Kennung neu.
        try FileManager.default.removeItem(at: file)
        try Data("{}".utf8).write(to: file)
        XCTAssertFalse(BackupExclusion.isExcluded(file))
        // Ein ausgeschlossener Ordner schließt auch neue Dateien darin aus.
        try BackupExclusion.exclude(folder)
        XCTAssertTrue(BackupExclusion.isExcluded(folder))
        let later = folder.appendingPathComponent("state.sqlite")
        try Data().write(to: later)
        XCTAssertTrue(BackupExclusion.isExcluded(later))
        XCTAssertThrowsError(try BackupExclusion.exclude(folder.appendingPathComponent("fehlt")))
    }
}
