// Lesen von Dateien der Bibliothek für den Kern (docs/datenkonzept.md, Abschnitt 6.4;
// docs/store.md, „Pflichten der Hülle“): koordiniert und nie wartend auf iCloud. Eine
// ausgelagerte Datei wird nicht gelesen, sondern als nicht geladen gemeldet; der Kern stößt
// dann ihr Laden an und liest sie beim nächsten Abgleich. Ohne andere Typen der App, weil
// der Swift-Probelauf (scripts/ffi-smoke.sh) die Datei mitkompiliert.
import Foundation

/// Warum sich nichts lesen ließ.
enum LibraryReadError: Error, Equatable {
    /// Unter dem Pfad liegt keine Datei.
    case notFound
    /// Die Datei liegt nur als Platzhalter auf dem Gerät, ihr Inhalt ist in iCloud.
    case notDownloaded
    /// Jeder andere Fehler, mit Grund.
    case failed(String)
}

enum LibraryFileReader {
    /// Ladezustand der Datei in iCloud, nil außerhalb von iCloud.
    typealias DownloadStatus = @Sendable (URL) -> URLUbiquitousItemDownloadingStatus?

    /// Der Ladezustand laut System, frisch gelesen und nicht aus dem Zwischenspeicher der URL.
    static let systemStatus: DownloadStatus = { url in
        var url = url
        url.removeAllCachedResourceValues()
        return try? url.resourceValues(forKeys: [.ubiquitousItemDownloadingStatusKey])
            .ubiquitousItemDownloadingStatus
    }

    /// Liest die Datei `url` ab `offset` bis zum Ende; ab dem Ende oder dahinter leer.
    ///
    /// Liegt statt der Datei nur ihr Platzhalter `.<name>.icloud` daneben oder meldet
    /// `status` sie als nicht geladen, kommt `notDownloaded`, ohne zu lesen: Ein
    /// koordiniertes Lesen würde sonst warten, bis iCloud sie liefert, offline unbegrenzt.
    /// Gelesen wird über `NSFileCoordinator` mit `.withoutChanges`, damit ein anderes
    /// Programm mit Dateikoordination nicht gerade mitten in einer Zeile schreibt.
    /// Blockiert, also nicht auf dem Main Actor aufrufen.
    static func read(url: URL, from offset: UInt64, status: DownloadStatus = systemStatus)
        throws(LibraryReadError) -> Data
    {
        guard FileManager.default.fileExists(atPath: url.path) else {
            let placeholder = url.deletingLastPathComponent()
                .appendingPathComponent(".\(url.lastPathComponent).icloud")
            if FileManager.default.fileExists(atPath: placeholder.path) { throw .notDownloaded }
            throw .notFound
        }
        if status(url) == .notDownloaded { throw .notDownloaded }
        var coordinationError: NSError?
        var result: Result<Data, LibraryReadError> = .failure(.failed("nicht gelesen"))
        NSFileCoordinator(filePresenter: nil).coordinate(
            readingItemAt: url, options: .withoutChanges, error: &coordinationError
        ) { url in
            result = plainRead(url, from: offset)
        }
        if let coordinationError {
            if isMissing(coordinationError) { throw .notFound }
            throw .failed(coordinationError.localizedDescription)
        }
        return try result.get()
    }

    /// Ob unter `url` ein Ordner liegt, ohne ihn abzulaufen und ohne Koordination; ein Link auf
    /// einen Ordner zählt, eine Datei nicht. Für den Begleitordner vor jedem Schreiben (#238):
    /// Fehlt die Wurzel, etwa auf einem ausgehängten Laufwerk, ist er nicht da.
    static func folderExists(url: URL) -> Bool {
        var isFolder: ObjCBool = false
        return FileManager.default.fileExists(atPath: url.path, isDirectory: &isFolder) && isFolder.boolValue
    }

    private static func plainRead(_ url: URL, from offset: UInt64) -> Result<Data, LibraryReadError> {
        do {
            let handle = try FileHandle(forReadingFrom: url)
            defer { try? handle.close() }
            let end = try handle.seekToEnd()
            guard offset < end else { return .success(Data()) }
            try handle.seek(toOffset: offset)
            return .success(try handle.readToEnd() ?? Data())
        } catch {
            // Zwischen Prüfen und Lesen verschwunden.
            if isMissing(error as NSError) { return .failure(.notFound) }
            return .failure(.failed(error.localizedDescription))
        }
    }

    private static func isMissing(_ error: NSError) -> Bool {
        if error.domain == NSCocoaErrorDomain {
            return error.code == NSFileNoSuchFileError || error.code == NSFileReadNoSuchFileError
        }
        return error.domain == NSPOSIXErrorDomain && error.code == Int(ENOENT)
    }
}
