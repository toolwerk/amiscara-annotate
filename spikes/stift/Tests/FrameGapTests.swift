import XCTest

final class FrameGapTests: XCTestCase {
    private let interval = 1.0 / 120

    func testRegularFramesMissNothing() {
        XCTAssertEqual(FrameGap.missed(gap: interval, interval: interval), 0)
        XCTAssertEqual(FrameGap.missed(gap: interval * 1.4, interval: interval), 0)
    }

    func testGapCountsEachDroppedFrame() {
        XCTAssertEqual(FrameGap.missed(gap: interval * 2, interval: interval), 1)
        XCTAssertEqual(FrameGap.missed(gap: interval * 3, interval: interval), 2)
        XCTAssertEqual(FrameGap.missed(gap: interval * 10.2, interval: interval), 9)
    }

    func testInvalidIntervalMissesNothing() {
        XCTAssertEqual(FrameGap.missed(gap: 1, interval: 0), 0)
    }
}
