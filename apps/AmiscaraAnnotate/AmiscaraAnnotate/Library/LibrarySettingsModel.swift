// Einstellungen einer Bibliothek, die in ihrem Begleitordner stehen und für alle Geräte gelten
// (#50, docs/app.md, Abschnitt „Einstellungen“): Farbbedeutung, Einbett-Gerät und Einbetten beim
// Schließen. Ohne Kern, die Tests geben eine Attrappe der Markierungen.
import Foundation
import Observation

/// Wer in die PDFs einer Bibliothek schreibt und wann.
struct LibraryEmbedding: Equatable, Sendable {
    /// Dieses Gerät ist das Einbett-Gerät.
    var thisDevice = false
    /// Die Bibliothek nennt ein Einbett-Gerät; ohne Vorgaben (noch unterwegs) keines.
    var hasEmbedDevice = false
    /// Das Einbett-Gerät bettet beim Schließen eines Dokuments ein (#49).
    var autoEmbed = false
}

/// Die Vorgaben zum Einbetten; in der App `CoreMarkupStore`, wie bei `PDFEmbedder`.
protocol LibraryEmbeddingStore: AnyObject, Sendable {
    func embedding() async throws(MarkupFailure) -> LibraryEmbedding
    func becomeEmbedDevice() async throws(MarkupFailure)
    func setAutoEmbed(_ on: Bool) async throws(MarkupFailure)
}

@MainActor
@Observable
final class LibrarySettingsModel {
    enum State: Equatable {
        case loading
        case ready
        /// Noch kein Begleitordner: Er entsteht mit der ersten Markierung.
        case noCompanion
        case failed(String)
    }

    private(set) var state = State.loading
    private(set) var colors = MarkupColor.defaults
    private(set) var embedding: LibraryEmbedding?
    /// Ein Umschalten beim Einbetten läuft.
    private(set) var busy = false
    /// Meldung zum letzten gescheiterten Schreiben.
    var message: String?

    @ObservationIgnored private let open: () async throws(MarkupFailure) -> (any MarkupStore)?
    @ObservationIgnored private let changed: () -> Void
    @ObservationIgnored private var store: (any MarkupStore)?
    /// Das zuletzt eingereihte Schreiben einer Bedeutung; das nächste wartet darauf, damit
    /// keins das andere überschreibt.
    @ObservationIgnored private var writing: Task<Void, Never>?

    /// `open` öffnet die Markierungen, ohne einen Begleitordner anzulegen; `changed` lässt offene
    /// Dokumente die Farben neu lesen.
    init(
        open: @escaping () async throws(MarkupFailure) -> (any MarkupStore)?, changed: @escaping () -> Void
    ) {
        self.open = open
        self.changed = changed
    }

    /// Liest die Einstellungen, auch erneut nach einem Abgleich.
    func load() async {
        do throws(MarkupFailure) {
            guard let store = try await open() else {
                store = nil
                embedding = nil
                state = .noCompanion
                return
            }
            self.store = store
            colors = await store.colors()
            embedding = try await (store as? any LibraryEmbeddingStore)?.embedding()
            state = .ready
        } catch {
            state = .failed(error.message)
        }
    }

    /// Ändert die Bedeutung der Farbe `id` für alle Geräte der Bibliothek; leer entfernt sie.
    /// Schreibt nur, wenn sie sich ändert, und nacheinander.
    func setMeaning(_ meaning: String, for id: MarkupColor.ID) {
        let previous = writing
        writing = Task {
            await previous?.value
            await write(meaning, for: id)
        }
    }

    /// Wartet auf das eingereihte Schreiben.
    func finishWriting() async {
        await writing?.value
    }

    private func write(_ meaning: String, for id: MarkupColor.ID) async {
        guard let store else { return }
        let trimmed = meaning.trimmingCharacters(in: .whitespacesAndNewlines)
        // Höchstens 100 Unicode-Zeichen, gezählt wie im Kern.
        let new = trimmed.isEmpty ? nil : String(String.UnicodeScalarView(trimmed.unicodeScalars.prefix(100)))
        // Der Stand von jetzt: Ein offenes Dokument kann eine andere Farbe geändert haben.
        var current = await store.colors()
        guard let index = current.firstIndex(where: { $0.id == id }), current[index].meaning != new else { return }
        current[index].meaning = new
        do throws(MarkupFailure) {
            try await store.setColors(current)
            colors = current
            changed()
        } catch {
            message = error.settingMessage
        }
    }

    /// Schaltet das Einbetten beim Schließen um; nur auf dem Einbett-Gerät.
    func setAutoEmbed(_ on: Bool) async {
        guard embedding?.thisDevice == true, embedding?.autoEmbed != on else { return }
        await switchEmbedding { store throws(MarkupFailure) in try await store.setAutoEmbed(on) }
    }

    /// Macht dieses Gerät zum Einbett-Gerät der Bibliothek.
    func becomeEmbedDevice() async {
        guard embedding?.thisDevice == false else { return }
        await switchEmbedding { store throws(MarkupFailure) in try await store.becomeEmbedDevice() }
    }

    private func switchEmbedding(
        _ write: (any LibraryEmbeddingStore) async throws(MarkupFailure) -> Void
    ) async {
        guard !busy, let store = store as? any LibraryEmbeddingStore else { return }
        busy = true
        defer { busy = false }
        do throws(MarkupFailure) {
            try await write(store)
            embedding = try await store.embedding()
        } catch {
            message = error.settingMessage
        }
    }
}
