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

    /// Fortlaufend horizontal: sichtbarer Ausschnitt mit der linken Kante der Seite `page`
    /// (Seite i ab 16 + i * 628, das Dokument 824 hoch).
    private func left(of page: Int, width: CGFloat = 400) -> CGRect {
        CGRect(x: 16 + CGFloat(page) * 628, y: 0, width: width, height: 824)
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

    /// „Nächste Seite“ geht in jeder Ansicht eine Zeile weiter, am Rand nicht; nach dem Scrollen
    /// gilt der sichtbare Teil der neuen Seite, lesbar sind auch ihre Nachbarn.
    func testTurnMovesOneRowInEveryMode() {
        let controller = controller()
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 0), liveZoom: false)
        XCTAssertFalse(controller.turn(by: -1))
        XCTAssertTrue(controller.turn(by: 1))
        XCTAssertEqual(controller.currentPage, 1)
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 4), liveZoom: false)
        guard let part = controller.visiblePart, let frame = controller.layout?.pageFrames[4] else {
            return XCTFail("kein Ausschnitt")
        }
        XCTAssertEqual(part.page, 4)
        XCTAssertEqual(part.rect, top(of: 4).intersection(frame).offsetBy(dx: -frame.minX, dy: -frame.minY))
        XCTAssertTrue(controller.isVisible(4))
        XCTAssertFalse(controller.isVisible(8))
        XCTAssertTrue(Set([3, 4, 5]).isSubset(of: controller.readablePages))
        XCTAssertFalse(controller.readablePages.contains(8))
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 9), liveZoom: false)
        XCTAssertFalse(controller.turn(by: 1))

        _ = controller.apply(settings(.twoPages))
        let page = controller.currentPage
        XCTAssertTrue(controller.turn(by: -1))
        XCTAssertLessThan(controller.currentPage, page)
    }

    /// Der Wechsel zwischen vertikal und horizontal behält die Seite, in beide Richtungen;
    /// horizontal gilt ganze Seite, die Seite folgt der Mitte in x.
    func testAxisChangeKeepsPage() {
        let controller = controller()
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 6), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 6)

        XCTAssertEqual(controller.apply(ViewSettings(mode: .continuousHorizontal)), .layout)
        XCTAssertEqual(controller.axis, .horizontal)
        XCTAssertFalse(controller.isPaged)
        XCTAssertFalse(controller.flip(by: 1))
        XCTAssertEqual(controller.settings.zoom, .fitPage)
        XCTAssertEqual(controller.currentPage, 6)
        XCTAssertEqual(controller.currentRowFrame?.minX, 16 + 6 * 628)
        XCTAssertEqual(controller.layout?.contentSize, CGSize(width: 16 + 10 * 628, height: 824))
        XCTAssertEqual(controller.targetZoom(viewport: CGSize(width: 1288, height: 412)) ?? 0, 0.5, accuracy: 1e-9)

        // Breites Fenster: die Mitte liegt schon in Seite 7, Seite 6 ist links zu sehen.
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: left(of: 6, width: 1400), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 6)
        // Seitwärts weitergescrollt: die Seite folgt der Mitte.
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: left(of: 8), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 8)

        XCTAssertEqual(controller.apply(ViewSettings()), .layout)
        XCTAssertEqual(controller.axis, .vertical)
        XCTAssertEqual(controller.currentPage, 8)
        XCTAssertEqual(controller.currentRowFrame?.minY, 16 + 8 * 808)
    }

    /// Fortlaufend horizontal mit breitem Fenster: am Ende des Scrollbereichs ist die letzte
    /// Seite die aktuelle, zurück am Anfang die erste.
    func testHorizontalEndsReachFirstAndLastPage() {
        let controller = controller(settings: ViewSettings(mode: .continuousHorizontal))
        let width: CGFloat = 16 + 10 * 628
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: width - 2000, y: 0, width: 2000, height: 824),
            liveZoom: false)
        XCTAssertEqual(controller.currentPage, 9)
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: 0, width: 2000, height: 824), liveZoom: false)
        XCTAssertEqual(controller.currentPage, 0)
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
        XCTAssertEqual(controller.leadingEdge(page: 4, offset: 0.5), target)
        // Bei 0 mit dem Rand darüber, wie nach oben.
        XCTAssertEqual(controller.leadingEdge(page: 4, offset: 0), 4 * 808)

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
        controller.readingInset = CGPoint(x: 0, y: 50 + 0.25 * 792)
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: 16 + 2 * 808 - 50, width: 644, height: 400),
            liveZoom: false)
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
        XCTAssertEqual(controller.leadingEdge(page: 4, offset: 0.3) ?? 0, target, accuracy: 1e-9)
        controller.startApplied()
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: target, width: 1272, height: 400), liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.page, 3)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.3, accuracy: 1e-9)
        // Eine Seite außerhalb des Layouts hat keine Oberkante.
        XCTAssertNil(controller.leadingEdge(page: 7, offset: 0))
    }

    /// Ein Wechsel der Ansicht, Blättern oder ein Sprung vor dem Anwenden verwirft die
    /// Lesestelle.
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

        // Ein Sprung aus der Seitenleiste ebenso.
        let jumped = CanvasController()
        XCTAssertTrue(jumped.setDocument(FakeRenderer(pages: 10), settings: ViewSettings(), start: (2, 0.5)))
        XCTAssertNotNil(jumped.jump(page: 7, top: nil))
        XCTAssertNil(jumped.pendingStart)
        XCTAssertEqual(jumped.currentPage, 7)
    }

    /// Fortlaufend horizontal: die Lesestelle ist die linke Kante des Ausschnitts in Breiten
    /// der Seite, mit dem Einzug links; die Höhe zählt nicht.
    func testHorizontalPositionInWidths() {
        let controller = CanvasController()
        XCTAssertTrue(
            controller.setDocument(
                FakeRenderer(pages: 10), settings: ViewSettings(mode: .continuousHorizontal), start: (4, 0.5)))
        XCTAssertEqual(controller.currentPage, 4)
        let target: CGFloat = 16 + 4 * 628 + 0.5 * 612
        XCTAssertEqual(controller.leadingEdge(page: 4, offset: 0.5), target)
        // Bei 0 mit dem Rand davor, wie nach links.
        XCTAssertEqual(controller.leadingEdge(page: 4, offset: 0), 4 * 628)
        XCTAssertNil(controller.leadingEdge(page: 10, offset: 0))

        controller.startApplied()
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: target, y: 300, width: 400, height: 300), liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.page, 4)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.5, accuracy: 1e-9)

        // Mit Einzug links (Leisten) zählt die Kante rechts davon, der Einzug oben nicht.
        controller.readingInset = CGPoint(x: 0.25 * 612, y: 300)
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 16 + 6 * 628, y: 0, width: 400, height: 824),
            liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.page, 6)
        XCTAssertEqual(controller.reportedPosition?.offset ?? 0, 0.25, accuracy: 1e-9)

        // Im Abstand vor einer Seite zählt sie mit Stelle 0.
        controller.readingInset = .zero
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 16 + 7 * 628 - 8, y: 0, width: 400, height: 824),
            liveZoom: false)
        XCTAssertEqual(controller.reportedPosition?.page, 7)
        XCTAssertEqual(controller.reportedPosition?.offset, 0)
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

    // MARK: Links, Zurück und Vorwärts

    /// Doppelseite: ein Link springt in das Paar der Zielseite, Zurück stellt die alte Lage
    /// her, Vorwärts wieder die neue.
    func testFollowInTwoPagesAndBack() {
        let controller = controller(settings: settings(.twoPages))
        // Deckblatt allein: Seite 0 ab (16, 16).
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 10, y: 30, width: 600, height: 400), liveZoom: false)
        let start = CanvasLocation(page: 0, left: -6, top: 14)
        XCTAssertEqual(controller.location, start)

        let target = CanvasLocation(page: 5, top: 100)
        XCTAssertEqual(controller.follow(target), target)
        XCTAssertEqual(controller.layout?.spreads, [[5, 6]])
        XCTAssertEqual(controller.currentPage, 5)
        XCTAssertTrue(controller.history.canGoBack)
        let point = controller.scrollPoint(for: target)
        XCTAssertNil(point?.x)
        XCTAssertEqual(point?.y, 116)

        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: 116, width: 600, height: 400), liveZoom: false)
        XCTAssertEqual(controller.goBack(), start)
        XCTAssertEqual(controller.layout?.spreads, [[0]])
        let back = controller.scrollPoint(for: start)
        XCTAssertEqual(back?.x, 10)
        XCTAssertEqual(back?.y, 30)
        XCTAssertFalse(controller.history.canGoBack)
        XCTAssertTrue(controller.history.canGoForward)

        XCTAssertEqual(controller.goForward(), CanvasLocation(page: 5, left: -16, top: 100))
        XCTAssertEqual(controller.layout?.spreads, [[5, 6]])
        XCTAssertNil(controller.goForward())
    }

    /// Fortlaufend wird die Zeile der Zielseite die aktuelle und bleibt es an der Stelle;
    /// eine Seite außerhalb des Dokuments springt nicht und merkt nichts.
    func testFollowContinuousAndInvalidPage() {
        let controller = controller()
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 2), liveZoom: false)
        let target = CanvasLocation(page: 7, left: 20, top: 50)
        XCTAssertEqual(controller.follow(target), target)
        XCTAssertEqual(controller.currentPage, 7)
        let point = controller.scrollPoint(for: target)
        XCTAssertEqual(point?.x, 36)
        XCTAssertEqual(point?.y, 16 + 7 * 808 + 50)
        // Ohne top: die Oberkante der Seite mit Rand.
        XCTAssertEqual(controller.scrollPoint(for: CanvasLocation(page: 3))?.y, 3 * 808)

        // Hohes Fenster an der Stelle: die Mitte liegt in Seite 8, Seite 7 bleibt aktuell.
        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 0, y: point?.y ?? 0, width: 644, height: 1700),
            liveZoom: false)
        XCTAssertEqual(controller.currentPage, 7)

        XCTAssertNil(controller.follow(CanvasLocation(page: 10)))
        XCTAssertNil(controller.follow(CanvasLocation(page: -1)))
        XCTAssertEqual(controller.history.backStack, [CanvasLocation(page: 2, left: -16, top: 0)])
    }

    /// Fortlaufend horizontal: Links und Sprünge führen seitwärts an die Seite, ohne
    /// `left` an ihre linke Kante mit Rand, ohne `top` bleibt die Höhe; Zurück führt an
    /// die alte Stelle.
    func testFollowAndJumpHorizontal() throws {
        let controller = controller(settings: ViewSettings(mode: .continuousHorizontal))
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: left(of: 2), liveZoom: false)
        let target = CanvasLocation(page: 7, left: 20, top: 50)
        XCTAssertEqual(controller.follow(target), target)
        XCTAssertEqual(controller.currentPage, 7)
        let point = try XCTUnwrap(controller.scrollPoint(for: target))
        XCTAssertEqual(point.x, 16 + 7 * 628 + 20)
        XCTAssertEqual(point.y, 16 + 50)
        let edge = try XCTUnwrap(controller.scrollPoint(for: CanvasLocation(page: 3)))
        XCTAssertEqual(edge.x, 3 * 628)
        XCTAssertNil(edge.y)

        controller.viewportChanged(
            displayScale: 1, zoom: 1, visible: CGRect(x: 16 + 7 * 628 + 20, y: 66, width: 400, height: 300),
            liveZoom: false)
        let jumped = try XCTUnwrap(controller.jump(page: 5, top: 100))
        XCTAssertEqual(jumped.x, 5 * 628)
        XCTAssertEqual(jumped.y, 116)
        XCTAssertEqual(controller.currentPage, 5)
        XCTAssertNil(controller.jump(page: 10, top: nil))

        let back = try XCTUnwrap(controller.goBack())
        XCTAssertEqual(back, target)
        XCTAssertEqual(controller.currentPage, 7)
        XCTAssertEqual(controller.scrollPoint(for: back)?.x, 16 + 7 * 628 + 20)
    }

    /// Ein Auftrag wirkt einmal, ein übergangener gar nicht; ein neues Dokument leert den Verlauf.
    func testNavigationOnceAndNewDocumentClearsHistory() {
        let controller = controller()
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 0), liveZoom: false)
        let follow = CanvasNavigation(id: 1, action: .follow(CanvasLocation(page: 4)))
        XCTAssertEqual(controller.perform(follow), CanvasLocation(page: 4))
        XCTAssertNil(controller.perform(follow))
        XCTAssertEqual(controller.history.backStack.count, 1)

        let back = CanvasNavigation(id: 2, action: .back)
        controller.skip(back)
        XCTAssertNil(controller.perform(back))
        XCTAssertTrue(controller.history.canGoBack)

        // Ein Sprung, nach dessen Klick die Ansicht weitergescrollt ist, entfällt.
        let generation = controller.viewGeneration
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 5), liveZoom: false)
        let late = CanvasNavigation(
            id: 3, action: .follow(CanvasLocation(page: 8), generation: generation))
        XCTAssertNil(controller.perform(late))
        let current = CanvasNavigation(
            id: 4, action: .follow(CanvasLocation(page: 8), generation: controller.viewGeneration))
        XCTAssertEqual(controller.perform(current), CanvasLocation(page: 8))
        XCTAssertEqual(controller.history.backStack.count, 2)

        XCTAssertTrue(controller.setDocument(FakeRenderer(pages: 3), settings: ViewSettings()))
        XCTAssertFalse(controller.history.canGoBack)
        XCTAssertNil(controller.goBack())
        XCTAssertNil(controller.location)
    }

    /// Sprung fortlaufend: das Ziel ist die Oberkante der Seite plus `top`, ohne `top` mit
    /// dem Rand darüber; die Seite bleibt aktuell, solange sie zu sehen ist. Eine Seite,
    /// die es nicht gibt, ändert nichts.
    func testJumpContinuous() throws {
        let controller = controller()
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: top(of: 0), liveZoom: false)
        XCTAssertEqual(try XCTUnwrap(controller.jump(page: 7, top: 100)?.y), 16 + 7 * 808 + 100, accuracy: 1e-9)
        XCTAssertEqual(controller.currentPage, 7)
        // Hohes Fenster ab der Überschrift: die Mitte liegt schon in Seite 8.
        let landed = CGRect(x: 0, y: 16 + 7 * 808 + 100, width: 644, height: 1700)
        controller.viewportChanged(displayScale: 1, zoom: 1, visible: landed, liveZoom: false)
        XCTAssertEqual(controller.currentPage, 7)

        XCTAssertEqual(try XCTUnwrap(controller.jump(page: 2, top: nil)?.y), 2 * 808, accuracy: 1e-9)
        XCTAssertEqual(controller.currentPage, 2)
        XCTAssertNil(controller.jump(page: 10, top: nil))
        XCTAssertNil(controller.jump(page: -1, top: 10))
        XCTAssertEqual(controller.currentPage, 2)
    }

    /// Sprung geblättert: die Zeile der Seite wird angeordnet, in der Doppelseite auch auf
    /// die rechte Seite; `top` bleibt in der Seite.
    func testJumpPaged() throws {
        let single = controller(settings: settings(.singlePage))
        XCTAssertEqual(try XCTUnwrap(single.jump(page: 6, top: 50)?.y), 16 + 50, accuracy: 1e-9)
        XCTAssertEqual(single.layout?.spreads, [[6]])
        XCTAssertEqual(single.currentPage, 6)
        XCTAssertEqual(try XCTUnwrap(single.jump(page: 6, top: 5000)?.y), 16 + 792, accuracy: 1e-9)

        let spread = controller(settings: settings(.twoPages))
        XCTAssertEqual(try XCTUnwrap(spread.jump(page: 4, top: nil)?.y), 0, accuracy: 1e-9)
        XCTAssertEqual(spread.layout?.spreads, [[3, 4]])
        XCTAssertEqual(spread.currentPage, 3)
        XCTAssertTrue(spread.flip(by: 1))
        XCTAssertEqual(spread.layout?.spreads, [[5, 6]])
    }
}
