import Foundation
import XCTest

/// Regal im Speicher, wie `CoreShelf` es tut, nur ohne Dateien.
@MainActor
final class MemoryShelf: ShelfStore {
    var records: [ShelfLibrary] = []
    var favoriteList: [ShelfFavorite] = []
    var recentList: [ShelfRecent] = []

    func libraries() throws(ShelfFailure) -> [ShelfLibrary] { records }

    func addLibrary(id: String, name: String, path: String, bookmark: Data) throws(ShelfFailure) {
        if records.contains(where: { $0.path == path }) { throw .alreadyKnown }
        records.append(ShelfLibrary(id: id, name: name, path: path, bookmark: bookmark))
    }

    func updateLibrary(id: String, path: String, bookmark: Data) throws(ShelfFailure) {
        guard let index = records.firstIndex(where: { $0.id == id }) else { throw .unknownLibrary }
        records[index] = ShelfLibrary(id: id, name: records[index].name, path: path, bookmark: bookmark)
    }

    /// Fehler beim Entfernen einer Bibliothek.
    var removeFailure: ShelfFailure?

    func removeLibrary(id: String) throws(ShelfFailure) {
        if let removeFailure { throw removeFailure }
        records.removeAll { $0.id == id }
        favoriteList.removeAll { $0.library == id }
    }

    func setFavorite(library: String, path: String, _ favorite: Bool) throws(ShelfFailure) {
        favoriteList.removeAll { $0.library == library && $0.path == path }
        if favorite { favoriteList.append(ShelfFavorite(library: library, path: path)) }
    }

    func favorites() throws(ShelfFailure) -> [ShelfFavorite] { favoriteList }

    func noteOpened(_ recent: ShelfRecent) throws(ShelfFailure) {
        recentList.removeAll { $0.target == recent.target }
        recentList.insert(recent, at: 0)
    }

    func recent() throws(ShelfFailure) -> [ShelfRecent] { recentList }

    func lastOpened(library: String) throws(ShelfFailure) -> [String: UInt64] {
        var opened: [String: UInt64] = [:]
        for recent in recentList {
            if case .library(let id, let path) = recent.target, id == library, opened[path] == nil {
                opened[path] = recent.openedMs
            }
        }
        return opened
    }
}

/// Katalog ohne Kern: PDFs nach Endung, Ordner der ersten Ebene, Sortierung nach Name
/// bzw. Größe, wie es der Kern für diese einfachen Fälle auch tut.
struct SimpleCatalog: LibraryCatalog {
    func documents(_ files: [ScannedFile]) -> [LibraryDocument] {
        files.filter { $0.path.lowercased().hasSuffix(".pdf") }.map { file in
            let parts = file.path.split(separator: "/")
            return LibraryDocument(
                path: file.path, name: String(parts.last ?? "").replacingOccurrences(of: ".pdf", with: ""),
                folder: parts.dropLast().joined(separator: "/"), size: file.size,
                modifiedMs: file.modifiedMs, availability: file.availability)
        }
    }

    func folders(_ documents: [LibraryDocument]) -> [LibraryFolder] {
        let names = Set(documents.map(\.folder).filter { !$0.isEmpty }).sorted()
        return names.map { name in
            LibraryFolder(
                path: name, name: name, depth: 0,
                count: documents.filter { $0.folder == name }.count)
        }
    }

    func sort(
        _ documents: [LibraryDocument], by key: LibrarySortKey, ascending: Bool,
        lastOpened: [String: UInt64]
    ) -> [LibraryDocument] {
        let sorted = documents.sorted {
            key == .size ? $0.size < $1.size : $0.name.localizedStandardCompare($1.name) == .orderedAscending
        }
        return ascending ? sorted : sorted.reversed()
    }
}

/// Beobachter, der nichts beobachtet; der Test löst den Rückruf selbst aus.
final class FakeWatcher: FolderWatching, @unchecked Sendable {
    let url: URL
    private let report: @Sendable (FolderChange) -> Void
    private(set) var stopped = false

    init(url: URL, onChange: @escaping @Sendable (FolderChange) -> Void) {
        self.url = url
        report = onChange
    }

    /// Meldet eine Änderung, ohne `companionOnly` in der ganzen Bibliothek.
    func onChange(companionOnly: Bool = false) {
        report(FolderChange(companionOnly: companionOnly))
    }

    func stop() { stopped = true }
}

/// Ein Schalter, den Test und Attrappe aus verschiedenen Threads lesen.
final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var current = false

    var value: Bool {
        get { lock.withLock { current } }
        set { lock.withLock { current = newValue } }
    }
}

/// Katalog wie `SimpleCatalog`, der mitzählt, wie oft PDFs eingelesen wurden.
final class CountingCatalog: LibraryCatalog, @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    private let inner = SimpleCatalog()

    var scans: Int { lock.withLock { count } }

    func documents(_ files: [ScannedFile]) -> [LibraryDocument] {
        lock.withLock { count += 1 }
        return inner.documents(files)
    }

    func folders(_ documents: [LibraryDocument]) -> [LibraryFolder] { inner.folders(documents) }

    func sort(
        _ documents: [LibraryDocument], by key: LibrarySortKey, ascending: Bool,
        lastOpened: [String: UInt64]
    ) -> [LibraryDocument] {
        inner.sort(documents, by: key, ascending: ascending, lastOpened: lastOpened)
    }
}

/// Laden aus iCloud ohne iCloud: lokal ist, was der Test als lokal setzt.
final class FakeDownloads: DownloadControl, @unchecked Sendable {
    private let lock = NSLock()
    private var states: [String: DownloadState] = [:]
    private var startError: (any Error)?
    private(set) var started: [String] = []

    func failStart(_ error: any Error) { lock.withLock { startError = error } }
    func set(_ name: String, _ state: DownloadState) { lock.withLock { states[name] = state } }

    func start(_ url: URL) throws {
        try lock.withLock {
            if let startError { throw startError }
            started.append(url.lastPathComponent)
        }
    }

    func state(_ url: URL) -> DownloadState {
        lock.withLock { states[url.lastPathComponent] ?? .pending }
    }
}

