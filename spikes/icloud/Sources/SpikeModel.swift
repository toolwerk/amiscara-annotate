// Zustand der Versuchs-App: gewählter Ordner, Abbild der Bibliothek aus dem Kern und
// die gemessene Verzögerung je Logzeile. Der Kern läuft auf einer eigenen seriellen
// Queue, die Oberfläche bleibt auf dem Hauptthread.
import Foundation
import Observation

#if canImport(UIKit)
    import UIKit
#endif

/// Kennungen und Zähler der App im Einstellungsspeicher.
private enum Keys {
    static let device = "geraeteKennung"
    static let counter = "zeilenZaehler"
}

@MainActor
@Observable
final class SpikeModel {
    /// Gewählter Ordner der Bibliothek, `nil` solange keiner gewählt ist.
    private(set) var folder: URL?
    /// Letztes Abbild der Bibliothek aus dem Kern.
    private(set) var snapshot: LibrarySnapshot?
    /// Was gerade passiert ist, eine Zeile für die Oberfläche.
    private(set) var status = "Noch kein Ordner gewählt."
    /// Verzögerung je Logzeile in Millisekunden: erste Anzeige minus Zeit in der Zeile.
    private(set) var delays: [String: Int] = [:]
    /// Läuft gerade ein Durchlauf des Kerns?
    private(set) var busy = false

    /// Kennung dieses Geräts, einmal angelegt und dann behalten.
    let device: String
    /// Name dieses Geräts für die Logzeile.
    let deviceName: String

    private var library: AnnotateLibrary?
    private var presenter: FolderPresenter?
    private var scoped: URL?
    /// Alle Zugriffe des Kerns laufen hier, einer nach dem anderen.
    private let core = DispatchQueue(label: "net.staude.amiscara.annotate.spike-icloud.core")

    init() {
        let defaults = UserDefaults.standard
        if let stored = defaults.string(forKey: Keys.device) {
            device = stored
        } else {
            let fresh = UUID().uuidString.lowercased()
            defaults.set(fresh, forKey: Keys.device)
            device = fresh
        }
        #if canImport(UIKit)
            deviceName = UIDevice.current.name
        #else
            deviceName = Host.current().localizedName ?? ProcessInfo.processInfo.hostName
        #endif
    }

    /// Pfad der eigenen Logdatei in der Bibliothek.
    var logPath: String { "log/\(device)/spike.txt" }

    /// Übernimmt den vom Nutzer gewählten Ordner als Bibliothek.
    ///
    /// Der Zugriff bleibt für die Laufzeit der App offen; ein Bookmark über den Start
    /// hinaus gehört nicht in den Spike.
    func use(folder url: URL) {
        release()
        guard url.startAccessingSecurityScopedResource() else {
            status = "Kein Zugriff auf \(url.lastPathComponent)."
            return
        }
        scoped = url
        folder = url
        let files = ICloudFiles(root: url)
        library = AnnotateLibrary(files: files)
        presenter = FolderPresenter(folder: url) { [weak self] in
            Task { @MainActor [weak self] in self?.refresh(reason: "Ordner geändert") }
        }
        status = "Ordner \(url.lastPathComponent) gewählt."
        refresh(reason: "Ordner gewählt")
    }

    /// Gibt Beobachter und Zugriff wieder frei.
    func release() {
        presenter?.stop()
        presenter = nil
        library = nil
        if let scoped {
            scoped.stopAccessingSecurityScopedResource()
            self.scoped = nil
        }
    }

    /// Liest die Bibliothek neu ein.
    func refresh(reason: String) {
        run(reason: reason) { library in try library.refresh() }
    }

    /// Hängt eine Zeile an die eigene Logdatei an: Zeit, Gerätename, laufende Nummer.
    func appendLine() {
        let number = nextNumber()
        let text = "\(Self.stamp(Date()))\t\(deviceName)\t\(number)"
        let path = logPath
        run(reason: "Zeile \(number) angehängt") { library in
            try library.appendLine(path: path, text: text)
        }
    }

    /// Stößt das Laden einer ausgelagerten Datei an.
    func download(path: String) {
        guard let library else { return }
        busy = true
        core.async { [weak self] in
            var message: String
            do {
                try library.download(path: path)
                message = "Laden von \(path) angestoßen."
            } catch {
                message = "Laden von \(path) fehlgeschlagen: \(error)"
            }
            Task { @MainActor [weak self] in
                self?.status = message
                self?.busy = false
                self?.refresh(reason: message)
            }
        }
    }

    /// Führt einen Aufruf des Kerns auf der seriellen Queue aus und übernimmt das Abbild.
    private func run(
        reason: String, call: @escaping @Sendable (AnnotateLibrary) throws -> LibrarySnapshot
    ) {
        guard let library else { return }
        busy = true
        core.async { [weak self] in
            let result = Result { try call(library) }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.busy = false
                switch result {
                case .success(let snapshot):
                    self.take(snapshot, reason: reason)
                case .failure(let error):
                    self.status = "\(reason): \(error)"
                }
            }
        }
    }

    /// Übernimmt ein Abbild und merkt für jede neue Zeile ihre Verzögerung.
    private func take(_ snapshot: LibrarySnapshot, reason: String) {
        let now = Date()
        var seen: Set<String> = []
        for log in snapshot.logs {
            for line in log.lines {
                seen.insert(line)
                guard delays[line] == nil else { continue }
                if let written = Self.time(inLine: line) {
                    delays[line] = Int((now.timeIntervalSince(written) * 1000).rounded())
                }
            }
        }
        // Zeilen, die aus dem Abbild gefallen sind, brauchen ihre Messung nicht mehr.
        delays = delays.filter { seen.contains($0.key) }
        self.snapshot = snapshot
        status = reason
    }

    private func nextNumber() -> Int {
        let defaults = UserDefaults.standard
        let next = defaults.integer(forKey: Keys.counter) + 1
        defaults.set(next, forKey: Keys.counter)
        return next
    }

    /// ISO 8601 mit Millisekunden, wie es in der Logzeile steht.
    private static let formatter: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()

    static func stamp(_ date: Date) -> String {
        formatter.string(from: date)
    }

    /// Zeit aus einer Logzeile, das erste Feld vor dem Tabulator.
    static func time(inLine line: String) -> Date? {
        guard let field = line.split(separator: "\t", maxSplits: 1).first else { return nil }
        return formatter.date(from: String(field))
    }
}
