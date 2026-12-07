// Rückgängig und Wiederholen der Markierungen im Verlauf des Fensters (docs/app.md,
// Abschnitt „Werkzeugleiste, Palette und Rückgängig“): jeder Schritt kommt vom Kern, der
// Verlauf ist der UndoManager des Fensters mit Menü Bearbeiten, ⌘Z und Drei-Finger-Geste.
import Foundation

/// Trägt Schritte in den UndoManager ein und wendet sie nacheinander an. Ziel jedes Eintrags
/// ist sein Schritt, den der Eintrag selbst hält: so gilt er auch nach dem Schließen einer
/// Hälfte, und ein veralteter Gegenschritt lässt sich gezielt wieder austragen.
@MainActor
final class MarkupUndo {
    /// Für die ganze App.
    static let shared = MarkupUndo()

    /// Meldung, wenn ein anderes Gerät den Schritt inzwischen geändert hat.
    static var outdatedMessage: String {
        String(localized: "Das hat ein anderes Gerät inzwischen geändert. Dieser Schritt lässt sich nicht widerrufen.")
    }

    /// Meldung, wenn es sich nur auf diesem Gerät geändert hat (ein anderes Fenster, ein
    /// Textfeld, das mit seinem Text wuchs, wo Widerrufen das Wachsen nicht heraushalten kann).
    static var changedHereMessage: String {
        String(localized: "Das hat sich inzwischen geändert. Dieser Schritt lässt sich nicht widerrufen.")
    }

    /// Was nach einem Schritt geschieht: `changed` nach dem Schreiben (alle Hälften zeigen
    /// neu), `message` bei einem veralteten oder gescheiterten Schritt.
    struct Report {
        let changed: @MainActor () -> Void
        let message: @MainActor (String) -> Void
    }

    /// Ein Schritt, der vielleicht noch auf sein Schreiben wartet; nil, wenn er veraltet
    /// oder gescheitert ist.
    @MainActor
    private final class Pending {
        private(set) var step: (any MarkupUndoStep)?
        /// Ob feststeht, was der Schritt ist.
        private(set) var settled = false
        fileprivate var task: Task<Void, Never>?

        init(step: (any MarkupUndoStep)? = nil, settled: Bool = false) {
            self.step = step
            self.settled = settled
        }

        func settle(_ step: (any MarkupUndoStep)?) {
            self.step = step
            settled = true
        }

        func wait() async -> (any MarkupUndoStep)? {
            await task?.value
            return step
        }
    }

    /// Das letzte Anwenden; das nächste wartet darauf.
    private var queue: Task<Void, Never>?

    /// Einträge sind wieder aus dem Verlauf (Objekt: der UndoManager): ein wartender
    /// Gegenschritt oder das Tippen eines Felds, das weggeht (`ReportsRemovedTyping`); die
    /// Knöpfe Widerrufen und Wiederholen prüfen sich neu, weil das System dazu nichts meldet.
    static let historyChanged = Notification.Name("net.staude.amiscara.annotate.markupHistoryChanged")

    /// Trägt `step` unter `name` ein, nachdem die Änderung geschrieben ist.
    func register(
        _ step: any MarkupUndoStep, name: String, store: any MarkupStore, manager: UndoManager, report: Report
    ) {
        schedule(Pending(step: step, settled: true), name: name, store: store, manager: manager, report: report)
    }

    /// Wartet, bis alle angestoßenen Schritte angewandt sind (für die Tests).
    func settle() async {
        await queue?.value
    }

    /// Trägt einen Schritt ein. Im Handler steht der Gegenschritt sofort als wartender
    /// Eintrag, sonst leerte das System Wiederholen; ein Eintrag, dessen Schritt veraltet war,
    /// tut nichts und trägt nichts mehr ein.
    private func schedule(
        _ pending: Pending, name: String, store: any MarkupStore, manager: UndoManager, report: Report
    ) {
        // Ohne Gruppen nach Ereignis (in den Tests) braucht jeder Eintrag eine eigene Gruppe.
        let group = !manager.groupsByEvent && manager.groupingLevel == 0
        if group { manager.beginUndoGrouping() }
        manager.registerUndo(withTarget: pending) { [self] _ in
            MainActor.assumeIsolated {
                if pending.settled, pending.step == nil { return }
                let next = run(pending, store: store, manager: manager, report: report)
                schedule(next, name: name, store: store, manager: manager, report: report)
            }
        }
        manager.setActionName(name)
        if group { manager.endUndoGrouping() }
    }

    /// Wendet den Schritt an, sobald er da ist und alle davor angewandt sind; der Gegenschritt
    /// steht danach im Ergebnis. Ist der Schritt veraltet oder gescheitert, geht der schon
    /// eingetragene Gegenschritt wieder aus dem Verlauf.
    private func run(_ pending: Pending, store: any MarkupStore, manager: UndoManager, report: Report) -> Pending {
        let previous = queue
        let next = Pending()
        let task = Task { @MainActor in
            await previous?.value
            var redo: (any MarkupUndoStep)?
            if let step = await pending.wait() {
                do throws(MarkupFailure) {
                    switch try await store.apply(step) {
                    case .done(let step):
                        redo = step
                        report.changed()
                    case .outdated(let here):
                        report.message(here ? Self.changedHereMessage : Self.outdatedMessage)
                    }
                } catch {
                    report.message(error.message)
                }
            }
            next.settle(redo)
            if redo == nil {
                manager.removeAllActions(withTarget: next)
                NotificationCenter.default.post(name: Self.historyChanged, object: manager)
            }
        }
        next.task = task
        queue = task
        return next
    }
}
