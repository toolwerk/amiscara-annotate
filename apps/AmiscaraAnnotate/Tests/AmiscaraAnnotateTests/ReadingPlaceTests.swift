import CoreGraphics
import XCTest

final class ReadingPlaceTests: XCTestCase {
    private func place(page: Int, offset: CGFloat, zoom: ZoomMode = .fitWidth) -> ReadingPlace {
        ReadingPlace(page: page, offset: offset, settings: ViewSettings(mode: .twoPages, coverAlone: false, zoom: zoom))
    }

    /// Eine gültige Stelle bleibt, wie sie ist.
    func testValidPlaceStays() {
        let valid = place(page: 3, offset: 0.4, zoom: .free(1.5))
        XCTAssertEqual(valid.clamped(pageCount: 10), valid)
    }

    /// Hat das Dokument weniger Seiten als gemerkt, gilt die letzte; ohne Seiten die erste.
    func testPageStaysInDocument() {
        XCTAssertEqual(place(page: 40, offset: 0.2).clamped(pageCount: 10).page, 9)
        XCTAssertEqual(place(page: -1, offset: 0.2).clamped(pageCount: 10).page, 0)
        XCTAssertEqual(place(page: 5, offset: 0.2).clamped(pageCount: 0).page, 0)
    }

    /// Die Stelle in der Seite bleibt in 0…1, nicht endlich wird sie 0.
    func testOffsetInRange() {
        XCTAssertEqual(place(page: 0, offset: -0.5).clamped(pageCount: 1).offset, 0)
        XCTAssertEqual(place(page: 0, offset: 1.5).clamped(pageCount: 1).offset, 1)
        XCTAssertEqual(place(page: 0, offset: .nan).clamped(pageCount: 1).offset, 0)
    }

    /// Ein freier Zoom kommt in die Grenzen des Zooms, Ansicht und Deckblatt bleiben.
    func testFreeZoomInRange() {
        let clamped = place(page: 0, offset: 0, zoom: .free(20)).clamped(pageCount: 1)
        XCTAssertEqual(clamped.settings.zoom, .free(8))
        XCTAssertEqual(clamped.settings.mode, .twoPages)
        XCTAssertFalse(clamped.settings.coverAlone)
        XCTAssertEqual(place(page: 0, offset: 0, zoom: .free(.nan)).clamped(pageCount: 1).settings.zoom, .free(1))
        XCTAssertEqual(place(page: 0, offset: 0, zoom: .fitPage).clamped(pageCount: 1).settings.zoom, .fitPage)
    }
}
