// Dateizugriff auf einen gewählten Ordner, wie ihn der Kern über das Foreign Trait
// `LibraryFiles` erwartet: auflisten, ab Position lesen, anhängen, Laden anstoßen.
// Lesen und Schreiben laufen über NSFileCoordinator, damit iCloud nicht mitten im
// Schreiben überträgt (docs/datenkonzept.md, Abschnitt 6.4).
import Foundation

/// Erfüllt `LibraryFiles` für einen Ordner in iCloud Drive.
///
/// Der Kern ruft die Methoden unter seinem eigenen Lock auf, deshalb ruft hier nichts
/// zurück in `AnnotateLibrary`. Ein Fehler wird nie verschluckt: Was sich nicht sicher
/// feststellen lässt, kommt als `Io` zurück und steht in der Oberfläche. Für einen Spike,
/// der messen soll, ist eine Fehlermeldung besser als eine lautlos falsche Zahl.
final class ICloudFiles: LibraryFiles, @unchecked Sendable {
    /// Wurzel der Bibliothek, der vom Nutzer gewählte Ordner.
    let root: URL
    private let coordinator: NSFileCoordinator

    private static let keys: [URLResourceKey] = [
        .isDirectoryKey, .fileSizeKey, .nameKey, .ubiquitousItemDownloadingStatusKey,
        .contentModificationDateKey,
    ]

    /// `presenter` ist der eigene Beobachter des Ordners. Er gehört dem Koordinator
    /// übergeben, sonst meldet er auch die eigenen Schreibvorgänge als Änderung und
    /// verfälscht die Frage, ob iCloud fremde Änderungen meldet.
    init(root: URL, presenter: NSFilePresenter?) {
        self.root = root
        self.coordinator = NSFileCoordinator(filePresenter: presenter)
    }

    /// Pfad relativ zur Wurzel, Teile mit `/`, zum URL im Ordner.
    private func url(for path: String) -> URL {
        path.split(separator: "/").reduce(root) { url, part in
            url.appendingPathComponent(String(part))
        }
    }

    /// Platzhalter einer ausgelagerten Datei heißen `.<name>.icloud`; der echte Name steckt darin.
    private static func realName(ofPlaceholder name: String) -> String? {
        guard name.hasPrefix("."), name.hasSuffix(".icloud"), name.count > ".icloud".count + 1
        else { return nil }
        return String(name.dropFirst().dropLast(".icloud".count))
    }

    /// Name des Platzhalters, der auf dem Mac statt der ausgelagerten Datei liegt.
    private static func placeholder(of url: URL) -> URL {
        url.deletingLastPathComponent()
            .appendingPathComponent(".\(url.lastPathComponent).icloud")
    }

    /// Ist ein Fehler ein „Datei gibt es nicht“?
    private static func isMissing(_ error: NSError) -> Bool {
        if error.domain == NSCocoaErrorDomain {
            return error.code == NSFileNoSuchFileError || error.code == NSFileReadNoSuchFileError
        }
        return error.domain == NSPOSIXErrorDomain && error.code == Int(ENOENT)
    }

    func list() throws -> [FileEntry] {
        var entries: [FileEntry] = []
        var listError: FileAccessError?
        var coordinationError: NSError?
        coordinator.coordinate(readingItemAt: root, options: [], error: &coordinationError) { url in
            do {
                entries = try Self.walk(folder: url)
            } catch let error as FileAccessError {
                listError = error
            } catch {
                listError = .Io(detail: "\(error)")
            }
        }
        if let coordinationError {
            throw Self.accessError(coordinationError, path: root.lastPathComponent)
        }
        if let listError { throw listError }
        return entries
    }

    /// Nur die Dateien unter `folder`; hier einfach aus der ganzen Liste gefiltert.
    func listFolder(folder: String) throws -> [FileEntry] {
        try list().filter { $0.path.hasPrefix(folder) }
    }

    /// Da, sobald eine Datei darunter liegt (#238).
    func folderExists(folder: String) throws -> Bool {
        try !listFolder(folder: folder).isEmpty
    }

