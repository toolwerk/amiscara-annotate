// Warteschlange der Kacheln eines Fensters: Sie fragt die Quellen nach Rang nach der
// nächsten gewünschten Kachel und gibt sie an den Kern, bis zu `maxInFlight` Aufträge mit
// niedrigem Vorrang (Vorlauf, Nachbarzeilen, Miniaturen) und dazu bis zu `maxInFlight`
// sichtbare mit höherem; sie bricht ab, was keine Quelle mehr will. Reihenfolge, Vorrang vor Index und Miniaturen und
// der Kachel-Cache liegen im Render-Worker des Kerns (#113, docs/app.md, Abschnitt
// „Warteschlange“). Ansicht (Rang 0) und Miniaturen der Seitenleiste (Rang 1) teilen sie.
// Während eines Strichs der Freihand pausiert sie und bricht alle Aufträge ab, damit
// keine Kachel das Zeichnen aufhält (docs/app.md, Abschnitt „Freihand“).
import CoreGraphics
import Synchronization
import os

/// Vorrang einer Kachel im Kern: was zu sehen ist (`visible`) vor Vorlauf, Nachbarzeilen und
/// Miniaturen (`thumbnail`).
enum TilePriority: Sendable, Equatable {
    case visible
    case thumbnail
}

/// Rendert Kacheln eines Dokuments; in der App `CoreDocument`, in den Tests eine Attrappe.
/// `DocumentOpener` liefert es.
protocol TileRenderer: AnyObject, Sendable {
    /// Größe jeder Seite in Punkten, Index ab 0.
    var pageSizes: [CGSize] { get }
    /// Rendert eine Kachel außerhalb des Main Actors, eingefärbt in `style`, mit Vorrang
    /// `priority`. `rect` in Pixeln der mit `scale` (Pixel je Punkt) skalierten Seite.
    /// Wird die Task abgebrochen, bricht der Kern die Kachel ab, solange sie noch wartet.
    func renderTile(page: Int, rect: TilePixelRect, scale: Double, style: TileStyle, priority: TilePriority)
        async throws(CoreError) -> CGImage
}

/// Eine Kachel oder Vorschau, die gerendert werden soll.
struct TileJob: Sendable {
    let document: any TileRenderer
    let spec: TileSpec
    let renderScale: CGFloat
    let generation: Int
    let style: TileStyle
    /// Vorschau der ganzen Seite statt einer Kachel. Ihre `generation` ist die der Quelle
    /// für Vorschauen; in der Kachelansicht ändert der Zoom sie nicht.
    let isPreview: Bool
}

/// Kennung eines Auftrags: dieselbe Kachel desselben Dokuments in Skala, Generation und
/// Stil. Die Warteschlange schließt laufende Aufträge so von `nextTileJob` aus.
struct TileJobID: Hashable, Sendable {
    let document: ObjectIdentifier
    let key: TileKey
    let renderScale: CGFloat
    let generation: Int
    let style: TileStyle
    let isPreview: Bool
}

extension TileJob {
    var id: TileJobID {
        TileJobID(
            document: ObjectIdentifier(document), key: spec.key, renderScale: renderScale,
            generation: generation, style: style, isPreview: isPreview)
    }
}

/// Liefert der Warteschlange die nächste Kachel und nimmt das Ergebnis an.
@MainActor
protocol TileJobSource: AnyObject {
    /// Erste noch gewünschte Vorschau oder Kachel ohne Bild, die nicht in `excluding`
    /// (laufende Aufträge) steht; nil wenn nichts zu tun ist.
    func nextTileJob(excluding: Set<TileJobID>) -> TileJob?
    /// Ob die Quelle das Ergebnis des Auftrags noch annähme; sonst bricht die
    /// Warteschlange ihn ab.
    func wants(_ job: TileJob) -> Bool
    /// Ob die Kachel oder Vorschau gerade zu sehen ist: Dann geht sie mit Vorrang
    /// `visible` an den Kern, sonst (Vorlauf, Nachbarzeilen) mit `thumbnail`.
    func isVisible(_ job: TileJob) -> Bool
    /// Ergebnis einer Kachel; die Quelle prüft Generation und Wunsch selbst.
    func deliver(_ result: Result<CGImage, CoreError>, for job: TileJob)
}

