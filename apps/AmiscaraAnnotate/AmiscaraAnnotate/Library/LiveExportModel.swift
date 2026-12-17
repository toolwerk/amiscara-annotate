// Live-Export einer Bibliothek (#43, docs/app.md, Abschnitt „Live-Export“): Die App schreibt
// die Markdown-Datei jedes annotierten Dokuments in einen Zielordner dieses Geräts nach,
// sobald sich etwas geändert hat, auch nach Änderungen anderer Geräte. Ersetzt wird nur der
// verwaltete Bereich (Datenkonzept 12); was dort steht, entscheidet der Kern.
import Foundation
import Observation
import OSLog

#if os(iOS)
import UIKit
#endif

/// Der Live-Export einer Bibliothek auf diesem Gerät, wie `exports.json` ihn hält.
struct LiveExportSettings: Equatable, Sendable {
    /// Bookmark des Zielordners.
    var bookmark: Data
    /// Pfad des Zielordners beim Wählen oder letzten Auflösen.
    var path: String
    /// Name der Vorlage, `LiveExportSettings.standard` für die eingebaute.
    var template: String
    var enabled: Bool
    /// Dateien im Ziel, die dieses Gerät bedient.
    var files: Int = 0

    /// Name der eingebauten Vorlage im Kern.
    static let standard = "Standard"

    /// Name des Zielordners für die Anzeige.
    var folderName: String { URL(fileURLWithPath: path).lastPathComponent }
}

/// Warum ein Dokument nicht geschrieben wurde.
enum LiveExportHintKind: Equatable, Sendable {
    /// Ein anderes Gerät bedient die Datei; seine Kennung.
    case otherDevice(String)
    /// Die Markierungen des Bereichs sind kaputt oder fehlen.
    case broken
    /// Das PDF oder die Datei liegt nicht auf dem Gerät.
    case notDownloaded
    /// Das PDF braucht ein Passwort.
    case protected
    case failed(String)
}

/// Ein Dokument, das ein Lauf nicht geschrieben hat.
struct LiveExportHint: Equatable, Sendable, Identifiable {
    /// Pfad des PDFs in der Bibliothek.
    let document: String
    /// Name der Datei im Ziel, wenn der Lauf so weit kam.
    let file: String?
    let kind: LiveExportHintKind

    var id: String { document }
}

/// Was ein Lauf getan hat.
struct LiveExportSummary: Equatable, Sendable {
    var written: [String] = []
    var unchanged = 0
    var problems: [LiveExportHint] = []
    /// Dateien im Ziel, die dieses Gerät bedient.
    var files = 0
}

/// Fehler des Live-Exports.
enum LiveExportIssue: Error, Equatable, Sendable {
    /// Die Vorlage hat einen Fehler; nichts wurde geschrieben.
    case template(TemplateIssue)
    /// `exports.json` stammt von einer neueren Version der App.
    case newer
    case failed(String)

    var message: String {
        switch self {
        case .template(let issue): issue.message
        case .newer:
            String(localized: "Die Einstellungen des Live-Exports stammen von einer neueren Version der App.")
        case .failed(let detail): String(localized: "Der Live-Export ist gescheitert: \(detail)")
        }
    }
}

/// Die Live-Exporte dieses Geräts (`exports.json`); in der App `CoreLiveExports`.
protocol LiveExportSettingsStore: AnyObject, Sendable {
    func settings(_ library: String) -> LiveExportSettings?
    func save(_ library: String, settings: LiveExportSettings) throws(LiveExportIssue)
}

/// Schreibt den Live-Export einer Bibliothek; in der App `CoreMarkupStore`. Läuft außerhalb
/// des Main Actors und greift selbst auf den Zielordner `target` zu.
protocol LiveExporter: AnyObject, Sendable {
    func liveExport(target: URL, library: String, template: String, today: String, force: Bool)
        async throws(LiveExportIssue) -> LiveExportSummary
}

/// Steuert den Live-Export aller Bibliotheken: wartet nach einem Auslöser, bis 2 s Ruhe ist,
/// und lässt je Bibliothek einen Lauf zugleich laufen; was währenddessen kommt, holt genau
/// ein Lauf nach.
@MainActor
@Observable
final class LiveExportModel {
    /// Stand des Live-Exports einer Bibliothek für das Sheet.
    struct Status: Equatable {
        /// Zuletzt geschriebene Datei und wann.
        var lastWritten: String?
        var lastWrittenAt: Date?
        var problems: [LiveExportHint] = []
        var running = false
        /// Meldung des letzten Laufs, der nicht lief oder scheiterte.
        var message: String?
    }

