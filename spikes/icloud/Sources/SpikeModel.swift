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
    /// Läuft gerade ein Durchlauf des Kerns? Zählt die laufenden Aufrufe, damit der
    /// Rücklauf des ersten nicht aufräumt, während ein zweiter noch wartet.
    var busy: Bool { running > 0 }
    private var running = 0

    /// Kennung dieses Geräts, einmal angelegt und dann behalten.
    let device: String
    /// Name dieses Geräts für die Logzeile.
    let deviceName: String

    private var library: AnnotateLibrary?
    private var presenter: FolderPresenter?
    private var scoped: URL?
    /// Zählt die gewählten Ordner. Ein Ergebnis aus einer älteren Runde wird verworfen,
    /// sonst erschiene der Fehler des alten Ordners als Zustand des neuen.
    private var generation = 0
    /// Zeilen, die schon vor der Wahl des Ordners geschrieben wurden. Für sie gibt es
    /// keine Verzögerung: ihre Zeit liegt beliebig weit zurück und würde Median und
    /// Maximum der Messung verderben.
    private(set) var preexisting: Set<String> = []
    private var measured = false
    /// Zeitpunkt der Ordnerwahl. Alles, was davor geschrieben wurde, zählt als vorhanden,
    /// auch wenn es erst nach dem Nachladen einer ausgelagerten Logdatei auftaucht.
    private var chosenAt: Date?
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

    /// Pfad der eigenen Logdatei in der Bibliothek, relativ zu ihrer Wurzel.
    ///
    /// Der Ordner kommt aus dem Kern (`libraryLogFolder()`), damit hier nichts steht, was
    /// vom Datenkonzept abweichen könnte.
    var logPath: String { "\(libraryLogFolder())\(device)/spike.txt" }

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
        generation += 1
        chosenAt = Date()
        // Der Beobachter entsteht zuerst: Der Koordinator in ICloudFiles bekommt ihn, damit
        // die eigenen Schreibvorgänge nicht als fremde Änderung zurückkommen.
        let watcher = FolderPresenter(folder: url) { [weak self] in
            Task { @MainActor [weak self] in self?.refresh(reason: "Ordner geändert") }
        }
        presenter = watcher
        library = AnnotateLibrary(files: ICloudFiles(root: url, presenter: watcher))
        status = "Ordner \(url.lastPathComponent) gewählt."
        refresh(reason: "Ordner gewählt")
    }

    /// Gibt Beobachter und Zugriff wieder frei und wirft weg, was zum alten Ordner gehört.
    func release() {
        presenter?.stop()
        presenter = nil
        library = nil
        if let scoped {
            scoped.stopAccessingSecurityScopedResource()
            self.scoped = nil
        }
        folder = nil
        snapshot = nil
        delays = [:]
        preexisting = []
        measured = false
        chosenAt = nil
        generation += 1
    }

    /// Liest die Bibliothek neu ein.
    func refresh(reason: String) {
        run(reason: reason) { library in try library.refresh() }
    }

    /// Hängt eine Zeile an die eigene Logdatei an: Zeit, Gerätename, laufende Nummer.
    ///
    /// Scheitert nur das Neueinlesen danach, steht die Zeile trotzdem. Das muss die
    /// Oberfläche so sagen, sonst drückt man noch einmal und die Zeile steht doppelt.
    func appendLine() {
        guard let library else { return }
        let number = nextNumber()
        let text = "\(Self.stamp(Date()))\t\(deviceName)\t\(number)"
        let path = logPath
        let round = generation
        running += 1
        core.async { [weak self] in
            let result = Result { try library.appendLine(path: path, text: text) }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.running -= 1
                guard self.generation == round else { return }
                switch result {
                case .success(let appended):
                    if let snapshot = appended.snapshot {
                        self.take(snapshot, reason: "Zeile \(number) angehängt")
                    } else {
                        let reason = appended.refreshError ?? "unbekannter Grund"
                        self.status =
                            "Zeile \(number) angehängt, Neueinlesen fehlgeschlagen: \(reason)"
                    }
                case .failure(let error):
                    self.status = "Zeile \(number) nicht angehängt: \(error)"
                }
            }
        }
    }

    /// Stößt das Laden einer ausgelagerten Datei an.
    func download(path: String) {
        guard let library else { return }
        let round = generation
        running += 1
        core.async { [weak self] in
            var message: String
            do {
                try library.download(path: path)
                message = "Laden von \(path) angestoßen."
            } catch {
                message = "Laden von \(path) fehlgeschlagen: \(error)"
            }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.running -= 1
                guard self.generation == round else { return }
                self.status = message
                self.refresh(reason: message)
            }
        }
    }

    /// Führt einen Aufruf des Kerns auf der seriellen Queue aus und übernimmt das Abbild.
    private func run(
        reason: String, call: @escaping @Sendable (AnnotateLibrary) throws -> LibrarySnapshot
    ) {
        guard let library else { return }
        let round = generation
        running += 1
        core.async { [weak self] in
            let result = Result { try call(library) }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.running -= 1
                // Gehört das Ergebnis noch zum gewählten Ordner? Sonst verwerfen.
                guard self.generation == round else { return }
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
    ///
    /// Der erste Durchlauf nach der Wahl des Ordners misst nicht: Was dort schon lag, ist
    /// beliebig alt. Nur Zeilen, die danach erscheinen, ergeben einen Messwert.
    private func take(_ snapshot: LibrarySnapshot, reason: String) {
        let now = Date()
        var seen: Set<String> = []
        for log in snapshot.logs {
            for line in log.lines {
                seen.insert(line)
                guard delays[line] == nil, !preexisting.contains(line) else { continue }
                let written = Self.time(inLine: line)
                // Vorhanden ist, was im ersten Abbild stand oder vor der Wahl des Ordners
                // geschrieben wurde. Das zweite Kriterium greift für eine Logdatei, die
                // beim Wählen ausgelagert war und ihre alten Zeilen erst später liefert.
                var older = false
                if let written, let chosenAt { older = written < chosenAt }
                if !measured || older {
                    preexisting.insert(line)
                    continue
                }
                // Ohne lesbare Zeit gibt es weder Messwert noch Vermerk.
                guard let written else { continue }
                delays[line] = Int((now.timeIntervalSince(written) * 1000).rounded())
            }
        }
        measured = true
        // Zeilen, die aus dem Abbild gefallen sind, brauchen ihre Messung nicht mehr.
        delays = delays.filter { seen.contains($0.key) }
        preexisting = preexisting.filter { seen.contains($0) }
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
