import Foundation
import XCTest

/// Steuerung des Live-Exports mit Attrappen für Einstellungen, Vorlagen und Schreiber (#43,
/// docs/app.md, Abschnitt „Live-Export“). Was in die Dateien kommt, prüfen die Tests von
/// `annotate-export` und `annotate-core`.
@MainActor
final class LiveExportModelTests: XCTestCase {
    private final class FakeSettings: LiveExportSettingsStore, @unchecked Sendable {
        var stored: [String: LiveExportSettings] = [:]

        func settings(_ library: String) -> LiveExportSettings? { stored[library] }

        func save(_ library: String, settings: LiveExportSettings) throws(LiveExportIssue) {
            stored[library] = settings
        }
    }

    private final class FakeTemplates: ExportTemplateStore {
        let standardText = "STANDARD"
        let placeholders: [String] = []
        func check(_ text: String) -> TemplateIssue? { nil }
        func list() throws(TemplateIssue) -> [String] { ["Eigene"] }
        func text(_ name: String) throws(TemplateIssue) -> String {
            guard name == "Eigene" else { throw .failed("fehlt") }
            return "EIGENE"
        }
        func save(_ name: String, text: String) throws(TemplateIssue) {}
        func rename(_ old: String, to new: String) throws(TemplateIssue) {}
        func delete(_ name: String) throws(TemplateIssue) {}
    }

    /// Merkt sich jeden Lauf: Vorlage und `force`. Solange `holding` gilt, endet ein Lauf nicht.
    private final class FakeExporter: LiveExporter, @unchecked Sendable {
        private let lock = NSLock()
        private var _runs: [(template: String, force: Bool)] = []
        private var _holding = false
        var runs: [(template: String, force: Bool)] { lock.withLock { _runs } }
        var holding: Bool {
            get { lock.withLock { _holding } }
            set { lock.withLock { _holding = newValue } }
        }
        var summary = LiveExportSummary(written: ["Skript.md"], files: 1)

        func liveExport(target: URL, library: String, template: String, today: String, force: Bool)
            async throws(LiveExportIssue) -> LiveExportSummary
        {
            lock.withLock { _runs.append((template, force)) }
            while holding { try? await Task.sleep(for: .milliseconds(10)) }
            return summary
        }
    }

    private var settings: FakeSettings!
    private var exporter: FakeExporter!
    private var model: LiveExportModel!
    private let folder = URL(fileURLWithPath: "/Vault/Literatur")

    override func setUp() async throws {
        settings = FakeSettings()
        exporter = FakeExporter()
        let exporter = exporter!
        model = LiveExportModel(
            store: .success(settings), templates: FakeTemplates(), exporter: { _ in exporter },
            delay: .milliseconds(100), today: { "2026-12-16" },
            makeBookmark: { url throws(FolderBookmarkError) in Data(url.path.utf8) },
            resolveBookmark: { data throws(FolderBookmarkError) in
                (URL(fileURLWithPath: String(decoding: data, as: UTF8.self)), false)
            })
    }

    /// Wartet, bis `condition` gilt, höchstens 2 s.
    private func wait(until condition: () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(2)
        while !condition() {
            guard ContinuousClock.now < deadline else { return XCTFail("Zeit abgelaufen") }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    func testChoosingAFolderSwitchesOnAndWritesEverything() async throws {
        model.choose(folder, for: "lib")
        XCTAssertEqual(settings.stored["lib"]?.enabled, true)
        XCTAssertEqual(settings.stored["lib"]?.path, "/Vault/Literatur")
        XCTAssertEqual(settings.stored["lib"]?.template, LiveExportSettings.standard)
        try await wait { model.status["lib"]?.lastWritten != nil && model.status["lib"]?.running == false }
        XCTAssertEqual(exporter.runs.map(\.force), [true])
        XCTAssertEqual(exporter.runs.map(\.template), ["STANDARD"])
        XCTAssertEqual(model.status["lib"]?.lastWritten, "Skript.md")
    }

    func testChangesWaitForQuietAndRunOnce() async throws {
        settings.stored["lib"] = LiveExportSettings(
            bookmark: Data(folder.path.utf8), path: folder.path, template: "Eigene", enabled: true)
        for _ in 0..<5 {
            model.markupsChanged(in: ["lib", "andere"])
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertTrue(exporter.runs.isEmpty, "erst nach der Ruhe")
        try await wait { exporter.runs.count == 1 }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(exporter.runs.count, 1)
        XCTAssertEqual(exporter.runs.first?.template, "EIGENE")
        XCTAssertEqual(exporter.runs.first?.force, false)
    }

    func testWriteAllForcesAndSwitchedOffDoesNothing() async throws {
        settings.stored["lib"] = LiveExportSettings(
            bookmark: Data(folder.path.utf8), path: folder.path, template: LiveExportSettings.standard,
            enabled: false)
        model.markupsChanged(in: ["lib"])
        model.writeAll("lib")
        try await Task.sleep(for: .milliseconds(250))
        XCTAssertTrue(exporter.runs.isEmpty)

        model.setEnabled(true, for: "lib")
        try await wait { exporter.runs.count == 1 }
        model.writeAll("lib")
        try await wait { exporter.runs.count == 2 }
        XCTAssertEqual(exporter.runs.map(\.force), [true, true])
    }

    func testOneRunAtATimeAndOneMoreAfterIt() async throws {
        settings.stored["lib"] = LiveExportSettings(
            bookmark: Data(folder.path.utf8), path: folder.path, template: "Eigene", enabled: true)
        exporter.holding = true
        model.writeAll("lib")
        try await wait { exporter.runs.count == 1 }
        // Während des Laufs: kein zweiter daneben, aber einer danach, auch für mehrere Anlässe.
        model.writeAll("lib")
        model.markupsChanged(in: ["lib"])
        try await Task.sleep(for: .milliseconds(250))
        XCTAssertEqual(exporter.runs.count, 1)
        exporter.holding = false
        try await wait { exporter.runs.count == 2 }
        try await Task.sleep(for: .milliseconds(250))
        XCTAssertEqual(exporter.runs.map(\.force), [true, true])
        XCTAssertEqual(model.status["lib"]?.running, false)
    }

    func testAMissingTemplateStopsTheRunWithAMessage() async throws {
        settings.stored["lib"] = LiveExportSettings(
            bookmark: Data(folder.path.utf8), path: folder.path, template: "Weg", enabled: true)
        model.writeAll("lib")
        try await wait { model.status["lib"]?.message != nil }
        XCTAssertTrue(exporter.runs.isEmpty)
        XCTAssertTrue(model.status["lib"]?.message?.contains("Weg") == true)
    }
}