@MainActor
final class TileRenderQueue {
    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "tiles")

    /// Plätze für Aufträge je Warteschlange, siehe `maxInFlight`.
    static let defaultMaxInFlight = 4

    /// Eine Quelle mit Rang, schwach gehalten: eine freigegebene Quelle fällt heraus.
    private struct Entry {
        weak var source: (any TileJobSource)?
        let rank: Int
    }

    /// Ein Auftrag beim Kern; seine Task liegt in `tasks`.
    private struct Flight {
        let job: TileJob
        let entry: Entry
        let priority: TilePriority
    }

    /// Die Tasks der laufenden Aufträge, auch aus `deinit` abbrechbar: Wird die Warteschlange
    /// mit ihrer Hälfte freigegeben, bricht der Kern ab, was noch wartet.
    private final class Tasks: Sendable {
        private let tasks = Mutex<[Int: Task<Void, Never>]>([:])

        func insert(_ task: Task<Void, Never>, for number: Int) {
            tasks.withLock { $0[number] = task }
        }

        func take(_ number: Int) -> Task<Void, Never>? {
            tasks.withLock { $0.removeValue(forKey: number) }
        }

        func cancelAll() {
            let all = tasks.withLock { tasks in
                defer { tasks = [:] }
                return Array(tasks.values)
            }
            for task in all { task.cancel() }
        }
    }

    /// Höchstens so viele Aufträge zugleich insgesamt, solange einer mit niedrigem Vorrang
    /// beginnt; sichtbare zählen nur untereinander, bis zu so vielen dazu.
    let maxInFlight: Int
    /// Quellen nach Rang, bei gleichem Rang in der Reihenfolge der Anmeldung.
    private var sources: [Entry] = []
    /// Laufende Aufträge nach fortlaufender Nummer.
    private var flights: [Int: Flight] = [:]
    private let tasks = Tasks()
    private var nextFlight = 0
    /// Offene Pausen; jede endet mit einem `resume()`.
    private var pauses = 0
    /// Ein Auffüllen ist für die nächste Runde des Main Actors angesetzt.
    private var fillScheduled = false

    /// Ob gerade ein Auftrag läuft oder gleich beginnt.
    var isRunning: Bool { !flights.isEmpty || fillScheduled }
    /// Ob die Warteschlange pausiert.
    var isPaused: Bool { pauses > 0 }
    /// Zahl der laufenden Aufträge.
    var inFlight: Int { flights.count }

    init(maxInFlight: Int = TileRenderQueue.defaultMaxInFlight) {
        self.maxInFlight = max(1, maxInFlight)
    }

    deinit {
        tasks.cancelAll()
    }

    /// Meldet eine Quelle an. Die Warteschlange fragt Quellen mit kleinerem Rang zuerst:
    /// eine Quelle kommt erst dran, wenn alle davor nichts mehr wollen.
    func register(_ source: any TileJobSource, rank: Int) {
        sources.removeAll { $0.source == nil || $0.source === source }
        let position = sources.firstIndex { $0.rank > rank } ?? sources.endIndex
        sources.insert(Entry(source: source, rank: rank), at: position)
        // Aufträge einer freigegebenen Quelle brechen ab.
        kick()
    }

    /// Nächster Auftrag: die erste Quelle nach Rang, die einen hat, mit ihrem Eintrag;
    /// der hält die Quelle während des Renderns nur schwach.
    private func nextJob() -> (job: TileJob, entry: Entry)? {
        let running = Set(flights.values.map(\.job.id))
        for entry in sources {
            if let job = entry.source?.nextTileJob(excluding: running) { return (job, entry) }
        }
        return nil
    }

    /// Bricht sofort ab, was keine Quelle mehr will, und füllt in der nächsten Runde des
    /// Main Actors nach Rang auf, falls nicht pausiert: Mehrere Änderungen der Wünsche
    /// hintereinander zählen so zusammen. Jede Quelle ruft das nach einer Änderung auf.
    /// Ein Auftrag mit niedrigem Vorrang, dessen Kachel inzwischen zu sehen ist, wird
    /// ebenso abgebrochen und mit Vorrang `visible` neu angefragt: Der Kern kann den
    /// Vorrang eines wartenden Auftrags nicht heben. Rendert er sie schon, kommt sie danach
    /// aus seinem Cache.
    func kick() {
        for (number, flight) in flights {
            guard let source = flight.entry.source, source.wants(flight.job) else {
                cancel(number)
                continue
            }
            if flight.priority != .visible, priority(of: flight.job, entry: flight.entry) == .visible {
                cancel(number)
            }
        }
        guard pauses == 0, !fillScheduled else { return }
        fillScheduled = true
        Task { [weak self] in self?.fill() }
    }

    /// Bis zu `maxInFlight` Aufträge mit niedrigem Vorrang zugleich, solange nicht mehr
    /// insgesamt laufen; sichtbare Aufträge dürfen bis zu `maxInFlight` dazukommen, auch
    /// wenn alle Plätze mit niedrigem Vorrang belegt sind, und überholen diese im Kern.
    private func fill() {
        fillScheduled = false
        guard pauses == 0 else { return }
        while let next = nextJob() {
            let priority = priority(of: next.job, entry: next.entry)
            let visible = flights.values.filter { $0.priority == .visible }.count
            let room = priority == .visible ? visible < maxInFlight : flights.count < maxInFlight
            guard room else { return }
            start(next.job, entry: next.entry, priority: priority)
        }
    }

    /// Vorrang im Kern: `visible` nur für Sichtbares der Quelle mit Rang 0.
    private func priority(of job: TileJob, entry: Entry) -> TilePriority {
        entry.rank == 0 && (entry.source?.isVisible(job) ?? false) ? .visible : .thumbnail
    }

    /// Pausiert: Alle Aufträge werden abgebrochen, keiner beginnt bis `resume()`. Eine
    /// Kachel, die der Kern schon rendert, kommt danach aus seinem Cache.
    func pause() {
        pauses += 1
        for number in flights.keys { cancel(number) }
    }

    /// Beendet eine Pause; nach der letzten geht es weiter. Ohne Pause ohne Wirkung.
    func resume() {
        guard pauses > 0 else { return }
        pauses -= 1
        guard pauses == 0 else { return }
        kick()
    }

    private func start(_ job: TileJob, entry: Entry, priority: TilePriority) {
        let number = nextFlight
        nextFlight += 1
        let task = Task { [weak self] in
            let result: Result<CGImage, CoreError>
            do throws(CoreError) {
                result = .success(
                    try await job.document.renderTile(
                        page: job.spec.key.page, rect: job.spec.pixels,
                        scale: Double(job.renderScale), style: job.style, priority: priority))
            } catch {
                result = .failure(error)
            }
            self?.finish(number, result)
        }
        flights[number] = Flight(job: job, entry: entry, priority: priority)
        tasks.insert(task, for: number)
    }

    /// Ein abgebrochener Auftrag ist schon aus `flights` entfernt; sein Ergebnis fällt weg
    /// und zählt nicht als gescheitert.
    private func finish(_ number: Int, _ result: Result<CGImage, CoreError>) {
        guard let flight = flights.removeValue(forKey: number) else { return }
        _ = tasks.take(number)
        // Ergebnis an die Quelle des Auftrags, solange es sie noch gibt.
        flight.entry.source?.deliver(result, for: flight.job)
        kick()
    }

    private func cancel(_ number: Int) {
        flights.removeValue(forKey: number)
        tasks.take(number)?.cancel()
    }
}
