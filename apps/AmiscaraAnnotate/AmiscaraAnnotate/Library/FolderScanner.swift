// Liest einen Bibliotheksordner ein, ohne den Kern: Pfad, Größe, Änderungsdatum und ob
// die Datei auf dem Gerät liegt (docs/app.md, Abschnitt „Bibliothek“). Bewusst ohne
// NSFileCoordinator: gelesen werden nur Metadaten, kein Inhalt; den Inhalt liest
// `LibraryFileReader` koordiniert. Auch der Kern listet über diesen Scanner, für die Logs
// nur ihren Ordner.
import Foundation

/// Eine Datei des Ordners, Pfad relativ zur Wurzel, Teile mit `/`.
struct ScannedFile: Equatable, Sendable {
    let path: String
    /// Größe in Bytes, 0 solange die Datei nicht geladen ist.
    let size: UInt64
    /// Letzte Änderung in Millisekunden seit 1970, 0 wenn unbekannt.
    let modifiedMs: UInt64
    /// Liegt der Inhalt auf dem Gerät? Sonst nur der Platzhalter aus iCloud, vielleicht
    /// schon im Laden.
    let availability: FileAvailability

    var isLocal: Bool { availability == .local }
}

/// Fehler beim Einlesen. Lieber ein Fehler als eine Bibliothek, der still etwas fehlt.
enum FolderScanError: Error, Equatable {
    /// Ein Ordner lässt sich nicht lesen.
    case unreadable(String)
    /// Von einer lokalen Datei ist die Größe nicht feststellbar.
    case unknownSize(String)
}

enum FolderScanner {
    private static let keys: [URLResourceKey] = [
        .isDirectoryKey, .fileSizeKey, .contentModificationDateKey,
        .ubiquitousItemDownloadingStatusKey, .ubiquitousItemIsDownloadingKey, .isSymbolicLinkKey,
    ]

    /// Läuft `root` rekursiv ab und liefert alle Dateien, nach Pfad sortiert.
    ///
    /// Versteckte Namen bleiben außen vor und werden nicht betreten, außer den
    /// Platzhaltern `.<name>.icloud` einer ausgelagerten Datei: sie zählen als `<name>`,
    /// nicht geladen. Liegt der echte Name daneben, gewinnt er. Blockiert, also nicht auf
    /// dem Main Actor aufrufen.
    nonisolated static func scan(root: URL) throws(FolderScanError) -> [ScannedFile] {
        var walkError: FolderScanError?
        guard
            let enumerator = FileManager.default.enumerator(
                at: root, includingPropertiesForKeys: keys, options: [.skipsPackageDescendants],
                errorHandler: { url, error in
                    // Ein Unterordner, der sich nicht lesen lässt, darf nicht still fehlen.
                    if walkError == nil {
                        walkError = .unreadable("\(url.lastPathComponent): \(error.localizedDescription)")
                    }
                    return false
                })
        else {
            throw .unreadable(root.lastPathComponent)
        }
        let rootParts = root.standardizedFileURL.resolvingSymlinksInPath().pathComponents
        var found: [String: ScannedFile] = [:]
        for case let url as URL in enumerator {
            let name = url.lastPathComponent
            let placeholderName = realName(ofPlaceholder: name)
            if placeholderName == nil, name.hasPrefix(".") {
                // Nicht hineinlaufen: sonst stünden Dateien aus .git/ oder .Trash/ da.
                enumerator.skipDescendants()
                continue
            }
            var values: URLResourceValues
            do {
                values = try url.resourceValues(forKeys: Set(keys))
            } catch {
                // Zwischen Auflisten und Lesen verschwunden: überspringen. Alles andere ist
                // ein Fehler, denn ohne Werte wären Zustand und Größe geraten.
                if isMissing(error as NSError) { continue }
                throw .unreadable("\(name): \(error.localizedDescription)")
            }
            if values.isSymbolicLink == true {
                // Größe, Datum und Art kommen vom Ziel; ein toter Link ist keine Datei.
                // `fileExists` folgt dem Link: ohne Ziel ist er tot.
                guard FileManager.default.fileExists(atPath: url.path),
                    let target = try? url.resolvingSymlinksInPath().resourceValues(forKeys: Set(keys))
                else { continue }
                values = target
            }
            if values.isDirectory == true { continue }
            // Nur der Ordner wird aufgelöst (/var und /private/var), nicht die Datei selbst:
            // ein Symlink in der Bibliothek steht unter seinem eigenen Namen.
            var parts = url.deletingLastPathComponent().standardizedFileURL
                .resolvingSymlinksInPath().appendingPathComponent(name).pathComponents
            guard parts.count > rootParts.count, Array(parts.prefix(rootParts.count)) == rootParts
            else { continue }
            if let real = placeholderName { parts[parts.count - 1] = real }
            let path = parts.dropFirst(rootParts.count).joined(separator: "/")
            // Der echte Name gewinnt gegen den Platzhalter, in welcher Reihenfolge auch immer.
            if found[path] != nil, placeholderName != nil { continue }
            found[path] = try file(
                path: path, url: url, values: values, isPlaceholder: placeholderName != nil)
        }
        if let walkError { throw walkError }
        return found.values.sorted { $0.path < $1.path }
    }

    private static func file(
        path: String, url: URL, values: URLResourceValues, isPlaceholder: Bool
    ) throws(FolderScanError) -> ScannedFile {
        let modifiedMs = values.contentModificationDate.map(milliseconds) ?? 0
        // `.current` und `.downloaded` sind lesbar, ohne Status liegt die Datei nicht in
        // iCloud und ist lokal. Ein Platzhalter `.icloud` sagt nichts über das Laden und
        // zählt immer als nicht geladen.
        if isPlaceholder || values.ubiquitousItemDownloadingStatus == .notDownloaded {
            let downloading = !isPlaceholder && values.ubiquitousItemIsDownloading == true
            return ScannedFile(
                path: path, size: 0, modifiedMs: modifiedMs,
                availability: downloading ? .downloading : .notDownloaded)
        }
        guard let size = values.fileSize else { throw .unknownSize(path) }
        return ScannedFile(
            path: path, size: UInt64(max(size, 0)), modifiedMs: modifiedMs, availability: .local)
    }

    /// Millisekunden seit 1970, vor 1970 als 0.
    static func milliseconds(_ date: Date) -> UInt64 {
        let value = (date.timeIntervalSince1970 * 1000).rounded()
        return value > 0 ? UInt64(value) : 0
    }

    private static func isMissing(_ error: NSError) -> Bool {
        if error.domain == NSCocoaErrorDomain {
            return error.code == NSFileNoSuchFileError || error.code == NSFileReadNoSuchFileError
        }
        return error.domain == NSPOSIXErrorDomain && error.code == Int(ENOENT)
    }

    /// Platzhalter einer ausgelagerten Datei heißen `.<name>.icloud`.
    static func realName(ofPlaceholder name: String) -> String? {
        guard name.hasPrefix("."), name.hasSuffix(".icloud"), name.count > ".icloud".count + 1
        else { return nil }
        return String(name.dropFirst().dropLast(".icloud".count))
    }
}