    /// Läuft den Ordner rekursiv ab und meldet je Datei Pfad, Größe und Zustand.
    ///
    /// Versteckte Namen bleiben außen vor, nur die `.icloud`-Platzhalter zählen: iOS und
    /// macOS melden eine ausgelagerte Datei entweder so oder mit echtem Namen und dem
    /// Downloadstatus `notDownloaded`. Beides ergibt denselben Eintrag.
    private static func walk(folder: URL) throws -> [FileEntry] {
        var walkError: FileAccessError?
        guard
            let enumerator = FileManager.default.enumerator(
                at: folder, includingPropertiesForKeys: keys,
                options: [.skipsPackageDescendants],
                errorHandler: { url, error in
                    // Ein Unterordner, der sich nicht lesen lässt, darf nicht lautlos
                    // fehlen: sonst zeigt die Bibliothek zu wenig und niemand merkt es.
                    if walkError == nil {
                        walkError = .Io(detail: "\(url.lastPathComponent): \(error)")
                    }
                    return false
                })
        else {
            throw FileAccessError.Io(detail: "Ordner lässt sich nicht auflisten")
        }
        let rootParts = folder.standardizedFileURL.pathComponents
        // Je Pfad ein Eintrag: ein echter Name gewinnt gegen seinen Platzhalter.
        var found: [String: FileEntry] = [:]
        for case let url as URL in enumerator {
            let name = url.lastPathComponent
            let placeholderName = realName(ofPlaceholder: name)
            if placeholderName == nil, name.hasPrefix(".") {
                // Nicht nur überspringen, sondern auch nicht hineinlaufen: Sonst stünden
                // die Dateien aus .git/ oder .Trash/ in der Bibliothek.
                enumerator.skipDescendants()
                continue
            }
            let values: URLResourceValues
            do {
                values = try url.resourceValues(forKeys: Set(keys))
            } catch let error as NSError {
                // Zwischendurch verschwunden: überspringen. Alles andere ist ein Fehler,
                // denn ohne Werte wären Zustand und Größe geraten.
                if isMissing(error) { continue }
                throw FileAccessError.Io(detail: "\(name): \(error.localizedDescription)")
            }
            if values.isDirectory == true { continue }
            var parts = url.standardizedFileURL.pathComponents
            guard parts.count > rootParts.count else { continue }
            if let real = placeholderName {
                parts[parts.count - 1] = real
            }
            let path = parts.dropFirst(rootParts.count).joined(separator: "/")
            if let existing = found[path], existing.state == .local { continue }
            found[path] = try entry(
                path: path, url: url, values: values, isPlaceholder: placeholderName != nil)
        }
        if let walkError { throw walkError }
        return found.values.sorted { $0.path < $1.path }
    }

    /// Baut einen Eintrag: Größe und Zustand aus dem Downloadstatus.
    private static func entry(
        path: String, url: URL, values: URLResourceValues, isPlaceholder: Bool
    ) throws -> FileEntry {
        let state: FileState
        if isPlaceholder {
            state = .notDownloaded
        } else {
            switch values.ubiquitousItemDownloadingStatus {
            case .some(.notDownloaded):
                state = .notDownloaded
            // `.current` und `.downloaded` sind beide lesbar; `.downloaded` heißt nur, dass
            // in der Cloud eine neuere Fassung liegt. Ohne Status liegt die Datei nicht in
            // iCloud und ist damit lokal.
            default:
                state = .local
            }
        }
        let modified = Self.milliseconds(values.contentModificationDate)
        guard state == .local else {
            return FileEntry(path: path, size: 0, modified: modified, state: state)
        }
        guard let size = try size(of: url, values: values) else {
            throw FileAccessError.Io(detail: "\(path): Größe nicht feststellbar")
        }
        return FileEntry(path: path, size: size, modified: modified, state: .local)
    }

    /// Änderungszeit in Millisekunden seit 1970, `0` wenn das System keine meldet.
    private static func milliseconds(_ date: Date?) -> UInt64 {
        guard let date else { return 0 }
        return UInt64(max(date.timeIntervalSince1970 * 1000, 0))
    }

