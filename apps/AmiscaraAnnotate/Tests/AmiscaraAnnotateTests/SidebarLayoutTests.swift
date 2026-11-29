import AppKit
import SwiftUI
import XCTest

/// Die Reiter der Seitenleiste bleiben oben, auch wenn ein Reiter nur einen Hinweis zeigt
/// (docs/app.md, Abschnitt „Seitenleiste“). Auf dem Mac nimmt `ContentUnavailableView` nur
/// seine eigene Höhe ein; ohne Inhaltsverzeichnis rutschten die Reiter deshalb in die Mitte
/// (#209). Geprüft am Bild eines echten Fensters: Die oberste gezeichnete Zeile sind die Reiter.
@MainActor
final class SidebarLayoutTests: XCTestCase {
    private var folder: URL!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data("%PDF".utf8).write(to: folder.appendingPathComponent("a.pdf"))
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    /// Jeder Reiter mit leerem Zustand: „Inhalt“ ohne Inhaltsverzeichnis, „Annotationen“ und
    /// „Lesezeichen“ für ein Dokument außerhalb einer Bibliothek.
    func testTabsStayAtTopForEmptySections() async throws {
        let model = DocumentModel(
            session: .success(FakeOpener()), passwordStore: MemoryPasswordStore(),
            readingStore: MemoryReadingStore())
        let opened = await model.open(folder.appendingPathComponent("a.pdf"))
        XCTAssertTrue(opened)
        await model.loadOutline()
        guard case .loaded(let outline) = model.outline, outline.isEmpty else {
            return XCTFail("Inhaltsverzeichnis nicht leer geladen: \(model.outline)")
        }
        let document = try XCTUnwrap(model.document)
        // „Annotationen“ und „Lesezeichen“ zeigen damit den Hinweis außerhalb einer Bibliothek.
        XCTAssertEqual(model.markups.availability, .outsideLibrary)

        for section in [Sidebar.Section.contents, .annotations, .bookmarks] {
            let top = try topmostDrawnRow(
                Sidebar(model: model, document: document, style: .normal, section: section))
            // Die Reiter beginnen 8 Punkte unter der Oberkante; in der Mitte stünden sie bei rund 300.
            XCTAssertLessThan(top, 40, "Reiter bei \(section) nicht oben, sondern ab Zeile \(top)")
        }
    }

    /// Zeigt `view` in einem Fenster von 260 x 700 Punkten und gibt die oberste Zeile (in
    /// Punkten von oben) zurück, die sich vom Hintergrund unterscheidet.
    private func topmostDrawnRow(_ view: some View) throws -> Int {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 260, height: 700), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingView(rootView: view)
        // Wie in der Seitenleiste der App gibt das Fenster die Größe vor, nicht der Inhalt.
        host.sizingOptions = []
        window.contentView = host
        window.setContentSize(NSSize(width: 260, height: 700))
        window.orderFrontRegardless()
        defer { window.orderOut(nil) }
        for _ in 0..<10 {
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        }
        let bounds = host.bounds
        XCTAssertEqual(bounds.height, 700, accuracy: 1)
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: bounds))
        host.cacheDisplay(in: bounds, to: rep)
        let scale = CGFloat(rep.pixelsHigh) / bounds.height
        // Oben links liegt nur Hintergrund (Abstand der Reiter 12 und 8 Punkte).
        let background = try XCTUnwrap(rep.colorAt(x: 1, y: 1)?.usingColorSpace(.deviceRGB))
        for row in 0..<rep.pixelsHigh {
            for column in 0..<rep.pixelsWide {
                guard let color = rep.colorAt(x: column, y: row)?.usingColorSpace(.deviceRGB) else { continue }
                let difference =
                    abs(color.redComponent - background.redComponent)
                    + abs(color.greenComponent - background.greenComponent)
                    + abs(color.blueComponent - background.blueComponent)
                if difference > 0.15 { return Int(CGFloat(row) / scale) }
            }
        }
        return Int(bounds.height)
    }
}
