// Widerrufen und Wiederholen für Werkzeugleiste (Mac) und Palette (iPad), docs/app.md,
// Abschnitt „Werkzeugleiste, Palette und Rückgängig“.
import Combine
import SwiftUI

/// Widerrufen oder Wiederholen im Verlauf des Fensters, aus, wenn es nichts gibt.
struct UndoButton: View {
    let redo: Bool
    var showsTitle = false
    @Environment(\.undoManager) private var undoManager
    @State private var possible = false

    /// Meldungen, nach denen sich der Knopf neu prüft: Eine neue Gruppe meldet ihr Schließen,
    /// Widerrufen und Wiederholen melden sich selbst, einen wieder ausgetragenen Gegenschritt
    /// meldet `MarkupUndo`, das ausgetragene Tippen eines Felds `ReportsRemovedTyping`. Nie `NSUndoManagerCheckpoint`: Die sendet der UndoManager auch,
    /// wenn man ihn nach `canRedo` fragt, und so fragte der Knopf ohne Ende neu (#200).
    static let refreshNotifications: [Notification.Name] = [
        .NSUndoManagerDidCloseUndoGroup,
        .NSUndoManagerDidUndoChange,
        .NSUndoManagerDidRedoChange,
        MarkupUndo.historyChanged,
    ]

    var body: some View {
        let title = redo ? String(localized: "Wiederholen") : String(localized: "Widerrufen")
        Button {
            if redo { undoManager?.redo() } else { undoManager?.undo() }
            update()
        } label: {
            if showsTitle {
                Label(title, systemImage: redo ? "arrow.uturn.forward" : "arrow.uturn.backward")
            } else {
                Label(title, systemImage: redo ? "arrow.uturn.forward" : "arrow.uturn.backward").labelStyle(.iconOnly)
            }
        }
        .help(redo ? String(localized: "Wiederholen (⇧⌘Z)") : String(localized: "Widerrufen (⌘Z)"))
        .disabled(!possible)
        .onAppear(perform: update)
        .onChange(of: undoManager) { update() }
        .onReceive(Self.refreshes) { _ in update() }
    }

    private static var refreshes: Publishers.MergeMany<NotificationCenter.Publisher> {
        Publishers.MergeMany(refreshNotifications.map { NotificationCenter.default.publisher(for: $0) })
    }

    private func update() {
        possible = (redo ? undoManager?.canRedo : undoManager?.canUndo) ?? false
    }
}

/// Für ein Feld zum Tippen, dessen Widerrufen das System im Verlauf des Fensters führt: Geht
/// das Feld weg („Fertig“, Schließen), trägt das System seine Einträge ohne Meldung aus, schon
/// bevor `onDisappear` kommt. Dort meldet es `MarkupUndo.historyChanged`, damit die Knöpfe sich
/// neu prüfen (#206).
struct ReportsRemovedTyping: ViewModifier {
    @Environment(\.undoManager) private var undoManager

    func body(content: Content) -> some View {
        content.onDisappear {
            NotificationCenter.default.post(name: MarkupUndo.historyChanged, object: undoManager)
        }
    }
}

extension View {
    /// Siehe `ReportsRemovedTyping`.
    func reportsRemovedTyping() -> some View {
        modifier(ReportsRemovedTyping())
    }
}