    /// Größe einer lokalen Datei. `nil` heißt: nicht feststellbar, also ein Fehler.
    private static func size(of url: URL, values: URLResourceValues) throws -> UInt64? {
        if let size = values.fileSize { return UInt64(max(size, 0)) }
        // Manche Dateisysteme liefern fileSizeKey nicht; raten darf der Spike nicht.
        let attributes = try? FileManager.default.attributesOfItem(atPath: url.path)
        guard let size = attributes?[.size] as? NSNumber else { return nil }
        return size.uint64Value
    }

    /// Liegt von der Datei nur der Platzhalter da?
    ///
    /// Ein koordinierter Lesezugriff auf eine ausgelagerte Datei wartet, bis iCloud sie
    /// geliefert hat, ohne Zeitgrenze und hier unter dem Lock des Kerns. Deshalb wird das
    /// vorher geprüft und als `NotDownloaded` gemeldet: Der Kern stößt dann das Laden an
    /// und fragt beim nächsten Durchlauf wieder.
    private static func isEvicted(_ url: URL) -> Bool {
        if let values = try? url.resourceValues(forKeys: [.ubiquitousItemDownloadingStatusKey]),
            values.ubiquitousItemDownloadingStatus == .notDownloaded
        {
            return true
        }
        if FileManager.default.fileExists(atPath: url.path) { return false }
        return FileManager.default.fileExists(atPath: placeholder(of: url).path)
    }

    func readFrom(path: String, offset: UInt64) throws -> Data {
        let target = url(for: path)
        if Self.isEvicted(target) { throw FileAccessError.NotDownloaded }
        var result: Data?
        var readError: NSError?
        var coordinationError: NSError?
        coordinator.coordinate(
            readingItemAt: target, options: [.withoutChanges], error: &coordinationError
        ) { url in
            do {
                let handle = try FileHandle(forReadingFrom: url)
                defer { try? handle.close() }
                try handle.seek(toOffset: offset)
                result = try handle.readToEnd() ?? Data()
            } catch {
                readError = error as NSError
            }
        }
        if let coordinationError { throw Self.accessError(coordinationError, path: path) }
        if let readError { throw Self.accessError(readError, path: path) }
        return result ?? Data()
    }

