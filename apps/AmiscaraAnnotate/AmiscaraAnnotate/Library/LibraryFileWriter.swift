// Anhängen an Dateien der Bibliothek, exklusives Anlegen und ganzes Ersetzen für den Kern
// (docs/datenkonzept.md, Abschnitt 6.4; docs/store.md, „Pflichten der Hülle“): koordiniert,
// anhängen, neu anlegen oder eine Datei ganz ersetzen, und erst zurück, wenn die Bytes auf der Platte stehen. Ohne andere Typen der App, weil der Swift-Probelauf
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
        _ = try coordinated(url) { url throws(LibraryWriteError) in
            try write(data, to: url, exclusive: false)
        }
    }

    /// Legt die Datei `url` mit `data` samt fehlender Ordner an, aber nur, wenn dort noch
    /// nichts liegt, auch kein Platzhalter einer ausgelagerten iCloud-Datei (`.<name>.icloud`).
    /// `true`, wenn dieser Aufruf sie angelegt hat, mit den Bytes auf der Platte wie bei
    /// `append`; `false`, wenn schon etwas da war, dann ist nichts geschrieben. `O_EXCL`
    /// entscheidet, wer von zwei gleichzeitigen Aufrufen anlegt (#157).
    static func createNew(url: URL, data: Data) throws(LibraryWriteError) -> Bool {
        try coordinated(url) { url throws(LibraryWriteError) in
            let placeholder = url.deletingLastPathComponent()
                .appendingPathComponent(".\(url.lastPathComponent).icloud")
            if FileManager.default.fileExists(atPath: placeholder.path) { return false }
            return try write(data, to: url, exclusive: true)
        }
    }

    /// Ersetzt den ganzen Inhalt der Datei `url` durch `data`, legt sie samt fehlender Ordner
    /// an, auch über einer ausgelagerten iCloud-Datei (#36). Leser sehen nie ein Stück: Die
    /// Bytes gehen erst in `.<name>.tmp-<pid>` im selben Ordner, mit `F_FULLFSYNC` auf die
    /// Platte, und `rename(2)` setzt die Datei an ihren Platz; danach wird der Ordner gesichert.
    /// Koordiniert mit `.forReplacing`. Die neue Datei bekommt die Rechte der alten, damit
    /// eine private privat bleibt; eine schreibgeschützte wird nicht ersetzt. Nur für den
    /// Geräteeintrag, die Dateien des Live-Exports (#43) und ein PDF, in das das Einbett-Gerät
    /// einbettet (#47), nie für ein Log.
    static func replace(url: URL, data: Data) throws(LibraryWriteError) {
        _ = try coordinated(url, options: .forReplacing) { url throws(LibraryWriteError) in
            var before = stat()
            let existing = stat(url.path, &before) == 0
            if existing, before.st_mode & 0o222 == 0 {
                throw LibraryWriteError(description: "\(url.lastPathComponent) ist schreibgeschützt")
            }
            let folder = url.deletingLastPathComponent()
            let created = try makeFolders(folder)
            let temporary = folder.appendingPathComponent(
                ".\(url.lastPathComponent).tmp-\(ProcessInfo.processInfo.processIdentifier)")
            unlink(temporary.path)
            do throws(LibraryWriteError) {
                try write(data, to: temporary, exclusive: true)
                if existing, chmod(temporary.path, before.st_mode & 0o7777) != 0 {
                    throw failure("mit den alten Rechten versehen", temporary)
                }
                guard rename(temporary.path, url.path) == 0 else { throw failure("ersetzen", url) }
            } catch {
                unlink(temporary.path)
                throw error
            }
            try syncFolder(folder)
            for made in created { try syncFolder(made.deletingLastPathComponent()) }
            return true
        }
    }

    /// Löscht die Datei `url`, eine ausgelagerte iCloud-Datei samt Platzhalter
    /// (`.<name>.icloud`), und sichert danach den Ordner, damit das Löschen einen Absturz
    /// übersteht (#186). Ordner bleiben stehen. `true`, wenn dieser Aufruf etwas gelöscht
    /// hat; `false`, wenn dort nichts lag. Koordiniert mit `.forDeleting`, so dass iCloud die
    /// Löschung als solche weitergibt. Nur für eigene Konfliktkopien und den verdichteten
    /// Stand einer früheren Gerätekennung.
    static func remove(url: URL) throws(LibraryWriteError) -> Bool {
        try coordinated(url, options: .forDeleting) { url throws(LibraryWriteError) in
            let folder = url.deletingLastPathComponent()
            let placeholder = folder.appendingPathComponent(".\(url.lastPathComponent).icloud")
            var removed = false
            for target in [url, placeholder] {
                var isFolder: ObjCBool = false
                guard FileManager.default.fileExists(atPath: target.path, isDirectory: &isFolder) else {
                    continue
                }
                if isFolder.boolValue {
                    throw LibraryWriteError(description: "\(target.lastPathComponent) ist ein Ordner")
                }
                do {
                    try FileManager.default.removeItem(at: target)
                    removed = true
                } catch CocoaError.fileNoSuchFile {
                    // Inzwischen von anderer Seite gelöscht.
                } catch {
                    throw LibraryWriteError(
                        description: "\(target.lastPathComponent) nicht gelöscht: \(error.localizedDescription)")
                }
            }
            if removed { try syncFolder(folder) }
            return removed
        }
    }

    /// Die Datei `path` (relativ, Teile mit `/`) unter `root`, wenn `remove` sie löschen oder
    /// `createNew` sie anlegen darf: kein leerer, absoluter oder zurückführender Pfad und kein
    /// Symlink auf einen Ordner auf dem Weg, der aus der Bibliothek führen könnte (#186, #58).
    static func removableURL(root: URL, path: String) throws(LibraryWriteError) -> URL {
        let parts = path.split(separator: "/", omittingEmptySubsequences: false)
        guard !path.isEmpty, !path.hasPrefix("/"), !parts.contains(where: { $0.isEmpty || $0 == "." || $0 == ".." }) else {
            throw LibraryWriteError(description: "\(path) ist kein Pfad in der Bibliothek")
        }
        let target = parts.reduce(root) { $0.appendingPathComponent(String($1)) }
        let resolvedRoot = root.standardizedFileURL.resolvingSymlinksInPath()
        // Der tiefste Ordner auf dem Weg, den es schon gibt: Fehlt der Geräteordner, legt
        // `createNew` ihn in diesem an, also darf auch er nicht hinter einem Link liegen.
        let folders = parts.dropLast()
        for depth in stride(from: folders.count, through: 1, by: -1) {
            let prefix = folders.prefix(depth)
            let folder = prefix.reduce(root) { $0.appendingPathComponent(String($1)) }
            guard FileManager.default.fileExists(atPath: folder.path) else { continue }
            let expected = prefix.reduce(resolvedRoot) { $0.appendingPathComponent(String($1)) }
            if folder.standardizedFileURL.resolvingSymlinksInPath().pathComponents != expected.pathComponents {
                throw LibraryWriteError(description: "\(path) liegt hinter einem Link")
            }
            break
        }
        return target
    }

    /// Führt `body` koordiniert aus, ohne Angabe mit `.forMerging`.
    private static func coordinated(
        _ url: URL, options: NSFileCoordinator.WritingOptions = .forMerging,
        _ body: (URL) throws(LibraryWriteError) -> Bool
    ) throws(LibraryWriteError) -> Bool {
        var coordinationError: NSError?
        var failure: LibraryWriteError?
        var result = false
        NSFileCoordinator(filePresenter: nil).coordinate(
            writingItemAt: url, options: options, error: &coordinationError
        ) { url in
            do throws(LibraryWriteError) {
                result = try body(url)
            } catch {
                failure = error
            }
        }
        if let coordinationError {
            throw LibraryWriteError(description: coordinationError.localizedDescription)
        }
        if let failure { throw failure }
        return result
    }

    /// Schreibt `data`: angehängt, oder mit `exclusive` nur in eine neue Datei. `false` nur,
    /// wenn `exclusive` die Datei schon vorfand.
    @discardableResult
    private static func write(_ data: Data, to url: URL, exclusive: Bool) throws(LibraryWriteError) -> Bool {
        let folder = url.deletingLastPathComponent()
        let created = try makeFolders(folder)
        let isNew = exclusive || !FileManager.default.fileExists(atPath: url.path)
        let flags = exclusive
            ? O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC
            : O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC
        let fd = open(url.path, flags, 0o644)
        if fd < 0, exclusive, errno == EEXIST {
            // Neue Ordner dieses Aufrufs trotzdem sichern: Der Gewinner fand sie vielleicht
            // schon vor und sichert nur seine eigenen.
            for made in created { try syncFolder(made.deletingLastPathComponent()) }
            return false
        }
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
        return true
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