    private(set) var status: [String: Status] = [:]
    /// Zahl der Änderungen an den Einstellungen; das Sheet liest sie danach neu.
    private(set) var revision = 0

    @ObservationIgnored private let store: (any LiveExportSettingsStore)?
    @ObservationIgnored private let storeIssue: LiveExportIssue?
    @ObservationIgnored private let templates: any ExportTemplateStore
    @ObservationIgnored private let exporter: @MainActor (String) async -> (any LiveExporter)?
    @ObservationIgnored private let delay: Duration
    @ObservationIgnored private let today: () -> String
    /// Bookmark machen und auflösen; in der App `FolderBookmark`.
    @ObservationIgnored private let makeBookmark: (URL) throws(FolderBookmarkError) -> Data
    @ObservationIgnored private let resolveBookmark: (Data) throws(FolderBookmarkError) -> (url: URL, stale: Bool)
    /// Wartender Auslöser je Bibliothek und ob er alles schreiben soll.
    @ObservationIgnored private var waiting: [String: (task: Task<Void, Never>, force: Bool)] = [:]
    @ObservationIgnored private var running: Set<String> = []
    /// Was während eines Laufs kam, je Bibliothek, mit `force`.
    @ObservationIgnored private var queued: [String: Bool] = [:]

    private static let log = Logger(subsystem: "net.staude.amiscara.annotate", category: "live-export")

    /// `store` sind die Einstellungen oder warum sie sich nicht lesen lassen, `exporter`
    /// liefert den Schreiber einer Bibliothek (ihre Markierungen), `delay` die Ruhe nach dem
    /// letzten Auslöser.
    init(
        store: Result<any LiveExportSettingsStore, LiveExportIssue>, templates: any ExportTemplateStore,
        exporter: @escaping @MainActor (String) async -> (any LiveExporter)?, delay: Duration = .seconds(2),
        today: @escaping () -> String = LiveExportModel.localDay,
        makeBookmark: @escaping (URL) throws(FolderBookmarkError) -> Data = FolderBookmark.make,
        resolveBookmark: @escaping (Data) throws(FolderBookmarkError) -> (url: URL, stale: Bool) = FolderBookmark.resolve
    ) {
        self.makeBookmark = makeBookmark
        self.resolveBookmark = resolveBookmark
        switch store {
        case .success(let store):
            self.store = store
            storeIssue = nil
        case .failure(let issue):
            self.store = nil
            storeIssue = issue
        }
        self.templates = templates
        self.exporter = exporter
        self.delay = delay
        self.today = today
    }

    /// Heute in Ortszeit, `jjjj-mm-tt`.
    nonisolated static func localDay() -> String {
        let parts = Calendar.current.dateComponents([.year, .month, .day], from: Date())
        return String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
    }

    /// Meldung, wenn sich die Einstellungen nicht lesen lassen.
    var unavailable: String? { storeIssue?.message }

    func settings(_ library: String) -> LiveExportSettings? {
        store?.settings(library)
    }

    /// Die Vorlagen zur Auswahl: die eingebaute, dann die eigenen.
    var templateNames: [String] { (try? templates.list()) ?? [] }

    // MARK: Einstellen

    /// Wählt `folder` als Ziel der Bibliothek `library` und schaltet den Export ein.
    func choose(_ folder: URL, for library: String) {
        let bookmark: Data
        do throws(FolderBookmarkError) {
            bookmark = try makeBookmark(folder)
        } catch {
            report(library, message: String(localized: "Der Ordner lässt sich nicht merken: \(String(describing: error))"))
            return
        }
        var settings =
            store?.settings(library)
            ?? LiveExportSettings(bookmark: bookmark, path: folder.path, template: LiveExportSettings.standard, enabled: true)
        settings.bookmark = bookmark
        settings.path = folder.path
        settings.enabled = true
        if save(library, settings) { trigger(library, force: true, now: true) }
    }

    func setEnabled(_ enabled: Bool, for library: String) {
        guard var settings = store?.settings(library), settings.enabled != enabled else { return }
        settings.enabled = enabled
        if save(library, settings), enabled { trigger(library, force: true, now: true) }
    }

    func setTemplate(_ template: String, for library: String) {
        guard var settings = store?.settings(library), settings.template != template else { return }
        settings.template = template
        if save(library, settings), settings.enabled { trigger(library, now: true) }
    }

    private func save(_ library: String, _ settings: LiveExportSettings) -> Bool {
        guard let store else { return false }
        do throws(LiveExportIssue) {
            try store.save(library, settings: settings)
            revision += 1
            return true
        } catch {
            report(library, message: error.message)
            return false
        }
    }

