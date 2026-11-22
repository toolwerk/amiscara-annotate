import CoreGraphics
import XCTest

@MainActor
final class CanvasControllerTests: XCTestCase {
    private func controller(pages: Int = 10, settings: ViewSettings = ViewSettings()) -> CanvasController {
        let controller = CanvasController()
        XCTAssertTrue(controller.setDocument(FakeRenderer(pages: pages), settings: settings))
        return controller
    }

    private func settings(_ mode: ViewMode, coverAlone: Bool = true) -> ViewSettings {
        ViewSettings(mode: mode, coverAlone: coverAlone)
    }

    /// Sichtbarer Ausschnitt mit der Oberkante der Seite `page` fortlaufend (Seite i ab 16 + i * 808).
    private func top(of page: Int, height: CGFloat = 400) -> CGRect {
        CGRect(x: 0, y: 16 + CGFloat(page) * 808, width: 644, height: height)
    }

    /// Ein neuer Stil geht an die Ebenen, derselbe noch einmal nicht; ein neues Dokument
    /// behält ihn.
    func testStyleReachesLayersAndSurvivesNewDocument() {
        let controller = controller()
        XCTAssertFalse(controller.setStyle(.normal))
        XCTAssertTrue(controller.setStyle(.sepia))
        XCTAssertFalse(controller.setStyle(.sepia))
        XCTAssertEqual(controller.tiled.style, .sepia)
        XCTAssertTrue(controller.setDocument(FakeRenderer(pages: 2), settings: ViewSettings()))
        XCTAssertEqual(controller.tiled.style, .sepia)
    }

