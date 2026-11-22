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

    /// Ein neues Dokument beginnt an der Seite des Tabs, begrenzt auf das Dokument;
    /// geblättert ist es die Zeile mit der Seite.
    func testNewDocumentStartsAtPage() {
        let continuous = CanvasController()
        XCTAssertTrue(continuous.setDocument(FakeRenderer(pages: 10), settings: ViewSettings(), page: 6))
        XCTAssertEqual(continuous.currentPage, 6)
        XCTAssertEqual(continuous.currentRowFrame?.minY, 16 + 6 * 808)

        let paged = CanvasController()
        XCTAssertTrue(paged.setDocument(FakeRenderer(pages: 10), settings: settings(.twoPages), page: 4))
        XCTAssertEqual(paged.layout?.spreads, [[3, 4]])
        XCTAssertEqual(paged.currentPage, 3)

        XCTAssertTrue(paged.setDocument(FakeRenderer(pages: 3), settings: settings(.singlePage), page: 99))
        XCTAssertEqual(paged.currentPage, 2)
        XCTAssertTrue(paged.setDocument(FakeRenderer(pages: 3), settings: settings(.singlePage), page: -5))
        XCTAssertEqual(paged.currentPage, 0)
        // Dasselbe Dokument springt nicht.
        let document = FakeRenderer(pages: 10)
        XCTAssertTrue(continuous.setDocument(document, settings: ViewSettings(), page: 2))
        XCTAssertFalse(continuous.setDocument(document, settings: ViewSettings(), page: 8))
        XCTAssertEqual(continuous.currentPage, 2)
    }

    /// Vor der ersten Größe meldet die Ansicht ein leeres Sichtfeld: die Startseite bleibt,
    /// auch wenn danach die Mitte des Sichtfelds schon in der nächsten Seite liegt.
    func testStartPageSurvivesEmptyViewport() {
        let controller = CanvasController()
        XCTAssertTrue(controller.setDocument(FakeRenderer(pages: 10), settings: ViewSettings(), page: 6))
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: 6 * 808, width: 0, height: 0), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 6)
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 6, height: 1700), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 6)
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
}