    func append(path: String, data: Data) throws {
        let target = url(for: path)
        var writeError: NSError?
        var coordinationError: NSError?
        // .forMerging: eigene Zeilen anhängen, nichts von anderen überschreiben. Anlegen
        // geschieht innerhalb der Koordination, damit zwei Geräte sich nicht überschneiden.
        coordinator.coordinate(
            writingItemAt: target, options: [.forMerging], error: &coordinationError
        ) { url in
            do {
                try FileManager.default.createDirectory(
                    at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                if !FileManager.default.fileExists(atPath: url.path) {
                    guard FileManager.default.createFile(atPath: url.path, contents: nil) else {
                        writeError = NSError(
                            domain: NSCocoaErrorDomain, code: NSFileWriteUnknownError,
                            userInfo: [NSLocalizedDescriptionKey: "Datei lässt sich nicht anlegen"])
                        return
                    }
                }
                let handle = try FileHandle(forWritingTo: url)
                defer { try? handle.close() }
                try handle.seekToEnd()
                try handle.write(contentsOf: data)
                // Vor der Rückkehr auf der Platte (docs/datenkonzept.md, Abschnitt 6.4).
                try handle.synchronize()
            } catch {
                writeError = error as NSError
            }
        }
        if let coordinationError { throw Self.accessError(coordinationError, path: path) }
        if let writeError { throw Self.accessError(writeError, path: path) }
    }

    /// Legt die Datei nur an, wenn dort nichts liegt, auch kein Platzhalter (#157).
    /// `.withoutOverwriting` öffnet mit `O_EXCL`, so legt von zwei Aufrufen nur einer an.
    func createNew(path: String, data: Data) throws -> Bool {
        let target = url(for: path)
        var created = false
        var writeError: NSError?
        var coordinationError: NSError?
        coordinator.coordinate(
            writingItemAt: target, options: [.forMerging], error: &coordinationError
        ) { url in
            if FileManager.default.fileExists(atPath: Self.placeholder(of: url).path) { return }
            do {
                try FileManager.default.createDirectory(
                    at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: [.withoutOverwriting])
                let handle = try FileHandle(forWritingTo: url)
                defer { try? handle.close() }
                // Vor der Rückkehr auf der Platte (docs/datenkonzept.md, Abschnitt 6.4).
                try handle.synchronize()
                created = true
            } catch let error as NSError
                where error.domain == NSCocoaErrorDomain && error.code == NSFileWriteFileExistsError
            {
                created = false
            } catch {
                writeError = error as NSError
            }
        }
        if let coordinationError { throw Self.accessError(coordinationError, path: path) }
        if let writeError { throw Self.accessError(writeError, path: path) }
        return created
    }

    /// Ersetzt den ganzen Inhalt (Geräteeintrag, #36): `.atomic` schreibt erst eine
    /// temporäre Datei und setzt sie dann an ihren Platz.
    func replace(path: String, data: Data) throws {
        let target = url(for: path)
        var writeError: NSError?
        var coordinationError: NSError?
        coordinator.coordinate(
            writingItemAt: target, options: [.forReplacing], error: &coordinationError
        ) { url in
            do {
                try FileManager.default.createDirectory(
                    at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: [.atomic])
            } catch {
                writeError = error as NSError
            }
        }
        if let coordinationError { throw Self.accessError(coordinationError, path: path) }
        if let writeError { throw Self.accessError(writeError, path: path) }
    }

    /// Löscht die Datei samt Platzhalter, koordiniert mit `.forDeleting` (#186).
    func remove(path: String) throws -> Bool {
        // Nur innerhalb der Bibliothek, wie in der App.
        let parts = path.split(separator: "/", omittingEmptySubsequences: false)
        guard !path.isEmpty, !path.hasPrefix("/"), !parts.contains(where: { $0.isEmpty || $0 == "." || $0 == ".." }) else {
            throw FileAccessError.Io(detail: "\(path) ist kein Pfad in der Bibliothek")
        }
        let target = url(for: path)
        // Kein Symlink auf einen Ordner auf dem Weg: Er könnte aus der Bibliothek führen.
        let expected = parts.dropLast().reduce(root.standardizedFileURL.resolvingSymlinksInPath()) {
            $0.appendingPathComponent(String($1))
        }
        let folder = target.deletingLastPathComponent().standardizedFileURL.resolvingSymlinksInPath()
        if FileManager.default.fileExists(atPath: folder.path), folder.pathComponents != expected.pathComponents {
            throw FileAccessError.Io(detail: "\(path) liegt hinter einem Link")
        }
        var removed = false
        var writeError: NSError?
        var coordinationError: NSError?
        coordinator.coordinate(
            writingItemAt: target, options: [.forDeleting], error: &coordinationError
        ) { url in
            for item in [url, Self.placeholder(of: url)] {
                var isFolder: ObjCBool = false
                guard FileManager.default.fileExists(atPath: item.path, isDirectory: &isFolder) else {
                    continue
                }
                // Ordner bleiben stehen, wie in der App.
                if isFolder.boolValue {
                    writeError = NSError(
                        domain: NSCocoaErrorDomain, code: NSFileWriteUnknownError,
                        userInfo: [NSLocalizedDescriptionKey: "\(item.lastPathComponent) ist ein Ordner"])
                    return
                }
                do {
                    try FileManager.default.removeItem(at: item)
                    removed = true
                } catch {
                    writeError = error as NSError
                }
            }
        }
        if let coordinationError { throw Self.accessError(coordinationError, path: path) }
        if let writeError { throw Self.accessError(writeError, path: path) }
        return removed
    }

    func startDownload(path: String) throws {
        do {
            try FileManager.default.startDownloadingUbiquitousItem(at: url(for: path))
        } catch {
            throw Self.accessError(error as NSError, path: path)
        }
    }

    /// Bildet die Fehler des Dateisystems auf die drei Fälle des Kerns ab.
    private static func accessError(_ error: NSError, path: String) -> FileAccessError {
        if error.domain == NSCocoaErrorDomain,
            error.code == NSUbiquitousFileUnavailableError
                || error.code == NSUbiquitousFileNotUploadedDueToQuotaError
        {
            return .NotDownloaded
        }
        if isMissing(error) { return .NotFound }
        return .Io(detail: "\(path): \(error.localizedDescription)")
    }
}
