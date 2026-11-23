// Suche in der Bibliothek ohne den Kern: Suchtext, Umfang, Ergebnis nach Dokumenten,
// aufgeklappte Dokumente und der gewählte Treffer (docs/app.md, Abschnitt „Suche“).
import Foundation
import Observation

/// Woher die Suche Bibliotheken, Indexe und Einträge nimmt; in der App `LibraryModel`, in
/// den Tests eine Attrappe.
@MainActor
protocol LibrarySearchSource: AnyObject {
    /// Kennungen aller Bibliotheken, in der Reihenfolge der Seitenleiste.
    var libraryIDs: [String] { get }
    func searchIndex(_ id: String) -> (any LibrarySearchIndex)?
    /// Eintrag des Dokuments, nil, wenn die Bibliothek es nicht (mehr) kennt.
    func item(library: String, path: String) -> CatalogItem?
    /// Ob in einer der Bibliotheken noch Dateien aus iCloud kommen oder sie noch eingelesen
    /// wird.
    func isLoading(_ libraries: [String]) -> Bool
}

extension LibraryModel: LibrarySearchSource {
    var libraryIDs: [String] { libraries.map(\.id) }

    /// Dateien kommen aus iCloud, oder die Bibliothek wird noch eingelesen: Dann hat ihr
    /// Index die Dateien noch nicht und meldet trotzdem, dass er nicht liest.
    func isLoading(_ libraries: [String]) -> Bool {
        libraries.contains { pending[$0] != nil || entry($0)?.status == .loading }
    }
}

@MainActor
@Observable
final class LibrarySearchModel {
    /// Wo gesucht wird.
    enum Scope: Hashable {
        /// Die gewählte Bibliothek; bei „Zuletzt“ und „Favoriten“ alle.
        case selection
        case all
    }

    /// Die Treffer eines Dokuments in einer Bibliothek.
    struct Group: Identifiable, Equatable {
        let library: String
        let hits: SearchDocumentHits
        /// Name des Dokuments ohne `.pdf`.
        let name: String

        var id: String { "\(library)/\(hits.path)" }
    }

    /// Gewählter Treffer: Seite eines Dokuments.
    struct Choice: Equatable {
        let group: String
        let page: Int
    }

    /// Ergebnis über alle durchsuchten Bibliotheken.
    struct Outcome: Equatable {
        let groups: [Group]
        let documentCount: Int
        let pageCount: Int
        let notSearched: Int
        /// Ein Index liest noch; die Suche läuft dann alle zwei Sekunden neu.
        let busy: Bool
        /// Gelesene PDFs in allen durchsuchten Bibliotheken.
        let indexed: Int
    }

    /// Dokumente je Schritt, für die erste Seite und „weitere Dokumente“.
    static let pageSize = 50
    /// Pause nach der letzten Eingabe, bevor gesucht wird.
    static let delay: Duration = .milliseconds(250)
    /// Abstand der Suche, solange ein Index liest.
    static let refreshInterval: Duration = .seconds(2)

    var text = "" {
        didSet { if text != oldValue { restart(delay: Self.delay) } }
    }
    var scope: Scope = .selection {
        didSet { if scope != oldValue { restart(delay: .zero) } }
    }
    /// Auswahl der Seitenleiste; ein Ordner schränkt die Suche nicht ein.
    var selection: LibrarySelection? {
        didSet { if selection.map(Self.library) != oldValue.map(Self.library) { restart(delay: .zero) } }
    }
    private(set) var outcome: Outcome?
    /// Alle Seiten mit Treffer der aufgeklappten Dokumente.
    private(set) var expanded: [String: [SearchPageHit]] = [:]
    var choice: Choice?
    private(set) var error: String?
    /// Zahl der Dokumente, die die Suche zeigt.
    private(set) var limit = LibrarySearchModel.pageSize

    @ObservationIgnored private let source: any LibrarySearchSource
    @ObservationIgnored private var generation = 0
    /// Zählt neue Suchtexte, Umfänge und Bibliotheken; ein Aufklappen davor gilt nicht mehr.
    @ObservationIgnored private var resets = 0
    @ObservationIgnored private var task: Task<Void, Never>?

    init(source: any LibrarySearchSource) {
        self.source = source
    }

    /// Suchtext ohne Leerraum am Rand.
    var query: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// Ob die Ansicht die Suche statt der Dokumente zeigt.
    var isActive: Bool { !query.isEmpty }

    /// Ob es den Schalter für den Umfang gibt: ab zwei Bibliotheken.
    var canWiden: Bool { source.libraryIDs.count >= 2 }

