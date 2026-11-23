import CoreGraphics
import XCTest

final class NavigationHistoryTests: XCTestCase {
    private func at(_ page: Int) -> CanvasLocation {
        CanvasLocation(page: page, left: 0, top: CGFloat(page))
    }

    /// Zurück und Vorwärts wechseln die Stellen wie im Browser.
    func testBackAndForward() {
        var history = NavigationHistory()
        XCTAssertFalse(history.canGoBack)
        XCTAssertNil(history.back(from: at(0)))
        history.push(at(0))
        history.push(at(3))
        XCTAssertTrue(history.canGoBack)
        XCTAssertFalse(history.canGoForward)
        // Steht auf 7: zurück zu 3, dann 0, vorwärts wieder 3 und 7.
        XCTAssertEqual(history.back(from: at(7)), at(3))
        XCTAssertEqual(history.back(from: at(3)), at(0))
        XCTAssertFalse(history.canGoBack)
        XCTAssertEqual(history.forward(from: at(0)), at(3))
        XCTAssertEqual(history.forward(from: at(3)), at(7))
        XCTAssertNil(history.forward(from: at(7)))
        XCTAssertEqual(history.backStack, [at(0), at(3)])
    }

    /// Ein neuer Sprung nach Zurück leert Vorwärts.
    func testPushClearsForward() {
        var history = NavigationHistory()
        history.push(at(0))
        XCTAssertEqual(history.back(from: at(5)), at(0))
        XCTAssertTrue(history.canGoForward)
        history.push(at(0))
        XCTAssertFalse(history.canGoForward)
        XCTAssertEqual(history.backStack, [at(0)])
    }

    /// Höchstens 100 Stellen, die älteste fällt zuerst weg.
    func testLimit() {
        var history = NavigationHistory()
        for page in 0..<130 { history.push(at(page)) }
        XCTAssertEqual(history.backStack.count, NavigationHistory.limit)
        XCTAssertEqual(history.backStack.first, at(30))
        XCTAssertEqual(history.backStack.last, at(129))
    }
}