@MainActor
final class LibraryModelTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")
    private var suiteName = ""
    private var defaults = UserDefaults.standard
    private var shelf = MemoryShelf()
    private var watchers: [FakeWatcher] = []
    private var downloads = FakeDownloads()

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("LibraryModelTests-\(UUID().uuidString)")
            .appendingPathComponent("Studium")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        suiteName = "LibraryModelTests-\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        shelf = MemoryShelf()
        watchers = []
        downloads = FakeDownloads()
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suiteName)
        try? FileManager.default.removeItem(at: root.deletingLastPathComponent())
    }

    private func put(_ path: String, bytes: Int = 1) throws {
        let url = root.appendingPathComponent(path)
        try FileManager.default.createDirectory(
            at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(repeating: 0x25, count: bytes).write(to: url)
    }

    private func model(
        openIndex: @escaping (String, URL) -> (any LibrarySearchIndex)? = { _, _ in nil }
    ) -> LibraryModel {
        LibraryModel(
            shelf: .success(shelf), catalog: SimpleCatalog(), defaults: defaults,
            watch: { [weak self] url, onChange in
                let watcher = FakeWatcher(url: url, onChange: onChange)
                self?.watchers.append(watcher)
                return watcher
            },
            downloads: downloads, openIndex: openIndex)
    }

    /// Wartet bis zu `seconds`, bis `condition` gilt.
    private func eventually(
        within seconds: Double = 2, _ what: String, file: StaticString = #filePath, line: UInt = #line,
        _ condition: () -> Bool
    ) async {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(10))
        }
        if !condition() { XCTFail("nicht eingetreten: \(what)", file: file, line: line) }
    }

    /// Wartet, bis die Bibliothek `id` den Zustand `status` hat.
    private func wait(
        _ model: LibraryModel, _ id: String, for status: LibraryModel.Status,
        file: StaticString = #filePath, line: UInt = #line
    ) async {
        for _ in 0..<200 {
            if model.entry(id)?.status == status { return }
            try? await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("Zustand \(String(describing: model.entry(id)?.status)) statt \(status)", file: file, line: line)
    }

    private func addedLibrary(_ model: LibraryModel) async throws -> String {
        let id = try XCTUnwrap(model.addLibrary(root))
        await wait(model, id, for: .ready)
        return id
    }

    /// Hinzufügen liest den Ordner ein: Dokumente, Ordner, Sortierung nach Größe.
    func testAddedLibraryIsScannedAndSorted() async throws {
        try put("b.pdf", bytes: 30)
        try put("Statistik/a.pdf", bytes: 10)
        try put("notizen.txt")
        let model = model()
        let id = try await addedLibrary(model)
        XCTAssertEqual(model.entry(id)?.documents.count, 2)
        XCTAssertEqual(model.entry(id)?.folders.map(\.path), ["Statistik"])
        XCTAssertEqual(model.items(for: .library(id)).map(\.name), ["a", "b"])
        model.sortKey = .size
        model.sortAscending = false
        XCTAssertEqual(model.items(for: .library(id)).map(\.name), ["b", "a"])
        XCTAssertEqual(model.items(for: .folder(id: id, path: "Statistik")).map(\.name), ["a"])
        // Ansicht und Sortierung stehen in UserDefaults.
        XCTAssertEqual(defaults.string(forKey: LibraryModel.sortKeyKey), "size")
        XCTAssertEqual(defaults.object(forKey: LibraryModel.sortAscendingKey) as? Bool, false)
    }

    /// Derselbe Ordner zweimal: Meldung statt zweiter Bibliothek.
    func testAddingTheSameFolderTwiceReports() async throws {
        let model = model()
        _ = try await addedLibrary(model)
        XCTAssertNil(model.addLibrary(root))
        XCTAssertEqual(model.message, ShelfFailure.alreadyKnown.message)
        XCTAssertEqual(model.libraries.count, 1)
    }

    /// Ein gelöschter Favorit steht nach dem Einlesen als „Fehlt“ da, öffnet nicht und
    /// lässt sich entfernen.
    func testMissingFavoriteShowsAndCanBeRemoved() async throws {
        try put("a.pdf")
        try put("b.pdf")
        let model = model()
        let id = try await addedLibrary(model)
        let a = try XCTUnwrap(model.items(for: .library(id)).first { $0.name == "a" })
        model.setFavorite(a, true)
        XCTAssertEqual(model.items(for: .favorites).map(\.source), [.document(library: id)])

        try FileManager.default.removeItem(at: root.appendingPathComponent("a.pdf"))
        model.refresh(id)
        for _ in 0..<200 where model.entry(id)?.documents.count != 1 {
            try await Task.sleep(for: .milliseconds(10))
        }
        let missing = try XCTUnwrap(model.items(for: .favorites).first)
        XCTAssertEqual(missing.source, .missing)
        XCTAssertFalse(missing.isOpenable)
        XCTAssertNil(model.openableURL(of: missing))
        XCTAssertEqual(model.message, String(localized: "Die Datei gibt es nicht mehr."))

        model.setFavorite(missing, false)
        XCTAssertTrue(model.items(for: .favorites).isEmpty)
    }

    /// Solange eine Bibliothek eingelesen wird, ist ein Favorit „wird eingelesen“, nicht
    /// „Fehlt“; ist sie nicht erreichbar, „Nicht erreichbar“.
    func testFavoriteWhileLoadingAndWhenUnreachable() async throws {
        try put("a.pdf")
        let first = model()
        let id = try await addedLibrary(first)
        let a = try XCTUnwrap(first.items(for: .library(id)).first)
        first.setFavorite(a, true)

        // Ein neues Modell (wie nach dem Neustart) liest erst noch ein.
        let restarted = model()
        XCTAssertEqual(restarted.items(for: .favorites).first?.source, .loading)
        await wait(restarted, id, for: .ready)
        XCTAssertEqual(restarted.items(for: .favorites).first?.source, .document(library: id))

        try FileManager.default.removeItem(at: root)
        restarted.refresh(id)
        for _ in 0..<200 {
            if case .unreachable = restarted.entry(id)?.status { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        guard case .unreachable = restarted.entry(id)?.status else {
            return XCTFail("nicht als unerreichbar erkannt: \(String(describing: restarted.entry(id)?.status))")
        }
        let item = try XCTUnwrap(restarted.items(for: .favorites).first)
        XCTAssertEqual(item.source, .unavailable)
        XCTAssertNil(restarted.openableURL(of: item))
        XCTAssertEqual(restarted.message, String(localized: "Die Bibliothek ist nicht erreichbar."))
    }

    /// Favoriten zweier Bibliotheken sortieren gemeinsam, fehlende stehen hinten.
    func testFavoritesSortAcrossLibrariesWithMissingLast() async throws {
        try put("Kapitel 10.pdf")
        try put("Kapitel 2.pdf")
        let other = root.deletingLastPathComponent().appendingPathComponent("Arbeit")
        try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
        try Data([0x25]).write(to: other.appendingPathComponent("Bericht.pdf"))
        let model = model()
        let id = try await addedLibrary(model)
        let otherID = try XCTUnwrap(model.addLibrary(other))
        await wait(model, otherID, for: .ready)
        for item in model.items(for: .library(id)) + model.items(for: .library(otherID)) {
            model.setFavorite(item, true)
        }
        try shelf.setFavorite(library: id, path: "weg.pdf", true)
        model.refreshAll()
        XCTAssertEqual(
            model.items(for: .favorites).map(\.name), ["Bericht", "Kapitel 2", "Kapitel 10", "weg"])
        XCTAssertEqual(model.items(for: .favorites).last?.source, .missing)
    }

    /// Eine geöffnete Datei aus einer Bibliothek kommt als deren Dokument in „Zuletzt“.
    func testOpenedFileOfALibraryIsNotedAsItsDocument() async throws {
        try put("Statistik/a.pdf")
        let model = model()
        let id = try await addedLibrary(model)
        model.noteOpened(file: root.appendingPathComponent("Statistik/a.pdf"))
        guard case .library(let library, let path) = shelf.recentList.first?.target else {
            return XCTFail("kein Eintrag der Bibliothek: \(shelf.recentList)")
        }
        XCTAssertEqual(library, id)
        XCTAssertEqual(path, "Statistik/a.pdf")
        XCTAssertEqual(model.items(for: .recent).map(\.name), ["a"])
        XCTAssertGreaterThan(model.items(for: .recent).first?.lastOpenedMs ?? 0, 0)
    }

    /// Jede Bibliothek bekommt einen Beobachter ihres Ordners; sein Rückruf liest neu ein, beim
    /// Entfernen stoppt er.
    func testWatcherFollowsLibraryAndRescans() async throws {
        try put("a.pdf")
        let model = model()
        let id = try await addedLibrary(model)
        let watcher = try XCTUnwrap(watchers.last)
        XCTAssertEqual(LibraryModel.canonicalPath(watcher.url), LibraryModel.canonicalPath(root))
        XCTAssertFalse(watcher.stopped)

        try put("Statistik/neu.pdf")
        watcher.onChange()
        await eventually("neues PDF erscheint") { model.entry(id)?.documents.count == 2 }
        XCTAssertEqual(model.entry(id)?.folders.map(\.path), ["Statistik"])

        // Lässt sich das Regal nicht ändern, bleibt sie mit ihrem Beobachter.
        shelf.removeFailure = .io("Platte voll")
        XCTAssertFalse(model.removeLibrary(id))
        XCTAssertNotNil(model.message)
        XCTAssertNotNil(model.entry(id))
        XCTAssertFalse(watcher.stopped)
        shelf.removeFailure = nil
        XCTAssertTrue(model.removeLibrary(id))
        XCTAssertTrue(watcher.stopped)
    }

    /// Wird der Ordner selbst umbenannt, folgt die Bibliothek ihm über das Bookmark, mit
    /// neuem Beobachter.
    func testRenamedRootIsFollowed() async throws {
        try put("a.pdf")
        let model = model()
        let id = try await addedLibrary(model)
        let first = try XCTUnwrap(watchers.last)
        let renamed = root.deletingLastPathComponent().appendingPathComponent("Studium neu")
        try FileManager.default.moveItem(at: root, to: renamed)
        first.onChange()
        await eventually(within: 4, "neuer Beobachter am neuen Ort") {
            watchers.count == 2 && model.entry(id)?.status == .ready
        }
        XCTAssertTrue(first.stopped)
        XCTAssertEqual(
            LibraryModel.canonicalPath(try XCTUnwrap(watchers.last).url), LibraryModel.canonicalPath(renamed))
        XCTAssertEqual(model.entry(id)?.documents.map(\.path), ["a.pdf"])
    }

    /// Der Index einer Bibliothek öffnet beim ersten Auflösen, danach bekommt er nur den neuen
    /// Ort; jedes Einlesen gibt ihm die PDFs, Entfernen gibt ihn frei.
    func testIndexOpensOnceFollowsAndIsRemoved() async throws {
        try put("a.pdf")
        try put(".b.pdf.icloud")
        let index = FakeSearchIndex()
        var opened: [String] = []
        let model = model { id, _ in
            opened.append(id)
            return index
        }
        let id = try await addedLibrary(model)
        XCTAssertEqual(opened, [id])
        XCTAssertTrue(model.searchIndex(id) === index)
        XCTAssertEqual(index.updates.last?.map(\.path).sorted(), ["a.pdf", "b.pdf"])

        let renamed = root.deletingLastPathComponent().appendingPathComponent("Studium neu")
        try FileManager.default.moveItem(at: root, to: renamed)
        try XCTUnwrap(watchers.last).onChange()
        await eventually(within: 4, "neuer Ort beim Index") { index.roots.count == 1 && model.entry(id)?.status == .ready }
        XCTAssertEqual(opened, [id], "kein zweiter Index")
        XCTAssertEqual(index.roots.map(LibraryModel.canonicalPath), [LibraryModel.canonicalPath(renamed)])

        XCTAssertEqual(model.item(library: id, path: "a.pdf")?.name, "a")
        XCTAssertNil(model.item(library: id, path: "fehlt.pdf"))
        XCTAssertEqual(model.notDownloaded(in: [id]).map(\.document.path), ["b.pdf"])
        XCTAssertEqual(model.downloadAll(in: [id]), 1)
        XCTAssertEqual(downloads.started, ["b.pdf"])
        XCTAssertTrue(model.notDownloaded(in: [id]).isEmpty, "wird schon geladen")

        model.removeLibrary(id)
        XCTAssertNil(model.searchIndex(id))
        await eventually("Index freigegeben") { index.removed }
    }

    /// Die Markierungen einer Bibliothek öffnen nie zweimal zugleich: Ohne Begleitordner gibt
    /// es nil, mit `create` danach einen Store, der bleibt; jedes Einlesen hebt die Revision;
    /// derselbe Ordner nach Entfernen und erneutem Hinzufügen nimmt denselben Store.
    func testMarkupStoreOpensOncePerLibrary() async throws {
        try put("a.pdf")
        let opener = MarkupOpener()
        let model = LibraryModel(
            shelf: .success(shelf), catalog: SimpleCatalog(), defaults: defaults,
            watch: { [weak self] url, onChange in
                let watcher = FakeWatcher(url: url, onChange: onChange)
                self?.watchers.append(watcher)
                return watcher
            },
            downloads: downloads,
            openMarkups: { _, _, create in opener.open(create: create) })
        let id = try await addedLibrary(model)
        XCTAssertEqual(model.markupPlace(of: root.appendingPathComponent("a.pdf")), .library(id: id, path: "a.pdf"))

        let first = Task { try await model.markupStore(library: id, create: false) }
        await eventually("erstes Öffnen läuft") { opener.calls.count == 1 }
        let with = try await model.markupStore(library: id, create: true)
        let without = try await first.value
        XCTAssertNil(without)
        let store = try XCTUnwrap(with)
        XCTAssertEqual(opener.calls, [false, true], "nacheinander, nie zugleich")
        XCTAssertEqual(opener.maxRunning, 1)
        let again = try await model.markupStore(library: id, create: false)
        XCTAssertTrue(again === store)
        XCTAssertEqual(opener.calls.count, 2)

        let revision = model.markupRevision
        model.refresh(id)
        await eventually("Revision nach dem Einlesen") { model.markupRevision > revision }

        model.removeLibrary(id)
        let readded = try await addedLibrary(model)
        XCTAssertNotEqual(readded, id)
        let reused = try await model.markupStore(library: readded, create: false)
        XCTAssertTrue(reused === store, "derselbe Ordner, derselbe Store")
        XCTAssertEqual(opener.calls.count, 2)
    }

    /// Eine Datei außerhalb jeder Bibliothek hat ihre Markierungen in der Ablage für
    /// Einzeldateien, die einmal öffnet; eine Datei einer gerade nicht erreichbaren Bibliothek
    /// bekommt keine, damit sie nicht dort landen (#164).
    func testSingleFilesAndUnreachableLibraries() async throws {
        try put("a.pdf")
        let opener = MarkupOpener()
        let model = LibraryModel(
            shelf: .success(shelf), catalog: SimpleCatalog(), defaults: defaults,
            watch: { [weak self] url, onChange in
                let watcher = FakeWatcher(url: url, onChange: onChange)
                self?.watchers.append(watcher)
                return watcher
            },
            downloads: downloads,
            openSingleMarkups: { create in opener.open(create: create) })
        let id = try await addedLibrary(model)
        let outside = URL(fileURLWithPath: "/anderswo/a.pdf")
        XCTAssertEqual(model.markupPlace(of: outside), .single(outside))
        let none = try await model.markupStore(for: .single(outside), create: false)
        XCTAssertNil(none)
        let created = try await model.markupStore(for: .single(outside), create: true)
        let store = try XCTUnwrap(created)
        let again = try await model.markupStore(for: .single(URL(fileURLWithPath: "/b.pdf")), create: false)
        XCTAssertTrue(again === store, "eine Ablage für alle Einzeldateien")
        XCTAssertEqual(opener.calls, [false, true])

        let file = root.appendingPathComponent("a.pdf")
        try FileManager.default.removeItem(at: root)
        let revision = model.markupRevision
        model.refresh(id)
        for _ in 0..<200 {
            if case .unreachable = model.entry(id)?.status { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        guard case .unreachable = model.entry(id)?.status else {
            return XCTFail("nicht als unerreichbar erkannt")
        }
        // Offene Dokumente zeigen danach den Hinweis (#238).
        XCTAssertGreaterThan(model.markupRevision, revision)
        XCTAssertEqual(model.markupPlace(of: file), .unreachable)
        XCTAssertEqual(model.markupPlace(of: outside), .single(outside))
        do {
            _ = try await model.markupStore(for: .unreachable, create: true)
            XCTFail("ohne erreichbare Bibliothek kein Store")
        } catch {
            XCTAssertEqual(error, .failed(String(localized: "Die Bibliothek dieser Datei ist nicht erreichbar.")))
        }
        // Ohne lesbares Regal ist offen, ob eine Datei zu einer Bibliothek gehört.
        let without = LibraryModel(shelf: .failure(.noDataFolder), catalog: SimpleCatalog(), defaults: defaults)
        XCTAssertEqual(without.markupPlace(of: outside), .unreachable)
    }

    /// Ein Link aus dem Export findet seine Bibliothek über deren Kennung, sonst das Dokument
    /// in jeder erreichbaren Bibliothek; sonst erklärt die App, was fehlt (#45).
    func testLinksFindTheirLibraryAndDocument() async throws {
        try put("Kapitel/Skript.pdf")
        try put(".Weg.pdf.icloud")
        let store = FakeMarkupStore()
        store.libraryID = "0190a0b0-0000-7000-8000-000000000001"
        store.documentPaths = [
            "doc-1": "Kapitel/Skript.pdf", "doc-2": "Weg.pdf", "doc-3": "Gelöscht.pdf",
        ]
        let single = FakeMarkupStore()
        single.libraryID = "0190a0b0-0000-7000-8000-00000000000f"
        let model = LibraryModel(
            shelf: .success(shelf), catalog: SimpleCatalog(), defaults: defaults,
            watch: { url, onChange in FakeWatcher(url: url, onChange: onChange) },
            downloads: downloads, openMarkups: { _, _, _ in store }, openSingleMarkups: { _ in single })
        _ = try await addedLibrary(model)
        let file = root.appendingPathComponent("Kapitel/Skript.pdf")

        let byID = AnnotationLink(lib: "0190A0B0-0000-7000-8000-000000000001", doc: "doc-1", page: 3, annot: "a")
        guard case .document(let url, let annot, let page) = await model.resolve(byID) else {
            return XCTFail("Dokument nicht gefunden")
        }
        XCTAssertEqual(url.standardizedFileURL.path, file.standardizedFileURL.path)
        XCTAssertEqual(annot, "a")
        XCTAssertEqual(page, 3)

        // Andere Kennung (etwa ohne library.json): das Dokument in irgendeiner Bibliothek.
        let elsewhere = AnnotationLink(lib: "0190a0b0-0000-7000-8000-0000000000aa", doc: "doc-1", page: nil, annot: nil)
        guard case .document = await model.resolve(elsewhere) else { return XCTFail("nicht über das Dokument gefunden") }
        // Ein ausgelagertes Dokument wird erst geladen; scheitert das, steht der Grund da.
        let evicted = AnnotationLink(lib: store.libraryID, doc: "doc-2", page: nil, annot: nil)
        downloads.set("Weg.pdf", .failed("kein Netz"))
        let failedTarget = await model.resolve(evicted)
        XCTAssertEqual(failedTarget, .failed(String(localized: "Die Datei lässt sich nicht laden: kein Netz")))
        downloads.set("Weg.pdf", .local)
        guard case .document = await model.resolve(evicted) else { return XCTFail("Platzhalter nicht geladen") }
        XCTAssertTrue(downloads.started.contains("Weg.pdf"))
        // Bekannt, aber die Datei fehlt; unbekannt in der richtigen Bibliothek.
        let gone = AnnotationLink(lib: store.libraryID, doc: "doc-3", page: nil, annot: nil)
        let unknownDoc = AnnotationLink(lib: store.libraryID, doc: "doc-9", page: nil, annot: nil)
        let name = root.lastPathComponent
        let goneTarget = await model.resolve(gone)
        let unknownTarget = await model.resolve(unknownDoc)
        XCTAssertEqual(goneTarget, .missingDocument(name))
        XCTAssertEqual(unknownTarget, .missingDocument(name))
        // Die Ablage für Einzeldateien und eine fremde Bibliothek.
        let toSingle = AnnotationLink(lib: single.libraryID, doc: "doc-9", page: nil, annot: nil)
        let foreign = AnnotationLink(lib: "0190a0b0-0000-7000-8000-0000000000bb", doc: "doc-9", page: nil, annot: nil)
        let singleTarget = await model.resolve(toSingle)
        let foreignTarget = await model.resolve(foreign)
        XCTAssertEqual(singleTarget, .single)
        XCTAssertEqual(foreignTarget, .unknownLibrary)

        // Kann die Bibliothek nicht lesen, sagt der Link das statt „nicht eingerichtet“.
        store.failure = .failed("Cache kaputt")
        let broken = await model.resolve(foreign)
        XCTAssertEqual(broken, .failed(MarkupFailure.failed("Cache kaputt").message))
    }

    /// Ein Link gleich beim Start wartet, bis die Bibliothek eingelesen ist (#45).
    func testALinkWaitsWhileTheLibraryIsLoading() async throws {
        try put("a.pdf")
        let store = FakeMarkupStore()
        store.libraryID = "0190a0b0-0000-7000-8000-000000000001"
        store.documentPaths = ["doc-1": "a.pdf"]
        let model = LibraryModel(
            shelf: .success(shelf), catalog: SimpleCatalog(), defaults: defaults,
            watch: { url, onChange in FakeWatcher(url: url, onChange: onChange) },
            downloads: downloads, openMarkups: { _, _, _ in store })
        let id = try XCTUnwrap(model.addLibrary(root))
        XCTAssertEqual(model.entry(id)?.status, .loading)
        let target = await model.resolve(AnnotationLink(lib: store.libraryID, doc: "doc-1", page: nil, annot: nil))
        guard case .document = target else { return XCTFail("nicht gefunden: \(target)") }
        XCTAssertEqual(model.entry(id)?.status, .ready)
    }

    /// Eine nicht erreichbare Bibliothek, deren Kennung schon bekannt war, meldet sich als
    /// solche statt als unbekannt (#45).
    func testALinkIntoAnUnreachableLibraryNamesIt() async throws {
        try put("a.pdf")
        let store = FakeMarkupStore()
        store.libraryID = "0190a0b0-0000-7000-8000-000000000001"
        let model = LibraryModel(
            shelf: .success(shelf), catalog: SimpleCatalog(), defaults: defaults,
            watch: { url, onChange in FakeWatcher(url: url, onChange: onChange) },
            downloads: downloads, openMarkups: { _, _, _ in store })
        let id = try await addedLibrary(model)
        _ = try await model.markupStore(library: id, create: false)
        try FileManager.default.removeItem(at: root)
        model.refresh(id)
        for _ in 0..<200 {
            if case .unreachable = model.entry(id)?.status { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let link = AnnotationLink(lib: store.libraryID, doc: "doc-1", page: nil, annot: nil)
        let target = await model.resolve(link)
        XCTAssertEqual(target, .unreachable(root.lastPathComponent))
    }

    /// Solange eine Bibliothek eingelesen wird oder Dateien aus iCloud kommen, sucht die
    /// Suche weiter.
    func testLoadingWhileScanningAndDownloading() async throws {
        try put("a.pdf")
        try put(".b.pdf.icloud")
        let model = model()
        let id = try XCTUnwrap(model.addLibrary(root))
        XCTAssertTrue(model.isLoading([id]), "wird eingelesen")
        await wait(model, id, for: .ready)
        XCTAssertFalse(model.isLoading([id]))
        XCTAssertEqual(model.downloadAll(in: [id]), 1)
        XCTAssertTrue(model.isLoading([id]), "Datei kommt aus iCloud")
        XCTAssertFalse(model.isLoading(["andere"]))
    }

    /// Liegt der Ordner nach einer Meldung im Papierkorb, folgt die Bibliothek ihm nicht.
    func testTrashedRootIsUnreachable() async throws {
        // `.Trash` im Benutzerordner, `.Trashes/<uid>` auf externen Volumes.
        for trashPath in [".Trash", ".Trashes/501"] {
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
            try put("a.pdf")
            shelf = MemoryShelf()
            watchers = []
            let model = model()
            let id = try await addedLibrary(model)
            let trash = root.deletingLastPathComponent().appendingPathComponent(trashPath)
            try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
            let revision = model.markupRevision
            try FileManager.default.moveItem(at: root, to: trash.appendingPathComponent("Studium"))
            try XCTUnwrap(watchers.last).onChange()
            await eventually(within: 4, "nicht erreichbar in \(trashPath)") {
                model.entry(id)?.status == .unreachable(String(localized: "Ordner im Papierkorb"))
            }
            XCTAssertTrue(model.entry(id)?.documents.isEmpty ?? false)
            // Offene Dokumente zeigen danach den Hinweis (#238).
            XCTAssertGreaterThan(model.markupRevision, revision)
            XCTAssertEqual(model.markupPlace(of: root.appendingPathComponent("a.pdf")), .unreachable)
        }
    }

    /// Scheitert das Einlesen nur an einem unlesbaren Unterordner, bleibt die Bibliothek für das
    /// Markieren erreichbar: gesperrt wird nur, wenn ihr Ordner fehlt (#238).
    func testUnreadableSubfolderDoesNotLockMarking() async throws {
        try put("a.pdf")
        let model = model()
        let id = try await addedLibrary(model)
        let locked = root.appendingPathComponent("Gesperrt")
        try FileManager.default.createDirectory(at: locked, withIntermediateDirectories: true)
        try FileManager.default.setAttributes([.posixPermissions: 0o000], ofItemAtPath: locked.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: locked.path) }
        let revision = model.markupRevision
        model.refresh(id)
        await eventually(within: 4, "Einlesen gescheitert") {
            if case .unreachable = model.entry(id)?.status { true } else { false }
        }
        XCTAssertGreaterThan(model.markupRevision, revision, "offene Dokumente bewerten den Ort neu")
        let file = root.appendingPathComponent("a.pdf")
        XCTAssertEqual(model.markupPlace(of: file), .library(id: id, path: "a.pdf"))
        // Fehlt der Ordner selbst, ist die Datei gesperrt.
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: locked.path)
        try FileManager.default.removeItem(at: root)
        XCTAssertEqual(model.markupPlace(of: file), .unreachable)
    }

    /// Wird der Ordner umbenannt, während eine Datei lädt, wartet sie weiter.
    func testDownloadSurvivesRenamedRoot() async throws {
        try put(".x.pdf.icloud")
        let model = model()
        let id = try await addedLibrary(model)
        let item = try XCTUnwrap(model.items(for: .library(id)).first)
        XCTAssertTrue(model.download(item))
        let renamed = root.deletingLastPathComponent().appendingPathComponent("Studium neu")
        try FileManager.default.moveItem(at: root, to: renamed)
        try XCTUnwrap(watchers.last).onChange()
        await eventually(within: 4, "am neuen Ort eingelesen") {
            watchers.count == 2 && model.entry(id)?.status == .ready
        }
        XCTAssertEqual(model.pending[id], ["x.pdf"])
        XCTAssertEqual(model.items(for: .library(id)).first?.document.availability, .downloading)
    }

    /// Viele Meldungen kurz hintereinander: am Ende ist der neueste Stand da.
    func testManyChangesEndWithLatestState() async throws {
        try put("a.pdf")
        let model = model()
        let id = try await addedLibrary(model)
        let watcher = try XCTUnwrap(watchers.last)
        for index in 0..<20 {
            try put("neu-\(index).pdf")
            watcher.onChange()
        }
        await eventually(within: 4, "alle 21 PDFs") { model.entry(id)?.documents.count == 21 }
    }

    /// Ein Platzhalter lädt auf Wunsch, zeigt dabei „wird geladen“ und ist danach lokal.
    func testDownloadOfPlaceholderUntilLocal() async throws {
        try put(".x.pdf.icloud")
        let model = model()
        let id = try await addedLibrary(model)
        let item = try XCTUnwrap(model.items(for: .library(id)).first)
        XCTAssertEqual(item.document.availability, .notDownloaded)

        XCTAssertTrue(model.download(item))
        XCTAssertEqual(downloads.started, ["x.pdf"])
        XCTAssertEqual(model.items(for: .library(id)).first?.document.availability, .downloading)
        // Ein zweiter Wunsch stößt nichts neu an.
        XCTAssertTrue(model.download(item))
        XCTAssertEqual(downloads.started, ["x.pdf"])

        try put("x.pdf")
        downloads.set("x.pdf", .local)
        // Bis das Einlesen die Datei lokal liefert, bleibt sie „wird geladen“, nie wieder
        // „nicht geladen“; sonst gäbe die Ansicht das Öffnen danach auf.
        await eventually(within: 4, "lokal nach dem Laden") {
            let availability = model.items(for: .library(id)).first?.document.availability
            XCTAssertNotEqual(availability, .notDownloaded)
            return availability == .local
        }
        XCTAssertTrue(model.pending.isEmpty)
    }

    /// Lehnt das System das Laden ab, steht der Grund da und die Datei bleibt nicht geladen.
    func testDownloadFailureIsReported() async throws {
        try put(".x.pdf.icloud")
        let model = model()
        let id = try await addedLibrary(model)
        let item = try XCTUnwrap(model.items(for: .library(id)).first)
        let error = NSError(domain: "Test", code: 1, userInfo: [NSLocalizedDescriptionKey: "kein Netz"])
        downloads.failStart(error)

        XCTAssertFalse(model.download(item))
        XCTAssertEqual(model.message, String(localized: "Die Datei lässt sich nicht laden: \("kein Netz")"))
        XCTAssertEqual(model.items(for: .library(id)).first?.document.availability, .notDownloaded)
        XCTAssertTrue(model.pending.isEmpty)
    }

    /// Scheitert das Laden unterwegs, hört das Warten auf und der Grund steht da.
    func testDownloadFailingLaterIsReported() async throws {
        try put(".x.pdf.icloud")
        let model = model()
        let id = try await addedLibrary(model)
        let item = try XCTUnwrap(model.items(for: .library(id)).first)
        XCTAssertTrue(model.download(item))
        downloads.set("x.pdf", .failed("voll"))
        await eventually(within: 4, "Warten endet") { model.pending.isEmpty }
        XCTAssertEqual(model.message, String(localized: "Die Datei lässt sich nicht laden: \("voll")"))
        XCTAssertEqual(model.items(for: .library(id)).first?.document.availability, .notDownloaded)
    }

    // MARK: Live-Aktualisierung (#35)

    /// Ein Modell mit einem Store als Attrappe, der zählende Katalog und der Store.
    private func liveModel(
        tick: Duration? = nil, followUp: Duration = .milliseconds(50),
        libraryKey: @escaping @Sendable (URL) -> LibraryKeyRead = { _ in .none },
        companion: Bool = true
    ) async throws -> (LibraryModel, String, CountingCatalog, FakeMarkupStore) {
        try put("a.pdf")
        let catalog = CountingCatalog()
        let store = FakeMarkupStore()
        let model = LibraryModel(
            shelf: .success(shelf), catalog: catalog, defaults: defaults,
            watch: { [weak self] url, onChange in
                let watcher = FakeWatcher(url: url, onChange: onChange)
                self?.watchers.append(watcher)
                return watcher
            },
            downloads: downloads, openMarkups: { _, _, create in companion || create ? store : nil },
            tick: tick, followUp: followUp,
            libraryKey: libraryKey)
        let id = try await addedLibrary(model)
        _ = try await model.markupStore(library: id, create: false)
        XCTAssertEqual(catalog.scans, 1)
        return (model, id, catalog, store)
    }

    /// Kurz warten, damit etwas, das nicht kommen soll, Gelegenheit dazu hatte.
    private func settle() async {
        try? await Task.sleep(for: .milliseconds(200))
    }

    /// Eine Meldung nur im Begleitordner liest die Markierungen, nicht die PDFs; offene
    /// Dokumente zeichnen nur neu, wenn sich etwas geändert hat. Eine andere Meldung liest
    /// die PDFs und zeichnet immer neu.
    func testCompanionChangeReadsOnlyTheMarkups() async throws {
        let (model, _, catalog, store) = try await liveModel()
        let watcher = try XCTUnwrap(watchers.last)
        let revision = model.markupRevision

        watcher.onChange(companionOnly: true)
        await eventually("Abgleich ohne Änderung") { store.refreshCount == 1 }
        await settle()
        XCTAssertEqual(model.markupRevision, revision, "nichts geändert, nichts neu zu zeichnen")
        XCTAssertEqual(catalog.scans, 1, "keine PDFs eingelesen")

        store.queueRefresh(MarkupRefreshResult(changed: 2, evicted: 0))
        watcher.onChange(companionOnly: true)
        await eventually("neu gezeichnet") { model.markupRevision == revision + 1 }
        XCTAssertEqual(catalog.scans, 1)

        watcher.onChange(companionOnly: false)
        await eventually("eingelesen") { catalog.scans == 2 && model.markupRevision == revision + 2 }
        XCTAssertEqual(store.refreshCount, 3)
    }

    /// Meldungen während eines laufenden Abgleichs holt genau einer nach.
    func testChangesDuringARefreshFollowOnce() async throws {
        let (model, _, _, store) = try await liveModel()
        let watcher = try XCTUnwrap(watchers.last)
        store.pauseRefresh(.milliseconds(150))
        for _ in 0..<4 { watcher.onChange(companionOnly: true) }
        await eventually("nachgeholt") { store.refreshCount == 2 }
        await settle()
        XCTAssertEqual(store.refreshCount, 2)
        withExtendedLifetime(model) {}
    }

    /// Waren Logs nicht geladen, sieht die App kurz danach noch einmal nach, bis alle da sind.
    func testEvictedLogsAreLookedAtAgain() async throws {
        let (model, _, _, store) = try await liveModel()
        let revision = model.markupRevision
        store.queueRefresh(
            MarkupRefreshResult(changed: 0, evicted: 1), MarkupRefreshResult(changed: 1, evicted: 0))
        try XCTUnwrap(watchers.last).onChange(companionOnly: true)
        await eventually("nachgesehen") { store.refreshCount == 2 && model.markupRevision == revision + 1 }
        await settle()
        XCTAssertEqual(store.refreshCount, 2, "alles da, kein weiteres Nachsehen")
    }

    /// Der Takt liest die Logs ohne Meldung; ausgesetzt ruht er samt Nachsehen und
    /// Beobachtern, danach läuft er wieder.
    func testTickAndSuspension() async throws {
        let (model, _, catalog, store) = try await liveModel(tick: .milliseconds(40), followUp: .milliseconds(40))
        let revision = model.markupRevision
        await eventually("Takt") { store.refreshCount >= 2 }
        XCTAssertEqual(model.markupRevision, revision, "Takt ohne Änderung zeichnet nicht neu")
        XCTAssertEqual(catalog.scans, 1)

        store.queueRefresh(MarkupRefreshResult(changed: 0, evicted: 1))
        model.suspend()
        XCTAssertTrue(try XCTUnwrap(watchers.last).stopped)
        await settle()
        let paused = store.refreshCount
        await settle()
        XCTAssertEqual(store.refreshCount, paused, "ausgesetzt: kein Takt und kein Nachsehen")

        let before = watchers.count
        model.resume()
        XCTAssertEqual(watchers.count, before + 1, "neuer Beobachter")
        await eventually("Takt nach der Rückkehr") { store.refreshCount >= paused + 2 }
    }

    // MARK: Sync-Prüfung (#36)

    private func device(_ id: String, silent: Bool = false, this: Bool = false) -> SyncDevice {
        SyncDevice(
            id: id, isThisDevice: this, entry: .ok, platform: this ? "macos" : "ios", active: "2026-11-20",
            inactiveDays: silent ? 9 : 0, latestMs: nil, bytes: 0, evicted: 0, waiting: 0, gaps: [],
            silent: silent)
    }

    /// Der Stand kommt nach einem Abgleich und beim Öffnen der Ansicht, ein Takt ohne Änderung
    /// fragt nicht; ein entferntes Gerät verschwindet, ohne Begleitordner zeigt die Wolke das.
    func testSyncStatusFollowsTheRefreshes() async throws {
        let (model, id, _, store) = try await liveModel()
        XCTAssertEqual(model.syncState(id), .loading, "noch nichts gelesen")
        store.sync = SyncSnapshot(
            devices: [device("mac", this: true), device("ipad", silent: true)], quarantine: [])
        try XCTUnwrap(watchers.last).onChange(companionOnly: true)
        await eventually("Stand gelesen") { model.syncSnapshots[id] != nil }
        XCTAssertEqual(model.syncState(id), .attention)

        await model.removeDevice(library: id, device: "ipad")
        XCTAssertEqual(store.removed, ["ipad"])
        XCTAssertEqual(model.syncSnapshots[id]?.devices.map(\.id), ["mac"])
        XCTAssertEqual(model.syncState(id), .synced)

        let before = store.syncCount
        await model.loadSync(id)
        XCTAssertEqual(store.syncCount, before + 1)
    }

    /// Ohne `library.json` zeigt die Wolke „lädt“; die neu angelegte Kennung liest den Stand
    /// gleich wieder (#193).
    func testCreatingTheLibraryIDReadsTheStatusAgain() async throws {
        let (model, id, _, store) = try await liveModel()
        var missing = SyncSnapshot(devices: [device("mac", this: true)], quarantine: [])
        missing.libraryMissing = true
        store.sync = missing
        try XCTUnwrap(watchers.last).onChange(companionOnly: true)
        await eventually("Stand gelesen") { model.syncSnapshots[id]?.libraryMissing == true }
        XCTAssertEqual(model.syncState(id), .loading)

        let before = store.syncCount
        await model.createLibraryID(library: id)
        XCTAssertEqual(store.calls.filter { $0 == "createLibrary" }.count, 1)
        XCTAssertEqual(store.syncCount, before + 1)
        XCTAssertEqual(model.syncSnapshots[id]?.libraryMissing, false)
        XCTAssertEqual(model.syncState(id), .synced)
    }

    /// Die Ansicht „Sync“ liest die Sicherungen der Bibliothek mit ihrem Stand; Zurückspielen
    /// ruft den Store mit dem Pfad, liest Stand und Sicherungen neu und meldet das Ergebnis
    /// (#255).
    func testBackupsAreListedAndPlayedBack() async throws {
        let (model, id, _, store) = try await liveModel()
        let today = LibraryBackup(date: "2026-12-07", library: "lib", path: "/b/1", size: 1200, earlier: false)
        let before = LibraryBackup(date: "2026-12-01", library: "alt", path: "/b/2", size: 900, earlier: true)
        store.backupEntries = [today, before]
        await model.loadSync(id)
        XCTAssertEqual(model.backups[id], [today, before])

        store.restoreResult = .success(RestoredBackup(written: 12, skipped: 40, waiting: 0, colors: true))
        let syncs = store.syncCount
        let revision = model.markupRevision
        let text = await model.restoreBackup(library: id, backup: before)
        XCTAssertEqual(store.restored, ["/b/2"])
        XCTAssertEqual(store.syncCount, syncs + 1)
        XCTAssertGreaterThan(model.markupRevision, revision)
        XCTAssertTrue(text.contains("12") && text.contains("40"), text)
        XCTAssertTrue(text.contains("Farbbedeutungen"), text)
    }

    /// Zurückgeholte Zeilen aus den Protokollen stehen vor der Meldung zu den Objekten,
    /// ohne Zeilen fehlt der Satz (#58).
    func testRestoredLinesComeFirstInTheMessage() {
        let with = LibraryModel.restoredText(RestoredBackup(written: 0, skipped: 3, waiting: 0, colors: false, lines: 6))
        XCTAssertTrue(with.hasPrefix("6 Änderungen aus den Protokollen zurückgeholt."), with)
        XCTAssertTrue(with.contains("0 Objekte zurückgespielt."), with)
        let without = LibraryModel.restoredText(RestoredBackup(written: 2, skipped: 0, waiting: 0, colors: false))
        XCTAssertFalse(without.contains("Protokollen"), without)
    }

    /// Warten noch Logs, ist nichts geschrieben; ein Fehler kommt als Meldung mit dem
    /// nächsten Schritt (#255).
    func testRestoreReportsWaitingLogsAndFailures() async throws {
        let (model, id, _, store) = try await liveModel()
        let backup = LibraryBackup(date: "2026-12-07", library: "lib", path: "/b/1", size: 1, earlier: false)
        store.restoreResult = .success(RestoredBackup(written: 0, skipped: 0, waiting: 2, colors: false))
        let waiting = await model.restoreBackup(library: id, backup: backup)
        XCTAssertTrue(waiting.contains("später"), waiting)
        store.restoreResult = .failure(.libraryChanged)
        let changed = await model.restoreBackup(library: id, backup: backup)
        XCTAssertEqual(changed, MarkupFailure.libraryChanged.message)
        store.restoreResult = .failure(.unreachable)
        let gone = await model.restoreBackup(library: id, backup: backup)
        XCTAssertTrue(gone.contains("Begleitordner"), gone)
        store.restoreResult = .failure(.failed("zu groß"))
        let failed = await model.restoreBackup(library: id, backup: backup)
        XCTAssertTrue(failed.hasPrefix("Die Sicherung ließ sich nicht zurückspielen"), failed)
        // Fehlt library.json, nennt die Meldung „Kennung neu anlegen …“ vor dem Neustart.
        var missing = SyncSnapshot(devices: [], quarantine: [])
        missing.libraryMissing = true
        store.sync = missing
        await model.loadSync(id)
        store.restoreResult = .failure(.libraryChanged)
        let noID = await model.restoreBackup(library: id, backup: backup)
        XCTAssertTrue(noID.contains("Kennung neu anlegen"), noID)
    }

    /// Andere Bibliotheken mit derselben Kennung nennt die Rückfrage (#255).
    func testLibrariesSharingTheIDAreNamed() async throws {
        let parent = root.deletingLastPathComponent()
        // Die eigene Bibliothek („Studium“) trägt die Kennung auch, zählt aber nicht.
        let (model, id, _, _) = try await liveModel(libraryKey: { url in
            switch url.lastPathComponent {
            case "Kopie", "Studium", "Weg": .key("lib")
            case "Geladen": .unknown
            default: .none
            }
        })
        for name in ["Kopie", "Geladen", "Leer", "Weg"] {
            let other = parent.appendingPathComponent(name)
            try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
            let otherID = try XCTUnwrap(model.addLibrary(other))
            await wait(model, otherID, for: .ready)
        }
        // „Weg“ liegt im Papierkorb: nicht erreichbar, also ungeprüft, auch wenn ihre Kennung passte.
        let weg = try XCTUnwrap(model.libraries.first { $0.name == "Weg" }?.id)
        let trash = parent.appendingPathComponent(".Trash")
        try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
        try FileManager.default.moveItem(at: parent.appendingPathComponent("Weg"), to: trash.appendingPathComponent("Weg"))
        try XCTUnwrap(watchers.last).onChange()
        await eventually(within: 4, "Weg nicht erreichbar") {
            if case .unreachable = model.entry(weg)?.status { return true }
            return false
        }
        let shared = await model.sharing(library: id, key: "lib")
        XCTAssertEqual(shared, BackupSharing(shared: ["Kopie"], unchecked: ["Geladen", "Weg"]))
        let none = await model.sharing(library: id, key: "fremd")
        XCTAssertEqual(none, BackupSharing(shared: [], unchecked: ["Geladen", "Weg"]))
    }

    /// Ohne Begleitordner legt „Aus Sicherung wiederherstellen …“ ihn an und liest danach
    /// Stand und Sicherungen (#255).
    func testRestoringTheCompanionOpensWithCreateAndListsTheBackups() async throws {
        let (model, id, _, store) = try await liveModel(companion: false)
        await model.loadSync(id)
        XCTAssertTrue(model.withoutCompanion.contains(id))
        XCTAssertNil(model.backups[id])
        let earlier = LibraryBackup(date: "2026-12-01", library: "alt", path: "/b/2", size: 900, earlier: true)
        store.backupEntries = [earlier]
        let failure = await model.restoreCompanion(library: id)
        XCTAssertNil(failure)
        XCTAssertFalse(model.withoutCompanion.contains(id))
        XCTAssertEqual(model.backups[id], [earlier])
    }

    /// Ein Takt ohne Änderung liest den Stand nur, solange keiner gelesen ist, oder wenn
    /// eine Zeile in Quarantäne kam oder sich die Zahl wartender Logs geändert hat.
    func testATickReadsTheSyncStatusOnlyWhenNeeded() async throws {
        let (model, id, _, store) = try await liveModel(tick: .milliseconds(40))
        await eventually("erster Stand") { model.syncSnapshots[id] != nil }
        await eventually("Takte") { store.refreshCount >= 4 }
        XCTAssertEqual(store.syncCount, 1, "nichts Neues, kein weiteres Lesen")
        store.queueRefresh(MarkupRefreshResult(changed: 0, evicted: 0, quarantined: 1))
        await eventually("nach Quarantäne") { store.syncCount == 2 }
        // Ein Log wartet, im Takt danach nicht mehr: beide Wechsel lesen, dann ist Ruhe.
        store.queueRefresh(MarkupRefreshResult(changed: 0, evicted: 0, waiting: 1))
        await eventually("nach Warten und Ende des Wartens") { store.syncCount >= 4 }
        await settle()
        XCTAssertEqual(store.syncCount, 4)
        withExtendedLifetime(model) {}
    }

    /// In der App liest das Einlesen einer Bibliothek ihren Stand, ohne offenes Dokument.
    func testSyncIsReadAfterTheScan() async throws {
        try put("a.pdf")
        let store = FakeMarkupStore()
        store.sync = SyncSnapshot(devices: [device("ipad", silent: true)], quarantine: [])
        let model = LibraryModel(
            shelf: .success(shelf), catalog: CountingCatalog(), defaults: defaults,
            watch: { url, onChange in FakeWatcher(url: url, onChange: onChange) },
            downloads: downloads, openMarkups: { _, _, _ in store }, syncOnScan: true, tick: nil)
        let id = try await addedLibrary(model)
        await eventually("Stand nach dem Einlesen") { model.syncState(id) == .attention }
    }

    /// Ohne Begleitordner zeigt die Ansicht keine Geräte, sondern dass es noch keine gibt.
    func testSyncWithoutCompanionFolder() async throws {
        try put("a.pdf")
        let model = LibraryModel(
            shelf: .success(shelf), catalog: CountingCatalog(), defaults: defaults,
            watch: { url, onChange in FakeWatcher(url: url, onChange: onChange) },
            downloads: downloads, tick: nil)
        let id = try await addedLibrary(model)
        await model.loadSync(id)
        XCTAssertEqual(model.syncState(id), .noData)
        XCTAssertNil(model.syncSnapshots[id])
        XCTAssertEqual(model.syncState("unbekannt"), .unreachable)
    }

    /// Ohne Store gibt es nichts abzugleichen; eine Meldung im Begleitordner zeichnet neu,
    /// denn vielleicht gibt es jetzt einen Begleitordner.
    func testCompanionChangeWithoutStoreRedraws() async throws {
        try put("a.pdf")
        let catalog = CountingCatalog()
        let model = LibraryModel(
            shelf: .success(shelf), catalog: catalog, defaults: defaults,
            watch: { [weak self] url, onChange in
                let watcher = FakeWatcher(url: url, onChange: onChange)
                self?.watchers.append(watcher)
                return watcher
            },
            downloads: downloads, tick: nil)
        let id = try await addedLibrary(model)
        let revision = model.markupRevision
        try XCTUnwrap(watchers.last).onChange(companionOnly: true)
        await eventually("neu gezeichnet") { model.markupRevision == revision + 1 }
        XCTAssertEqual(catalog.scans, 1)
        XCTAssertEqual(model.entry(id)?.status, .ready)
    }

    /// Lässt sich der Store nicht öffnen, weil eine Datei noch in iCloud liegt, hebt das
    /// Nachsehen die Revision, damit offene Dokumente es erneut versuchen, auch wenn das
    /// System die Ankunft nicht meldet.
    func testStoreWaitingForADownloadIsTriedAgain() async throws {
        try put("a.pdf")
        let store = FakeMarkupStore()
        let arrived = Flag()
        let model = LibraryModel(
            shelf: .success(shelf), catalog: SimpleCatalog(), defaults: defaults,
            watch: { url, onChange in FakeWatcher(url: url, onChange: onChange) },
            downloads: downloads,
            openMarkups: { _, _, _ throws(MarkupFailure) in
                guard arrived.value else { throw .notDownloaded }
                return store
            },
            tick: nil, followUp: .milliseconds(50))
        let id = try await addedLibrary(model)
        let revision = model.markupRevision
        // Zwei Dokumente warten auf dasselbe Öffnen: Es zählt als ein Fehlschlag.
        let other = Task { try await model.markupStore(library: id, create: false) }
        do {
            _ = try await model.markupStore(library: id, create: false)
            XCTFail("Store trotz ausgelagerter Datei")
        } catch {
            XCTAssertEqual(error, .notDownloaded)
        }
        _ = try? await other.value
        XCTAssertEqual(model.openRetries[id], 1)
        await eventually("nachgesehen") { model.markupRevision == revision + 1 }

        // Scheitert es erneut und öffnet ein anderes Dokument den Store, bevor nachgesehen
        // wird, zeichnet das Nachsehen trotzdem neu: Das erste wartet sonst weiter.
        do {
            _ = try await model.markupStore(library: id, create: false)
            XCTFail("Store trotz ausgelagerter Datei")
        } catch {
            XCTAssertEqual(error, .notDownloaded)
        }
        arrived.value = true
        let opened = try await model.markupStore(library: id, create: false)
        XCTAssertTrue(opened === store)
        await eventually("neu gezeichnet trotz Store") { model.markupRevision == revision + 2 }
        XCTAssertEqual(store.refreshCount, 1)
        await settle()
        XCTAssertEqual(model.markupRevision, revision + 2, "danach kein weiteres Nachsehen")
    }

    /// Ohne Regal meldet das Modell den Grund und hat keine Bibliotheken.
    func testShelfFailureIsReported() {
        let model = LibraryModel(shelf: .failure(.newerFormat), catalog: SimpleCatalog(), defaults: defaults)
        XCTAssertEqual(model.shelfError, ShelfFailure.newerFormat.message)
        XCTAssertFalse(model.hasLibraries)
    }
}

/// Öffnet Stores der Markierungen langsam und zählt mit, wie viele zugleich laufen.
final class MarkupOpener: @unchecked Sendable {
    private let lock = NSLock()
    private var log: [Bool] = []
    private var running = 0
    private var most = 0
    private var exists = false

    var calls: [Bool] { lock.withLock { log } }
    var maxRunning: Int { lock.withLock { most } }

    func open(create: Bool) -> (any MarkupStore)? {
        lock.withLock {
            log.append(create)
            running += 1
            most = max(most, running)
        }
        Thread.sleep(forTimeInterval: 0.05)
        return lock.withLock {
            running -= 1
            guard exists || create else { return nil }
            exists = true
            return FakeMarkupStore()
        }
    }
}