    /// Ob die Auswahl die Suche auf eine Bibliothek beschränken kann.
    var selectionIsLibrary: Bool { selection.flatMap(Self.library) != nil }

    /// Die Bibliotheken, in denen gesucht wird (Entscheidung 1 in #127).
    var searchedLibraries: [String] {
        let all = source.libraryIDs
        guard scope == .selection, let id = selection.flatMap(Self.library) else { return all }
        return all.contains(id) ? [id] : []
    }

    private static func library(_ selection: LibrarySelection) -> String? {
        switch selection {
        case .library(let id), .folder(let id, _): id
        case .recent, .favorites: nil
        }
    }

    /// Die angezeigten Seiten eines Dokuments: alle, wenn es aufgeklappt ist.
    func pages(of group: Group) -> [SearchPageHit] {
        expanded[group.id] ?? group.hits.pages
    }

    /// Der gewählte Treffer mit seinem Dokument.
    var chosen: (group: Group, hit: SearchPageHit)? {
        guard let choice, let group = outcome?.groups.first(where: { $0.id == choice.group }),
            let hit = pages(of: group).first(where: { $0.page == choice.page })
        else { return nil }
        return (group, hit)
    }

    func choose(_ group: Group, _ hit: SearchPageHit) {
        choice = Choice(group: group.id, page: hit.page)
    }

    /// Eintrag des Dokuments einer Gruppe.
    func item(of group: Group) -> CatalogItem? {
        source.item(library: group.library, path: group.hits.path)
    }

    /// Sucht sofort neu, etwa nachdem das Laden aus iCloud angestoßen ist; solange Dateien
    /// kommen oder ein Index liest, folgen weitere Suchen.
    func refresh() {
        search(delay: .zero)
    }

    /// Zeigt 50 Dokumente mehr.
    func showMoreDocuments() {
        limit += Self.pageSize
        search(delay: .zero)
    }

    /// Zeigt alle Seiten mit Treffer eines Dokuments.
    func expand(_ group: Group) {
        guard expanded[group.id] == nil, let index = source.searchIndex(group.library) else { return }
        let query = query
        let resets = resets
        let path = group.hits.path
        Task { [weak self] in
            let result = await Task.detached(priority: .userInitiated) {
                () -> Result<[SearchPageHit], CoreError> in
                do throws(CoreError) {
                    return .success(try index.searchDocument(query, path: path))
                } catch {
                    return .failure(error)
                }
            }.value
            // Ein Neulauf der Suche dazwischen verwirft das Aufklappen nicht, ein neuer Text schon.
            guard let self, resets == self.resets else { return }
            switch result {
            case .success(let pages): expanded[group.id] = pages
            case .failure(let error): self.error = Self.message(error)
            }
        }
    }

    /// Neuer Text, Umfang oder Bibliothek: wieder 50 Dokumente, nichts aufgeklappt.
    private func restart(delay: Duration) {
        resets += 1
        limit = Self.pageSize
        expanded = [:]
        search(delay: delay)
    }

    /// Sucht nach `delay` außerhalb des Main Actors; ein älteres Ergebnis gilt dann nicht mehr.
    private func search(delay: Duration) {
        generation += 1
        task?.cancel()
        task = nil
        let query = query
        guard !query.isEmpty else {
            outcome = nil
            error = nil
            choice = nil
            return
        }
        let generation = generation
        let libraries = searchedLibraries
        let targets = libraries.compactMap { id in source.searchIndex(id).map { (id, $0) } }
        let open = expanded.keys.compactMap { key in
            outcome?.groups.first { $0.id == key }.map { ($0.id, $0.library, $0.hits.path) }
        }
        let limit = limit
        // Vor dem Lauf gelesen: Endet das Laden während des Laufs, liest der Index die
        // Dateien danach, und die nächste Suche muss trotzdem kommen.
        let loading = source.isLoading(libraries)
        task = Task { [weak self] in
            if delay > .zero {
                try? await Task.sleep(for: delay)
                guard !Task.isCancelled else { return }
            }
            let run = await Task.detached(priority: .userInitiated) {
                Self.run(query, in: targets, limit: limit, expanded: open)
            }.value
            guard !Task.isCancelled, let model = self, generation == model.generation else { return }
            model.apply(run, limit: limit, several: targets.count > 1)
            // Solange ein Index liest oder Dateien aus iCloud kommen, ändert sich das Ergebnis.
            guard case .success(let found) = run,
                found.busy || loading || model.source.isLoading(libraries)
            else { return }
            // Während der Pause hält die Schleife das Modell nicht fest.
            try? await Task.sleep(for: Self.refreshInterval)
            guard !Task.isCancelled, let model = self, generation == model.generation else { return }
            model.search(delay: .zero)
        }
    }

