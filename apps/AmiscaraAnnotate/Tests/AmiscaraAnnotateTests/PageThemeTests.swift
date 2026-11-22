import SwiftUI
import XCTest

@MainActor
final class PageThemeTests: XCTestCase {
    private var suiteName = ""
    private var defaults = UserDefaults.standard

    override func setUp() async throws {
        suiteName = "PageThemeTests-\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suiteName)
    }

    /// Ohne gemerkten Wert gilt „Wie System“, für jedes Dokument und ohne Dokument.
    func testDefaultIsSystem() {
        let store = ThemeStore(defaults: defaults)
        XCTAssertEqual(store.global, .system)
        XCTAssertEqual(store.theme(for: nil), .system)
        XCTAssertEqual(store.theme(for: "/a.pdf"), .system)
        XCTAssertFalse(store.hasOverride("/a.pdf"))
        XCTAssertFalse(store.hasOverride(nil))
    }

    /// Die Ausnahme gilt nur für ihren Pfad und übersteht einen Neustart.
    func testOverridePerPathSurvivesRestart() {
        let store = ThemeStore(defaults: defaults)
        store.setGlobal(.dark)
        store.setOverride(.sepia, for: "/a.pdf")
        XCTAssertEqual(store.theme(for: "/a.pdf"), .sepia)
        XCTAssertEqual(store.theme(for: "/b.pdf"), .dark)

        let restarted = ThemeStore(defaults: defaults)
        XCTAssertEqual(restarted.global, .dark)
        XCTAssertEqual(restarted.theme(for: "/a.pdf"), .sepia)
        XCTAssertTrue(restarted.hasOverride("/a.pdf"))
        XCTAssertEqual(restarted.theme(for: "/b.pdf"), .dark)
    }

    /// Ohne Ausnahme gilt wieder das globale, auch nach einem Neustart.
    func testRemoveOverride() {
        let store = ThemeStore(defaults: defaults)
        store.setGlobal(.light)
        store.setOverride(.night, for: "/a.pdf")
        store.removeOverride("/a.pdf")
        XCTAssertEqual(store.theme(for: "/a.pdf"), .light)
        XCTAssertFalse(store.hasOverride("/a.pdf"))
        XCTAssertFalse(ThemeStore(defaults: defaults).hasOverride("/a.pdf"))
    }

    /// Unbekannte Werte (etwa aus einer neueren Version) fallen auf den Standard zurück.
    func testUnknownValuesAreIgnored() {
        defaults.set("neon", forKey: ThemeStore.globalKey)
        defaults.set(["/a.pdf": "neon", "/b.pdf": "night"], forKey: ThemeStore.overridesKey)
        let store = ThemeStore(defaults: defaults)
        XCTAssertEqual(store.global, .system)
        XCTAssertFalse(store.hasOverride("/a.pdf"))
        XCTAssertEqual(store.theme(for: "/b.pdf"), .night)
    }

    /// Oberfläche und Seitenfarben je Erscheinungsbild.
    func testSchemeAndStyle() {
        XCTAssertEqual(PageTheme.allCases.map(\.colorScheme), [nil, .light, .light, .dark, .dark])
        XCTAssertEqual(PageTheme.allCases.map(\.tileStyle), [.normal, .normal, .sepia, .normal, .night])
    }
}
