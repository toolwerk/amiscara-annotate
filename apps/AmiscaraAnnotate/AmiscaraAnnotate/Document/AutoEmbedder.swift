// Einbetten beim Schließen (#49, docs/app.md, Abschnitt „Einbetten“): Schließt das letzte Mal
// jemand ein Dokument der Bibliothek, schreibt der Kern dessen Markierungen ins Original, wenn
// die Bibliothek es verlangt und dieses Gerät ihr Einbett-Gerät ist. Ob es so ist, entscheidet
// der Kern; Fehler stehen im Fehlerprotokoll, nie als Meldung.
import Foundation
import OSLog

#if os(iOS)
import UIKit
#endif

/// Was es zum Einbetten einer geschlossenen Datei braucht, unabhängig von ihrer Hälfte.
struct AutoEmbedJob {
    let embedder: any PDFEmbedder
    let ref: any MarkupDocumentRef
    let document: any OpenedDocument
    /// Was von Notizen, Textfeldern und Freihand noch geschrieben wird; der Lauf wartet auf sie.
    var pending: [Task<Void, Never>] = []
}

/// Die laufenden Einbettungen geschlossener Dokumente, eine je Datei, und das Schreiben ins Log,
/// auf das das Beenden wartet.
@MainActor
final class AutoEmbedder {
    /// Der Einbetter der App; Tests nehmen einen eigenen.
    static let shared = AutoEmbedder()

    /// Die App wird beendet: Jede Hälfte reicht ihr offenes Dokument ein, ohne es zu schließen.
    static let appWillQuit = Notification.Name("net.staude.amiscara.annotate.appWillQuit")

    /// So lange wartet das Beenden höchstens. Ein Abbruch lässt das alte Original, weil der
    /// Kern die Datei als Ganzes ersetzt.
    static let quitTimeout: Duration = .seconds(20)

    private static let log = Logger(subsystem: "net.staude.amiscara.annotate", category: "embedding")

    private var running: Set<String> = []
    /// Je Lauf, worauf er noch wartet, bevor er einbettet.
    private var pending: [String: [Task<Void, Never>]] = [:]
    /// Wie viele Aufrufe von `hold` noch auf ihr Schreiben warten; eine Hälfte kann es mehrmals sein.
    private var writing = 0
    private var finished = false

    var isRunning: Bool { !running.isEmpty || writing > 0 }

    /// Hält das Beenden, bis `writes` im Log stehen, auch wenn es danach nichts einzubetten gibt
    /// (Einzeldatei, noch kein Dokument, eine andere Hälfte zeigt die Datei; #328).
    func hold(_ writes: [Task<Void, Never>]) {
        guard !writes.isEmpty else { return }
        writing += 1
        #if os(iOS)
        // Darf nach einem Wechsel in den Hintergrund zu Ende schreiben.
        let background = BackgroundTask(name: "markups")
        #endif
        Task {
            for write in writes { await write.value }
            writing -= 1
            #if os(iOS)
            background.end()
            #endif
        }
    }

    /// Bettet `job` in die Datei `path` ein. Läuft für sie schon einer, entfällt dieser: Der
    /// laufende wartet dann auch auf dessen Schreiben, wenn er noch nicht einbettet (beim
    /// Beenden reichen mehrere Hälften dieselbe Datei ein); sonst kommt es mit dem nächsten
    /// Schließen ins PDF.
    func submit(_ job: AutoEmbedJob, path: String) {
        guard !finished else { return }
        guard running.insert(path).inserted else {
            pending[path]?.append(contentsOf: job.pending)
            return
        }
        pending[path] = job.pending
        #if os(iOS)
        // Darf nach einem Wechsel in den Hintergrund zu Ende schreiben.
        let background = BackgroundTask(name: "embedding")
        #endif
        Task {
            while let write = pending[path]?.first {
                pending[path]?.removeFirst()
                await write.value
            }
            pending[path] = nil
            let rewritten = await job.embedder.autoEmbed(of: job.ref, in: job.document)
            running.remove(path)
            #if os(iOS)
            background.end()
            #endif
            guard rewritten else { return }
            Self.log.info("Beim Schließen eingebettet: \(path, privacy: .private)")
            // Inzwischen wieder offen: Die Hälfte lädt die neue Fassung.
            NotificationCenter.default.post(name: DocumentModel.fileRewritten, object: path)
        }
    }

    /// Wartet auf die Läufe und das Schreiben ins Log (`hold`), höchstens `timeout`; danach beginnt keiner mehr, etwa wenn beim
    /// Beenden noch die Fenster schließen.
    func finishAll(timeout: Duration) async {
        let deadline = ContinuousClock.now + timeout
        while isRunning, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
        if isRunning { Self.log.notice("Beenden wartet nicht länger auf Schreiben und Einbetten") }
        finished = true
    }
}

#if os(iOS)
/// Eine Aufgabe im Hintergrund, die genau einmal endet: am Ende des Laufs oder wenn das System
/// die Zeit für abgelaufen erklärt.
@MainActor
final class BackgroundTask {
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