    /// Der Wechsel der Ansicht behält die Seite, auch über eine Doppelseite hinweg.
    func testModeChangeKeepsPage() {
        let controller = controller()
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 3), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 3)

        XCTAssertEqual(controller.apply(settings(.twoPages)), .layout)
        XCTAssertEqual(controller.currentPage, 3)
        XCTAssertEqual(Set(controller.layout?.pageFrames.keys.map { $0 } ?? []), [3, 4])
        XCTAssertEqual(controller.apply(settings(.singlePage)), .layout)
        XCTAssertEqual(controller.currentPage, 3)

        // Einzelseite 2, Doppelseite 1|2, zurück auf Einzelseite 2.
        XCTAssertTrue(controller.flip(by: -1))
        XCTAssertEqual(controller.currentPage, 2)
        _ = controller.apply(settings(.twoPages))
        XCTAssertEqual(controller.currentPage, 1)
        _ = controller.apply(settings(.singlePage))
        XCTAssertEqual(controller.currentPage, 2)

        // Ohne Deckblatt: 2 steht in 2|3.
        _ = controller.apply(settings(.twoPages, coverAlone: false))
        XCTAssertEqual(controller.layout?.spreads, [[2, 3]])
    }

    /// Fortlaufend nach dem Wechsel bleibt die Ankerseite aktuell, solange sie zu sehen ist.
    func testContinuousKeepsAnchorWhileVisible() {
        let controller = controller(settings: settings(.singlePage))
        XCTAssertTrue(controller.flip(by: 5))
        XCTAssertEqual(controller.apply(settings(.continuous)), .layout)
        // Hohes Fenster: die Mitte liegt schon in Seite 6, Seite 5 ist oben zu sehen.
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 5, height: 1700), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 5)
        // Weiter gescrollt: die Seite folgt der Mitte.
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 8), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 8)
        _ = controller.apply(settings(.singlePage))
        XCTAssertEqual(controller.currentPage, 8)
    }

    /// Blättern geht nur geblättert und endet an Anfang und Ende.
    func testFlipStopsAtEnds() {
        let continuous = controller()
        XCTAssertFalse(continuous.flip(by: 1))

        let paged = controller(pages: 5, settings: settings(.twoPages))
        XCTAssertEqual(paged.layout?.spreads, [[0]])
        XCTAssertFalse(paged.flip(by: -1))
        XCTAssertTrue(paged.flip(by: 1))
        XCTAssertEqual(paged.layout?.spreads, [[1, 2]])
        XCTAssertTrue(paged.flip(by: 5))
        XCTAssertEqual(paged.layout?.spreads, [[3, 4]])
        XCTAssertFalse(paged.flip(by: 1))
        XCTAssertEqual(paged.currentPage, 3)
    }

    /// Seitenbreite rechnet mit allen Zeilen (das Deckblatt nicht doppelt so groß), ganze
    /// Seite geblättert mit der aktuellen Zeile.
    func testFitZooms() {
        let viewport = CGSize(width: 1272, height: 10_000)
        let paged = controller(pages: 5, settings: ViewSettings(mode: .twoPages, zoom: .fitWidth))
        // Breiteste Zeile: zwei Seiten 612 + 16 + 612, mit Rand 1272.
        XCTAssertEqual(paged.targetZoom(viewport: viewport) ?? 0, 1, accuracy: 1e-9)

        _ = paged.apply(ViewSettings(mode: .twoPages, zoom: .fitPage))
        // Das Deckblatt allein: 644 breit mit Rand.
        XCTAssertEqual(paged.targetZoom(viewport: viewport) ?? 0, 1272 / 644, accuracy: 1e-9)
        XCTAssertTrue(paged.flip(by: 1))
        XCTAssertEqual(paged.targetZoom(viewport: viewport) ?? 0, 1, accuracy: 1e-9)

        _ = paged.apply(ViewSettings(mode: .twoPages, zoom: .free(20)))
        XCTAssertEqual(paged.targetZoom(viewport: viewport), 8)
        XCTAssertFalse(paged.followsViewport)
    }

    /// Nach einer Geste überschreiben veraltete Einstellungen des Modells den Zoom nicht;
    /// ein neuer Befehl gilt.
    func testGestureZoomSurvivesStaleSettings() {
        let controller = controller()
        controller.userZoomed(2)
        XCTAssertEqual(controller.apply(ViewSettings()), .none)
        XCTAssertEqual(controller.settings.zoom, .free(2))
        // Das Modell zieht nach.
        XCTAssertEqual(controller.apply(ViewSettings(zoom: .free(2))), .none)
        // Danach gilt ein Befehl wieder, auch zurück auf Seitenbreite.
        XCTAssertEqual(controller.apply(ViewSettings()), .zoom)
        XCTAssertEqual(controller.settings.zoom, .fitWidth)

        // Ein Befehl, bevor das Modell nachgezogen hat, gilt ebenso.
        controller.userZoomed(3)
        XCTAssertEqual(controller.apply(ViewSettings(zoom: .fitPage)), .zoom)
        XCTAssertEqual(controller.settings.zoom, .fitPage)
        // Ein Wechsel der Ansicht bringt ihren Standardzoom mit, auch direkt nach einer Geste.
        controller.userZoomed(1.5)
        XCTAssertEqual(controller.apply(ViewSettings(mode: .singlePage)), .layout)
        XCTAssertEqual(controller.settings.mode, .singlePage)
        XCTAssertEqual(controller.settings.zoom, .fitPage)
    }

    /// Offset der Lesestelle, wenn `anchor` eine ist.
    private func position(of anchor: CanvasAnchor) -> (page: Int, offset: CGFloat)? {
        if case .position(let page, let offset) = anchor { return (page, offset) }
        return nil
    }

    /// Fortlaufend: das Dokument startet auf Seite und Stelle, meldet bis zum Anwenden
    /// nichts und danach die Stelle an der Oberkante des Ausschnitts.
    func testContinuousStartsAtPosition() {
        let controller = CanvasController()
        XCTAssertTrue(controller.setDocument(FakeRenderer(pages: 10), settings: ViewSettings(), start: (4, 0.5)))
        XCTAssertEqual(controller.currentPage, 4)
        XCTAssertEqual(position(of: controller.startAnchor)?.page, 4)
        XCTAssertEqual(position(of: controller.startAnchor)?.offset, 0.5)
        let target: CGFloat = 16 + 4 * 808 + 0.5 * 792
        XCTAssertEqual(controller.top(page: 4, offset: 0.5), target)
        // Bei 0 mit dem Rand darüber, wie nach oben.
        XCTAssertEqual(controller.top(page: 4, offset: 0), 4 * 808)

        // Die Scroll-Ansicht hat noch keine Größe: nichts gemeldet, die Seite bleibt.
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: .zero, liveZoom: false)
        XCTAssertNil(controller.reportedPosition)
        XCTAssertEqual(controller.currentPage, 4)

        controller.startApplied()
        XCTAssertNil(position(of: controller.startAnchor))
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: target, width: 644, height: 400), liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.page, 4)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.5, accuracy: 1e-9)
        XCTAssertEqual(controller.currentPage, 4)

        // Unter der Schwelle keine neue Meldung, darüber schon.
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: target + 2, width: 644, height: 400), liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.5, accuracy: 1e-9)
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: target + 8, width: 644, height: 400), liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.5 + 8 / 792, accuracy: 1e-9)

        // Die Oberkante liegt in Seite 6, die Mitte in Seite 7: gemeldet wird Seite 6.
        let top: CGFloat = 16 + 6 * 808 + 0.9 * 792
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: top, width: 644, height: 400), liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.page, 6)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.9, accuracy: 1e-9)
        XCTAssertEqual(controller.currentPage, 7)
    }

    /// Steht die Oberkante an der Unterkante einer Seite oder im Abstand darunter (so
    /// scrollt `.top`), zählt die nächste Seite mit Stelle 0.
    func testTopAtGapReportsNextPage() {
        let controller = controller()
        for y: CGFloat in [4 * 808, 4 * 808 + 8] {
            controller.viewportChanged(
                displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: y, width: 644, height: 400), liveZoom: false)
            XCTAssertEqual(controller.reportedPosition?.page, 4, "y \(y)")
            XCTAssertEqual(controller.reportedPosition?.offset, 0, "y \(y)")
        }
    }

    /// Mit Abstand oberhalb der Scroll-Ansicht (Leisten auf dem iPad) zählt die Oberkante
    /// darunter.
    func testTopInsetMovesReportedTop() {
        let controller = controller()
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: 16 + 2 * 808 - 50, width: 644, height: 400),
            liveZoom: false, topInset: 50 + 0.25 * 792)
        XCTAssertEqual(controller.reportedPosition?.page, 2)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.25, accuracy: 1e-9)
    }

    /// Doppelseite: die Zeile mit der gemerkten Seite steht, gemeldet wird ihre erste Seite.
    func testTwoPagesStartsAtPosition() {
        let controller = CanvasController()
        XCTAssertTrue(
            controller.setDocument(
                FakeRenderer(pages: 10), settings: ViewSettings(mode: .twoPages), start: (4, 0.3)))
        XCTAssertEqual(controller.layout?.spreads, [[3, 4]])
        XCTAssertEqual(controller.currentPage, 3)
        let target: CGFloat = 16 + 0.3 * 792
        XCTAssertEqual(controller.top(page: 4, offset: 0.3) ?? 0, target, accuracy: 1e-9)
        controller.startApplied()
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: target, width: 1272, height: 400), liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.page, 3)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.3, accuracy: 1e-9)
        // Eine Seite außerhalb des Layouts hat keine Oberkante.
        XCTAssertNil(controller.top(page: 7, offset: 0))
    }

    /// Ein Wechsel der Ansicht oder Blättern vor dem Anwenden verwirft die Lesestelle.
    func testLayoutChangeDropsPendingStart() {
        let controller = CanvasController()
        XCTAssertTrue(controller.setDocument(FakeRenderer(pages: 10), settings: ViewSettings(), start: (4, 0.5)))
        XCTAssertEqual(controller.apply(ViewSettings(mode: .singlePage)), .layout)
        XCTAssertNil(controller.pendingStart)
        XCTAssertEqual(controller.currentPage, 4)

        let paged = CanvasController()
        XCTAssertTrue(
            paged.setDocument(FakeRenderer(pages: 10), settings: ViewSettings(mode: .singlePage), start: (2, 0.5)))
        XCTAssertTrue(paged.flip(by: 1))
        XCTAssertNil(paged.pendingStart)
    }

    /// Die Lesestelle kommt außerhalb des Updates beim Modell an.
    func testPositionReachesCallback() async {
        let controller = controller()
        let reported = expectation(description: "Lesestelle gemeldet")
        controller.onPositionChange = { page, offset in
            XCTAssertEqual(page, 1)
            XCTAssertEqual(offset, 0.5, accuracy: 1e-9)
            reported.fulfill()
        }
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: 16 + 808 + 396, width: 644, height: 400),
            liveZoom: false)
        await fulfillment(of: [reported], timeout: 1)
    }
}