    /// Hält die Suche an, etwa wenn die Ansicht verschwindet; `resume` sucht wieder.
    func stop() {
        generation += 1
        task?.cancel()
        task = nil
    }

    /// Sucht wieder, wenn die Ansicht erscheint und Text da ist.
    func resume() {
        guard isActive else { return }
        search(delay: .zero)
    }

    /// Ergebnis eines Laufs: je Bibliothek das Ergebnis, die aufgeklappten Dokumente neu
    /// und ob ein Index noch liest.
    private struct Run: Sendable {
        var results: [(library: String, result: SearchResult)] = []
        var expanded: [String: [SearchPageHit]] = [:]
        var busy = false
        var indexed = 0
    }

    nonisolated private static func run(
        _ query: String, in targets: [(String, any LibrarySearchIndex)], limit: Int,
        expanded: [(id: String, library: String, path: String)]
    ) -> Result<Run, CoreError> {
        var run = Run()
        do throws(CoreError) {
            for (library, index) in targets {
                let status = index.status()
                run.busy = run.busy || status.busy
                run.indexed += status.indexed
                run.results.append((library, try index.search(query, maxDocuments: limit)))
                for open in expanded where open.library == library {
                    run.expanded[open.id] = try index.searchDocument(query, path: open.path)
                }
            }
        } catch {
            return .failure(error)
        }
        return .success(run)
    }

    private func apply(_ run: Result<Run, CoreError>, limit: Int, several: Bool) {
        let found: Run
        switch run {
        case .failure(let error):
            self.error = Self.message(error)
            outcome = nil
            return
        case .success(let value):
            found = value
        }
        error = nil
        var groups = found.results.flatMap { library, result in
            result.documents.map { hits in
                Group(
                    library: library, hits: hits,
                    name: source.item(library: library, path: hits.path)?.name ?? Self.name(of: hits.path))
            }
        }
        if several {
            // Abgeschnitten wird wie im Index (Seitenzahl, dann Pfad), damit bei Gleichstand
            // kein Dokument fehlt, das eine Bibliothek jenseits ihrer Grenze hat; gezeigt
            // wird nach Seitenzahl, dann Name.
            groups.sort {
                $0.hits.pageCount != $1.hits.pageCount
                    ? $0.hits.pageCount > $1.hits.pageCount
                    : ($0.hits.path, $0.library) < ($1.hits.path, $1.library)
            }
            groups = Array(groups.prefix(limit))
            groups.sort {
                $0.hits.pageCount != $1.hits.pageCount
                    ? $0.hits.pageCount > $1.hits.pageCount
                    : $0.name.localizedStandardCompare($1.name) == .orderedAscending
            }
        }
        outcome = Outcome(
            groups: Array(groups.prefix(limit)),
            documentCount: found.results.reduce(0) { $0 + $1.result.documentCount },
            pageCount: found.results.reduce(0) { $0 + $1.result.pageCount },
            notSearched: found.results.reduce(0) { $0 + $1.result.notSearched },
            busy: found.busy, indexed: found.indexed)
        // Neu gelesen sind die Dokumente, die vor dem Lauf aufgeklappt waren; eins, das
        // während des Laufs aufgeklappt wurde, bleibt, solange es Treffer hat.
        let shown = Set(outcome?.groups.map(\.id) ?? [])
        expanded = found.expanded.merging(expanded.filter { shown.contains($0.key) }) { fresh, _ in fresh }
        // Die Wahl bleibt bei gleichem Dokument und gleicher Seite, sonst der erste Treffer.
        if chosen == nil {
            choice = outcome?.groups.first.flatMap { group in
                group.hits.pages.first.map { Choice(group: group.id, page: $0.page) }
            }
        }
    }

    /// Dateiname ohne Ordner und `.pdf`.
    private static func name(of path: String) -> String {
        let file = String(path.split(separator: "/").last ?? "")
        return file.lowercased().hasSuffix(".pdf") ? String(file.dropLast(4)) : file
    }

    static func message(_ error: CoreError) -> String {
        let reason: String
        switch error {
        case .engineUnavailable(let detail), .other(let detail): reason = detail
        case .fileNotReadable: reason = String(localized: "Die Datei lässt sich nicht lesen.")
        case .notAPDF: reason = String(localized: "Die Datei ist kein lesbares PDF.")
        case .passwordProtected: reason = String(localized: "Das PDF ist mit einem Passwort geschützt.")
        }
        return String(localized: "Die Suche ist fehlgeschlagen: \(reason)")
    }
}
