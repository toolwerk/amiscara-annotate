import XCTest

/// Wann die App nach Updates sucht (#56, docs/release.md).
final class UpdaterConfigTests: XCTestCase {
    private let path = "/Applications/Amiscara Annotate.app"
    private let feed = "https://example.org/appcast.xml"
    private let key = Data(repeating: 7, count: 32).base64EncodedString()

    private func configured(path: String? = nil, _ info: [String: Any]) -> Bool {
        UpdaterConfig.isConfigured(path: path ?? self.path, info: info)
    }

    func testAppWithFeedAndKeyIsConfigured() {
        XCTAssertTrue(configured(["SUFeedURL": feed, "SUPublicEDKey": key]))
    }

    func testPlaceholderEmptyOrBrokenKeyIsNot() {
        for bad in ["__SPARKLE_PUBLIC_KEY__", "", "abc", Data(repeating: 7, count: 31).base64EncodedString()] {
            XCTAssertFalse(configured(["SUFeedURL": feed, "SUPublicEDKey": bad]), bad)
        }
        XCTAssertFalse(configured(["SUFeedURL": feed]))
    }

    func testFeedNeedsHTTPS() {
        XCTAssertFalse(configured(["SUFeedURL": "http://example.org/appcast.xml", "SUPublicEDKey": key]))
        XCTAssertFalse(configured(["SUPublicEDKey": key]))
    }

    func testOutsideAnAppBundleIsNot() {
        XCTAssertFalse(configured(path: "/tmp/amiscara-annotate", ["SUFeedURL": feed, "SUPublicEDKey": key]))
    }
}
