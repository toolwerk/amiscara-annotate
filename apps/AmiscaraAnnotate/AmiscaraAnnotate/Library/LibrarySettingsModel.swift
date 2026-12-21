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

/// Text im Feld einer Bedeutung, bis er gesichert ist.
struct MeaningDraft: Equatable {
    var text: String
    /// Die Bedeutung, von der das Bearbeiten ausging.
    private var base: String

    init(_ meaning: String?) {
        text = meaning ?? ""
        base = text
    }

    /// Ob es etwas zu sichern gibt. Ohne Eingabe nie, auch wenn ein anderes Gerät die Bedeutung
    /// inzwischen geändert hat: Sonst schriebe das Verlassen des Felds die alte zurück.
    var isChanged: Bool { Self.clean(text) != Self.clean(base) }

    /// Übernimmt eine neue Bedeutung, außer es steht eine andere, ungesicherte Eingabe da.
    mutating func take(_ meaning: String?) {
        if !isChanged || Self.clean(text) == meaning { self = MeaningDraft(meaning) }
    }

    /// Beim Verlassen des Felds: der Text zum Sichern, wenn er von der gespeicherten Bedeutung
    /// abweicht. Sonst zeigt das Feld wieder die gespeicherte.
    mutating func finish(stored: String?) -> String? {
        if isChanged, Self.clean(text) != stored { return text }
        self = MeaningDraft(stored)
        return nil
    }

    /// Wie eine Bedeutung gespeichert wird: ohne Leerraum am Rand, höchstens 100 Unicode-Zeichen,
    /// gezählt wie im Kern; leer ist keine.
    static func clean(_ text: String) -> String? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : String(String.UnicodeScalarView(trimmed.unicodeScalars.prefix(100)))
    }
}

extension MarkupStore {
    /// Ändert die Bedeutung der Farbe `id` und gibt alle Farben danach zurück, nil ohne Änderung.
    /// Geht vom Stand von jetzt aus: Eine andere Ansicht oder ein anderes Gerät kann eine andere
    /// Farbe geändert haben. Lässt er sich nicht lesen, wird nichts geschrieben, die Vorgaben
    /// ersetzten sonst alle.
    func changeMeaning(_ meaning: String, of id: MarkupColor.ID) async throws(MarkupFailure) -> [MarkupColor]? {
        let new = MeaningDraft.clean(meaning)
        var current = try await storedColors()
        guard let index = current.firstIndex(where: { $0.id == id }), current[index].meaning != new else {
            return nil
        }
        current[index].meaning = new
        try await setColors(current)
        return current
    }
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
        do throws(MarkupFailure) {
            guard let current = try await store.changeMeaning(meaning, of: id) else { return }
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
