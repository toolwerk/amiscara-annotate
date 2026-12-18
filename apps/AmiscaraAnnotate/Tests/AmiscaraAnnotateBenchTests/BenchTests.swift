// Messläufe der Messfassung „Amiscara Annotate Bench“ auf dem Mac (#52, docs/messwerte.md).
// Laufen nur über scripts/bench.sh (Schema AmiscaraAnnotateBench), nicht in check.sh.
// Die Werte für Öffnen und Blättern stehen im Protokoll der App, scripts/bench.sh liest sie
// mit `log stream`; Kaltstart und Speicher misst XCTest.
// XCTest führt die Läufe nach dem Namen aus; die Nummern halten die Reihenfolge, damit der
// große Plan erst nach dem Öffnen auf 400 % steht (die Lesestelle merkt sich den Zoom).
import XCTest

@MainActor
final class BenchTests: XCTestCase {
    /// Bibliothek mit 500 PDFs aus scripts/bench.sh.
    private static var library: String? { ProcessInfo.processInfo.environment["AMISCARA_BENCH_LIBRARY"] }
    /// Ordner des Testkorpus (tests/corpus/pdf).
    private static var corpus: String? { ProcessInfo.processInfo.environment["AMISCARA_BENCH_CORPUS"] }

    /// Die Messfassung mit der Bibliothek aus scripts/bench.sh, ohne gespeicherte Fenster;
    /// ohne die Umgebung aus scripts/bench.sh wird der Lauf übersprungen.
    private func makeApp() throws -> XCUIApplication {
        continueAfterFailure = false
        guard let library = Self.library, Self.corpus != nil else {
            throw XCTSkip("Nur über scripts/bench.sh: AMISCARA_BENCH_LIBRARY und AMISCARA_BENCH_CORPUS fehlen.")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-benchLibrary", library, "-ApplePersistenceIgnoreState", "YES"]
        return app
    }

    private func file(_ path: String) -> URL {
        URL(fileURLWithPath: Self.corpus ?? "/").appending(path: path)
    }

    /// Öffnet `path` aus dem Korpus, wartet auf die Kachelansicht (das Fenster der
    /// Bibliothek gibt es schon vorher) und lässt sie rendern.
    private func open(_ path: String, in app: XCUIApplication, settle: TimeInterval = 3) {
        app.open(file(path))
        XCTAssertTrue(canvas(of: app).waitForExistence(timeout: 15), "\(path) nicht geöffnet")
        Thread.sleep(forTimeInterval: settle)
    }

    /// Die Kachelansicht, nicht Miniaturen oder Tableiste; die Kennung ist
    /// `DocumentCanvas.accessibilityID` in der App.
    private func canvas(of app: XCUIApplication) -> XCUIElement {
        app.scrollViews["document-canvas"].firstMatch
    }

    /// Schließt den Tab (⌘W): Die Ansicht geht und schreibt ihren Bericht zum Blättern.
    private func closeTab(_ app: XCUIApplication) {
        app.typeKey("w", modifierFlags: .command)
        Thread.sleep(forTimeInterval: 1)
    }

    /// Kaltstart bis die App antwortet, fünf Läufe; „Bibliothek sichtbar“ steht je Lauf im
    /// Protokoll.
    func test1ColdStart() throws {
        let app = try makeApp()
        // Einmal vorweg, damit die Bibliothek eingetragen ist.
        app.launch()
        app.terminate()
        let options = XCTMeasureOptions()
        options.iterationCount = 5
        measure(metrics: [XCTApplicationLaunchMetric(waitUntilResponsive: true)], options: options) {
            app.launch()
            Thread.sleep(forTimeInterval: 2)
            app.terminate()
        }
    }

    /// Öffnen bis erste Seite scharf: fünf Dokumente je dreimal; der Wert steht im Protokoll.
    func test2Open() throws {
        let app = try makeApp()
        app.launch()
        for path in [
            "iso32000.pdf", "scan_cu31924028972333.pdf", "usgs_sf_north.pdf", "columns/tracemonkey.pdf", "f1040.pdf",
        ] {
            for _ in 0..<3 {
                open(path, in: app)
                closeTab(app)
            }
        }
        app.terminate()
    }

    /// Blättern in einem langen Dokument in normalem Tempo; Bilder mit leerer Kachel stehen
    /// beim Schließen im Protokoll.
    func test3Scroll() throws {
        let app = try makeApp()
        app.launch()
        open("iso32000.pdf", in: app)
        let view = canvas(of: app)
        XCTAssertTrue(view.waitForExistence(timeout: 10))
        let options = XCTMeasureOptions()
        options.iterationCount = 5
        measure(metrics: [XCTOSSignpostMetric.scrollingAndDecelerationMetric], options: options) {
            for _ in 0..<20 { view.scroll(byDeltaX: 0, deltaY: -400) }
        }
        closeTab(app)
        app.terminate()
    }

    /// Speicher beim großen Plan: auf 400 % zoomen und darin scrollen. Endet ohne Schließen
    /// des Tabs, damit nur `test3Scroll` einen großen Bericht zum Blättern schreibt.
    func test4LargePlanMemory() throws {
        let app = try makeApp()
        app.launch()
        open("usgs_sf_north.pdf", in: app, settle: 5)
        let view = canvas(of: app)
        XCTAssertTrue(view.waitForExistence(timeout: 10))
        // Originalgröße (⌘0), dann fünf Stufen vergrößern (⌘+): 125, 150, 200, 300, 400 %.
        app.typeKey("0", modifierFlags: .command)
        for _ in 0..<5 { app.typeKey("+", modifierFlags: .command) }
        Thread.sleep(forTimeInterval: 3)
        let options = XCTMeasureOptions()
        options.iterationCount = 3
        measure(metrics: [XCTMemoryMetric(application: app)], options: options) {
            for _ in 0..<10 { view.scroll(byDeltaX: -300, deltaY: -300) }
            Thread.sleep(forTimeInterval: 2)
        }
        app.terminate()
    }
}