    private func report(_ library: String, message: String?) {
        status[library, default: Status()].message = message
    }

    // MARK: Auslösen

    /// Etwas an den Markierungen der Bibliotheken `libraries` hat sich geändert: nach `delay`
    /// Ruhe läuft der Export jeder, die ihn eingeschaltet hat.
    func markupsChanged(in libraries: [String]) {
        for library in libraries { trigger(library) }
    }

    /// „Jetzt alle schreiben“: schreibt jedes Dokument erneut, sofort.
    func writeAll(_ library: String) {
        trigger(library, force: true, now: true)
    }

    /// Plant einen Lauf; `force` schreibt alles erneut, `now` wartet nicht auf Ruhe.
    func trigger(_ library: String, force: Bool = false, now: Bool = false) {
        guard store?.settings(library)?.enabled == true else { return }
        let force = force || (waiting[library]?.force ?? false)
        waiting[library]?.task.cancel()
        let delay = now ? Duration.zero : delay
        let task = Task { [weak self] in
            if delay > .zero { try? await Task.sleep(for: delay) }
            guard !Task.isCancelled, let self else { return }
            waiting[library] = nil
            start(library, force: force)
        }
        waiting[library] = (task, force)
    }

    private func start(_ library: String, force: Bool) {
        if running.contains(library) {
            queued[library] = (queued[library] ?? false) || force
            return
        }
        running.insert(library)
        status[library, default: Status()].running = true
        Task {
            await run(library, force: force)
            running.remove(library)
            status[library, default: Status()].running = false
            if let next = queued.removeValue(forKey: library) { start(library, force: next) }
        }
    }

    /// Ein Lauf: Ziel auflösen (ein veraltetes Bookmark neu sichern), Vorlage lesen, schreiben.
    private func run(_ library: String, force: Bool) async {
        guard var settings = store?.settings(library), settings.enabled else { return }
        let target: URL
        do throws(FolderBookmarkError) {
            let resolved = try resolveBookmark(settings.bookmark)
            target = resolved.url
            // Nur das Bookmark wird neu: Ein anderer Pfad finge im Kern ein neues Ziel an.
            if resolved.stale, let bookmark = try? makeBookmark(resolved.url) {
                settings.bookmark = bookmark
                _ = save(library, settings)
            }
        } catch {
            report(library, message: String(localized: "Der Zielordner ist nicht erreichbar. Wähle ihn neu."))
            return
        }
        let text: String
        if settings.template == LiveExportSettings.standard {
            text = templates.standardText
        } else {
            do throws(TemplateIssue) {
                text = try templates.text(settings.template)
            } catch {
                report(
                    library,
                    message: String(localized: "Die Vorlage „\(settings.template)“ fehlt. Wähle eine andere."))
                return
            }
        }
        guard let exporter = await exporter(library) else {
            // Noch ohne Begleitordner: nichts zu exportieren.
            report(library, message: nil)
            return
        }
        #if os(iOS)
        // Ein Lauf, der beim Wechsel in den Hintergrund läuft, darf zu Ende schreiben. Läuft
        // die Zeit ab, endet die Aufgabe trotzdem; jede Datei ist dann ganz oder gar nicht
        // geschrieben, weil der Kern sie über eine temporäre Datei ersetzt.
        let background = BackgroundTask(name: "live-export")
        defer { background.end() }
        #endif
        do throws(LiveExportIssue) {
            let result = try await exporter.liveExport(
                target: target, library: library, template: text, today: today(), force: force)
            var current = status[library, default: Status()]
            if let last = result.written.last {
                current.lastWritten = last
                current.lastWrittenAt = Date()
            }
            current.problems = result.problems
            current.message = nil
            status[library] = current
            if result.files != settings.files { revision += 1 }
            Self.log.info(
                "Live-Export \(library, privacy: .public): \(result.written.count) geschrieben, \(result.problems.count) Hinweise")
        } catch {
            report(library, message: error.message)
        }
    }
}

#if os(iOS)
/// Eine Aufgabe im Hintergrund, die genau einmal endet: am Ende des Laufs oder wenn das System
/// die Zeit für abgelaufen erklärt.
@MainActor
private final class BackgroundTask {
    private var id: UIBackgroundTaskIdentifier = .invalid

    init(name: String) {
        id = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            MainActor.assumeIsolated { self?.end() }
        }
    }

    func end() {
        guard id != .invalid else { return }
        UIApplication.shared.endBackgroundTask(id)
        id = .invalid
    }
}
#endif
