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
