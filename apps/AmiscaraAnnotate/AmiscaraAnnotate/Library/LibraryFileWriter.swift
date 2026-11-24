// Anhängen an Dateien der Bibliothek für den Kern (docs/datenkonzept.md, Abschnitt 6.4;
// docs/store.md, „Pflichten der Hülle“): koordiniert, nur anhängen, und erst zurück,
// wenn die Bytes auf der Platte stehen. Ohne andere Typen der App, weil der Swift-Probelauf
// (scripts/ffi-smoke.sh) die Datei mitkompiliert.
import Foundation

/// Warum sich nichts anhängen ließ.
struct LibraryWriteError: Error, Equatable, CustomStringConvertible {
    let description: String
}

enum LibraryFileWriter {
    /// Hängt `data` an die Datei `url` an, legt sie samt fehlender Ordner an und kehrt erst
    /// zurück, wenn die Bytes auf der Platte stehen (`F_FULLFSYNC`, wo das Dateisystem es
    /// nicht kann `fsync`). Bei einer neuen Datei auch ihren Ordner und den Ordner über jedem
    /// dafür neu angelegten, damit der Eintrag einen Absturz übersteht. Läuft über
    /// `NSFileCoordinator` mit `.forMerging`, damit iCloud und andere Programme mit
    /// Dateikoordination nicht zugleich schreiben.
    static func append(url: URL, data: Data) throws(LibraryWriteError) {
        var coordinationError: NSError?
        var failure: LibraryWriteError?
        NSFileCoordinator(filePresenter: nil).coordinate(
            writingItemAt: url, options: .forMerging, error: &coordinationError
        ) { url in
            do throws(LibraryWriteError) {
                try write(data, to: url)
            } catch {
                failure = error
            }
        }
        if let coordinationError {
            throw LibraryWriteError(description: coordinationError.localizedDescription)
        }
        if let failure { throw failure }
    }

    private static func write(_ data: Data, to url: URL) throws(LibraryWriteError) {
        let folder = url.deletingLastPathComponent()
        let created = try makeFolders(folder)
        let isNew = !FileManager.default.fileExists(atPath: url.path)
        let fd = open(url.path, O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC, 0o644)
        guard fd >= 0 else { throw failure("öffnen", url) }
        var closed = false
        defer { if !closed { close(fd) } }
        let writeError = data.withUnsafeBytes { (buffer: UnsafeRawBufferPointer) -> LibraryWriteError? in
            guard var pointer = buffer.baseAddress else { return nil }
            var left = buffer.count
            while left > 0 {
                let written = Darwin.write(fd, pointer, left)
                if written < 0 {
                    if errno == EINTR { continue }
                    return failure("schreiben", url)
                }
                left -= written
                pointer += written
            }
            return nil
        }
        if let writeError { throw writeError }
        try sync(fd, url)
        closed = true
        guard close(fd) == 0 else { throw failure("schließen", url) }
        if isNew {
            // Der neue Eintrag im Ordner, und jeder neue Ordner im Ordner darüber.
            try syncFolder(folder)
            for made in created { try syncFolder(made.deletingLastPathComponent()) }
        }
    }

    /// Legt fehlende Ordner an und gibt sie zurück, der äußerste zuerst.
    private static func makeFolders(_ folder: URL) throws(LibraryWriteError) -> [URL] {
        var missing: [URL] = []
        var current = folder.standardizedFileURL
        while !FileManager.default.fileExists(atPath: current.path), current.path != "/" {
            missing.insert(current, at: 0)
            current = current.deletingLastPathComponent()
        }
        guard !missing.isEmpty else { return [] }
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        } catch {
            throw LibraryWriteError(description: "Ordner \(folder.path) nicht angelegt: \(error.localizedDescription)")
        }
        return missing
    }

    private static func sync(_ fd: Int32, _ url: URL) throws(LibraryWriteError) {
        // Nicht jedes Dateisystem kann F_FULLFSYNC (etwa Netzlaufwerke); dann fsync.
        if fcntl(fd, F_FULLFSYNC) == 0 { return }
        guard fsync(fd) == 0 else { throw failure("auf die Platte bringen", url) }
    }

    private static func syncFolder(_ folder: URL) throws(LibraryWriteError) {
        let fd = open(folder.path, O_RDONLY | O_CLOEXEC)
        guard fd >= 0 else { throw failure("öffnen", folder) }
        defer { close(fd) }
        try sync(fd, folder)
    }

    private static func failure(_ action: String, _ url: URL) -> LibraryWriteError {
        LibraryWriteError(description: "\(url.lastPathComponent) nicht \(action): \(String(cString: strerror(errno)))")
    }
}
