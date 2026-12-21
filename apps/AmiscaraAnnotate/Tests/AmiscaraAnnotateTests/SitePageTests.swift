import XCTest

/// Wann „Über“ auf die Webseiten verlinkt (#55, docs/release.md).
final class SitePageTests: XCTestCase {
    func testPagesBelowTheAddress() {
        let info = ["AmiscaraSiteURL": "https://example.org/annotate/"]
        XCTAssertEqual(
            SitePage.allCases.map { $0.url(info: info)?.absoluteString },
            ["https://example.org/annotate/datenschutz.html", "https://example.org/annotate/support.html"])
    }

    func testNoLinkWithoutAddress() {
        for bad in ["__SITE_URL__", "", "http://example.org/", "https://example.org/annotate"] {
            XCTAssertNil(SitePage.privacy.url(info: ["AmiscaraSiteURL": bad]), bad)
        }
        XCTAssertNil(SitePage.privacy.url(info: [:]))
    }
}
