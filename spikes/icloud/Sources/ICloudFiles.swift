// Dateizugriff auf einen gewählten Ordner, wie ihn der Kern über das Foreign Trait
// `LibraryFiles` erwartet: auflisten, ab Position lesen, anhängen, Laden anstoßen.
// Lesen und Schreiben laufen über NSFileCoordinator, damit iCloud nicht mitten im
// Schreiben überträgt (docs/datenkonzept.md, Abschnitt 6.4).
import Foundation

/// Erfüllt `LibraryFiles` für einen Ordner in iCloud Drive.
///
/// Der Kern ruft die Methoden unter seinem eigenen Lock auf, deshalb ruft hier nichts
/// zurück in `AnnotateLibrary`.
final class ICloudFiles: LibraryFiles, @unchecked Sendable {
    /// Wurzel der Bibliothek, der vom Nutzer gewählte Ordner.
    let root: URL
    private let coordinator = NSFileCoordinator(filePresenter: nil)

    private static let keys: [URLResourceKey] = [
        .isDirectoryKey, .fileSizeKey, .nameKey, .ubiquitousItemDownloadingStatusKey,
    ]

    init(root: URL) {
        self.root = root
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
        if let coordinationError { throw Self.accessError(coordinationError, path: "") }
        if let listError { throw listError }
        return entries
    }

    /// Läuft den Ordner rekursiv ab und meldet je Datei Pfad, Größe und Zustand.
    ///
    /// Versteckte Namen bleiben außen vor, nur die `.icloud`-Platzhalter zählen: iOS und
    /// macOS melden eine ausgelagerte Datei entweder so oder mit echtem Namen und dem
    /// Downloadstatus `notDownloaded`. Beides ergibt denselben Eintrag.
    private static func walk(folder: URL) throws -> [FileEntry] {
        guard
            let enumerator = FileManager.default.enumerator(
                at: folder, includingPropertiesForKeys: keys,
                options: [.skipsPackageDescendants])
        else {
            throw FileAccessError.Io(detail: "Ordner lässt sich nicht auflisten")
        }
        let rootParts = folder.standardizedFileURL.pathComponents
        // Je Pfad ein Eintrag: ein echter Name gewinnt gegen seinen Platzhalter.
        var found: [String: FileEntry] = [:]
        for case let url as URL in enumerator {
            let values = try? url.resourceValues(forKeys: Set(keys))
            if values?.isDirectory == true { continue }
            let name = url.lastPathComponent
            let placeholder = realName(ofPlaceholder: name)
            if placeholder == nil, name.hasPrefix(".") { continue }
            var parts = url.standardizedFileURL.pathComponents
            guard parts.count > rootParts.count else { continue }
            if let real = placeholder {
                parts[parts.count - 1] = real
            }
            let path = parts.dropFirst(rootParts.count).joined(separator: "/")
            let entry = Self.entry(path: path, values: values, isPlaceholder: placeholder != nil)
            if let existing = found[path], existing.state == .local { continue }
            found[path] = entry
        }
        return found.values.sorted { $0.path < $1.path }
    }

    /// Baut einen Eintrag: Größe und Zustand aus dem Downloadstatus.
    private static func entry(path: String, values: URLResourceValues?, isPlaceholder: Bool)
        -> FileEntry
    {
        let state: FileState
        if isPlaceholder {
            state = .notDownloaded
        } else {
            switch values?.ubiquitousItemDownloadingStatus {
            case .some(.notDownloaded):
                state = .notDownloaded
            // Ohne Downloadstatus liegt die Datei nicht in iCloud: sie ist lokal.
            default:
                state = .local
            }
        }
        let size = state == .local ? UInt64(max(values?.fileSize ?? 0, 0)) : 0
        return FileEntry(path: path, size: size, state: state)
    }

    func readFrom(path: String, offset: UInt64) throws -> Data {
        let target = url(for: path)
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
        let folder = target.deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        } catch {
            throw Self.accessError(error as NSError, path: path)
        }
        if !FileManager.default.fileExists(atPath: target.path) {
            guard FileManager.default.createFile(atPath: target.path, contents: nil) else {
                throw FileAccessError.Io(detail: "\(path) lässt sich nicht anlegen")
            }
        }
        var writeError: NSError?
        var coordinationError: NSError?
        // .forMerging: eigene Zeilen anhängen, nichts von anderen überschreiben.
        coordinator.coordinate(
            writingItemAt: target, options: [.forMerging], error: &coordinationError
        ) { url in
            do {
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

    func startDownload(path: String) throws {
        do {
            try FileManager.default.startDownloadingUbiquitousItem(at: url(for: path))
        } catch {
            throw Self.accessError(error as NSError, path: path)
        }
    }

    /// Bildet die Fehler des Dateisystems auf die drei Fälle des Kerns ab.
    private static func accessError(_ error: NSError, path: String) -> FileAccessError {
        if error.domain == NSCocoaErrorDomain {
            switch error.code {
            case NSFileNoSuchFileError, NSFileReadNoSuchFileError:
                return .NotFound
            case NSUbiquitousFileUnavailableError, NSUbiquitousFileNotUploadedDueToQuotaError:
                return .NotDownloaded
            default:
                break
            }
        }
        if error.domain == NSPOSIXErrorDomain, error.code == Int(ENOENT) { return .NotFound }
        return .Io(detail: "\(path): \(error.localizedDescription)")
    }
}
