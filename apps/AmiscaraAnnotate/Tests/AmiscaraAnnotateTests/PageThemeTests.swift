import SwiftUI
import XCTest

/// Einstellungen im Speicher; `writable` false lässt jedes Schreiben scheitern.
final class MemoryAppSettings: AppSettingsStore, @unchecked Sendable {
    var storedAuthor: String?
    var storedTheme: String?
    var writable = true

    func author() -> String? { storedAuthor }

    func setAuthor(_ name: String) -> Bool {
        if writable { storedAuthor = name.isEmpty ? nil : name }
        return writable
    }

    func pageTheme() -> String? { storedTheme }

    func setPageTheme(_ theme: String) -> Bool {
        if writable { storedTheme = theme }
        return writable
    }
}

@MainActor
final class PageThemeTests: XCTestCase {
    private var suiteName = ""
    private var defaults = UserDefaults.standard
    private var settings = MemoryAppSettings()

    override func setUp() async throws {
        suiteName = "PageThemeTests-\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        settings = MemoryAppSettings()
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suiteName)
    }

    /// Ohne gemerkten Wert gilt „Wie System“, für jedes Dokument und ohne Dokument.
    func testDefaultIsSystem() {
        let store = ThemeStore(defaults: defaults, settings: settings)
        XCTAssertEqual(store.global, .system)
        XCTAssertEqual(store.theme(for: nil), .system)
        XCTAssertEqual(store.theme(for: "/a.pdf"), .system)
        XCTAssertFalse(store.hasOverride("/a.pdf"))
        XCTAssertFalse(store.hasOverride(nil))
    }

    /// Die Ausnahme gilt nur für ihren Pfad und übersteht einen Neustart.
    func testOverridePerPathSurvivesRestart() {
        let store = ThemeStore(defaults: defaults, settings: settings)
        store.setGlobal(.dark)
        store.setOverride(.sepia, for: "/a.pdf")
        XCTAssertEqual(store.theme(for: "/a.pdf"), .sepia)
        XCTAssertEqual(store.theme(for: "/b.pdf"), .dark)

        let restarted = ThemeStore(defaults: defaults, settings: settings)
        XCTAssertEqual(restarted.global, .dark)
        XCTAssertEqual(restarted.theme(for: "/a.pdf"), .sepia)
        XCTAssertTrue(restarted.hasOverride("/a.pdf"))
        XCTAssertEqual(restarted.theme(for: "/b.pdf"), .dark)
    }

    /// Ohne Ausnahme gilt wieder das globale, auch nach einem Neustart.
    func testRemoveOverride() {
        let store = ThemeStore(defaults: defaults, settings: settings)
        store.setGlobal(.light)
        store.setOverride(.night, for: "/a.pdf")
        store.removeOverride("/a.pdf")
        XCTAssertEqual(store.theme(for: "/a.pdf"), .light)
        XCTAssertFalse(store.hasOverride("/a.pdf"))
        XCTAssertFalse(ThemeStore(defaults: defaults, settings: settings).hasOverride("/a.pdf"))
    }

    /// Unbekannte Werte (etwa aus einer neueren Version) fallen auf den Standard zurück.
    func testUnknownValuesAreIgnored() {
        defaults.set("neon", forKey: ThemeStore.globalKey)
        defaults.set(["/a.pdf": "neon", "/b.pdf": "night"], forKey: ThemeStore.overridesKey)
        let store = ThemeStore(defaults: defaults, settings: settings)
        XCTAssertEqual(store.global, .system)
        XCTAssertFalse(store.hasOverride("/a.pdf"))
        XCTAssertEqual(store.theme(for: "/b.pdf"), .night)
    }

    /// Das globale aus `UserDefaults` (vor #50) zieht einmal in die Einstellungen um.
    func testGlobalMovesToTheSettings() {
        defaults.set("sepia", forKey: ThemeStore.globalKey)
        // Lässt es sich nicht schreiben, bleibt der alte Wert für den nächsten Start.
        settings.writable = false
        XCTAssertEqual(ThemeStore(defaults: defaults, settings: settings).global, .sepia)
        XCTAssertEqual(defaults.string(forKey: ThemeStore.globalKey), "sepia")

        settings.writable = true
        XCTAssertEqual(ThemeStore(defaults: defaults, settings: settings).global, .sepia)
        XCTAssertEqual(settings.storedTheme, "sepia")
        XCTAssertNil(defaults.object(forKey: ThemeStore.globalKey))

        // Was in den Einstellungen steht, geht vor.
        defaults.set("dark", forKey: ThemeStore.globalKey)
        XCTAssertEqual(ThemeStore(defaults: defaults, settings: settings).global, .sepia)
        XCTAssertNil(defaults.object(forKey: ThemeStore.globalKey))
    }

    /// Lässt sich das globale nicht sichern, gilt es bis zum Beenden und die App sagt es.
    func testFailedThemeIsReported() {
        let store = ThemeStore(defaults: defaults, settings: settings)
        settings.writable = false
        store.setGlobal(.night)
        XCTAssertEqual(store.global, .night)
        XCTAssertTrue(store.failed)
        settings.writable = true
        store.setGlobal(.dark)
        XCTAssertFalse(store.failed)
    }

    /// Der Autorname ist mit jeder Änderung gesichert und nach einem Neustart da.
    func testAuthorNameIsSaved() {
        let author = AuthorName(store: settings)
        XCTAssertEqual(author.text, "")
        author.text = "Frank"
        XCTAssertFalse(author.failed)
        XCTAssertEqual(AuthorName(store: settings).text, "Frank")
        settings.writable = false
        author.text = "Frank N."
        XCTAssertTrue(author.failed)
        XCTAssertEqual(settings.storedAuthor, "Frank")
    }

    /// Oberfläche und Seitenfarben je Erscheinungsbild.
    func testSchemeAndStyle() {
        XCTAssertEqual(PageTheme.allCases.map(\.colorScheme), [nil, .light, .light, .dark, .dark])
        XCTAssertEqual(PageTheme.allCases.map(\.tileStyle), [.normal, .normal, .sepia, .normal, .night])
    }
}
