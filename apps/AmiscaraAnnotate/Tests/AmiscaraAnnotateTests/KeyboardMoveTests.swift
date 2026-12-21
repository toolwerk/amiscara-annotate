import CoreGraphics
import XCTest

/// Pfeiltasten im Raster der Bibliothek und die Eingabe einer Seitennummer.
final class KeyboardMoveTests: XCTestCase {
    /// Sieben Dokumente in drei Spalten: 0 1 2 / 3 4 5 / 6.
    func testGridMoves() {
        func go(_ move: GridMove, _ from: Int?) -> Int? { move.index(from: from, columns: 3, count: 7) }
        XCTAssertEqual(go(.right, nil), 0)
        XCTAssertEqual(go(.right, 2), 3)
        XCTAssertEqual(go(.right, 6), 6)
        XCTAssertEqual(go(.left, 0), 0)
        XCTAssertEqual(go(.down, 1), 4)
        // Die letzte Zeile ist kürzer: ihr letztes Dokument.
        XCTAssertEqual(go(.down, 4), 6)
        XCTAssertEqual(go(.down, 6), 6)
        XCTAssertEqual(go(.up, 4), 1)
        XCTAssertEqual(go(.up, 1), 1)
        XCTAssertEqual(go(.up, 9), 0)
        XCTAssertNil(GridMove.down.index(from: nil, columns: 3, count: 0))
    }

    /// Spalten wie das Raster sie legt: 140 Punkte je Dokument, 20 dazwischen und am Rand.
    func testGridColumns() {
        XCTAssertEqual(GridMove.columns(width: 100), 1)
        XCTAssertEqual(GridMove.columns(width: 339), 1)
        XCTAssertEqual(GridMove.columns(width: 340), 2)
        XCTAssertEqual(GridMove.columns(width: 500), 3)
    }

    func testPageNumber() {
        XCTAssertEqual(PageNumber.page("3", count: 12), 2)
        XCTAssertEqual(PageNumber.page(" 12 ", count: 12), 11)
        XCTAssertEqual(PageNumber.page("99", count: 12), 11)
        XCTAssertEqual(PageNumber.page("0", count: 12), 0)
        XCTAssertNil(PageNumber.page("drei", count: 12))
        XCTAssertNil(PageNumber.page("1", count: 0))
    }
}
