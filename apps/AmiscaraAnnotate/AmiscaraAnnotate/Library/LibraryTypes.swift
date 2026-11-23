// Typen der Bibliotheksansicht ohne die erzeugten Typen des Kerns; die Abbildung steht in
// CoreBridge.swift (docs/app.md, Abschnitt „Bibliothek“).
import CoreGraphics
import Foundation

/// Liegt der Inhalt einer Datei auf dem Gerät?
enum FileAvailability: Hashable, Sendable {
    /// Lesbar.
    case local
    /// Nur der Platzhalter aus iCloud liegt da.
    case notDownloaded
    /// Das Laden ist angestoßen, der Inhalt noch nicht da.
    case downloading
}

/// Ein PDF einer Bibliothek.
struct LibraryDocument: Hashable, Sendable {
    /// Pfad relativ zur Wurzel der Bibliothek, Teile mit `/`.
    let path: String
    /// Dateiname ohne `.pdf`.
    let name: String
    /// Ordner relativ zur Wurzel, `""` für die Wurzel.
    let folder: String
    let size: UInt64
    /// Letzte Änderung in Millisekunden seit 1970, 0 wenn unbekannt.
    let modifiedMs: UInt64
    let availability: FileAvailability

    /// Liegt der Inhalt auf dem Gerät?
    var isLocal: Bool { availability == .local }
}

/// Ein Ordner einer Bibliothek mit PDFs darin oder darunter.
struct LibraryFolder: Hashable, Sendable {
    let path: String
    let name: String
    /// 0 für einen Ordner in der Wurzel.
    let depth: Int
    /// Zahl der PDFs darin und darunter.
    let count: Int
}

/// Wonach die Dokumente sortiert sind.
enum LibrarySortKey: String, CaseIterable, Sendable {
    case name
    case lastOpened
    case modified
    case size

    var title: LocalizedStringResource {
        switch self {
        case .name: "Name"
        case .lastOpened: "Zuletzt geöffnet"
        case .modified: "Geändert"
        case .size: "Größe"
        }
    }
}

/// Eine Bibliothek, wie das Regal sie kennt.
struct ShelfLibrary: Hashable, Sendable {
    let id: String
    let name: String
    /// Pfad des Ordners beim letzten Auflösen.
    let path: String
    let bookmark: Data
}

/// Ziel eines Eintrags in „Zuletzt“.
enum ShelfRecentTarget: Hashable, Sendable {
    /// Ein Dokument einer Bibliothek, am Pfad darin.
    case library(id: String, path: String)
    /// Eine einzeln geöffnete Datei (⌘O), am Bookmark.
    case single(name: String, bookmark: Data)
}

/// Ein Eintrag in „Zuletzt“.
struct ShelfRecent: Hashable, Sendable {
    let target: ShelfRecentTarget
    let size: UInt64
    let modifiedMs: UInt64
    let openedMs: UInt64
}

/// Ein Favorit: ein Dokument am Pfad in seiner Bibliothek.
struct ShelfFavorite: Hashable, Sendable {
    let library: String
    let path: String
}

/// Fehler des Regals.
enum ShelfFailure: Error, Equatable {
    /// Eine neuere Version der App hat die Dateien geschrieben.
    case newerFormat
    case alreadyKnown
    /// Verschachtelt mit der Bibliothek dieses Namens.
    case nested(String)
    case unknownLibrary
    case io(String)
    /// Die App hat keinen Datenordner.
    case noDataFolder

    var message: String {
        switch self {
        case .noDataFolder:
            String(localized: "Der Datenordner der App fehlt.")
        case .newerFormat:
            String(localized: "Die Liste der Bibliotheken stammt von einer neueren Version der App.")
        case .alreadyKnown:
            String(localized: "Dieser Ordner ist schon eine Bibliothek.")
        case .nested(let name):
            String(localized: "Der Ordner liegt in der Bibliothek „\(name)“ oder enthält sie. Bibliotheken dürfen nicht ineinander liegen.")
        case .unknownLibrary:
            String(localized: "Diese Bibliothek ist nicht mehr bekannt.")
        case .io(let detail):
            String(localized: "Die Liste der Bibliotheken, Favoriten und „Zuletzt“ lässt sich nicht lesen oder speichern: \(detail)")
        }
    }
}

/// Bibliotheken, Favoriten und „Zuletzt“ dieses Geräts; in der App `CoreShelf` aus dem
/// Kern, in den Tests eine Attrappe.
@MainActor
protocol ShelfStore: AnyObject {
    func libraries() throws(ShelfFailure) -> [ShelfLibrary]
    func addLibrary(id: String, name: String, path: String, bookmark: Data) throws(ShelfFailure)
    func updateLibrary(id: String, path: String, bookmark: Data) throws(ShelfFailure)
    func removeLibrary(id: String) throws(ShelfFailure)
    func setFavorite(library: String, path: String, _ favorite: Bool) throws(ShelfFailure)
    func favorites() throws(ShelfFailure) -> [ShelfFavorite]
    func noteOpened(_ recent: ShelfRecent) throws(ShelfFailure)
    func recent() throws(ShelfFailure) -> [ShelfRecent]
    func lastOpened(library: String) throws(ShelfFailure) -> [String: UInt64]
}

/// Katalog einer Bibliothek: PDFs, Ordner und Sortierung; in der App `CoreCatalog` aus dem
/// Kern, in den Tests eine Attrappe.
protocol LibraryCatalog: Sendable {
    func documents(_ files: [ScannedFile]) -> [LibraryDocument]
    func folders(_ documents: [LibraryDocument]) -> [LibraryFolder]
    func sort(
        _ documents: [LibraryDocument], by key: LibrarySortKey, ascending: Bool,
        lastOpened: [String: UInt64]
    ) -> [LibraryDocument]
}

/// Stand des Ladens einer Datei aus iCloud.
enum DownloadState: Equatable, Sendable {
    /// Die Datei liegt auf dem Gerät.
    case local
    /// Noch nicht da.
    case pending
    /// Das Laden ist gescheitert, mit Grund.
    case failed(String)
    /// Weder Datei noch Platzhalter sind da.
    case gone
}

/// Lädt ausgelagerte Dateien; in der App `SystemDownloads`, in den Tests eine Attrappe.
protocol DownloadControl: Sendable {
    /// Stößt das Laden von `url` an; wirft, wenn das System es ablehnt.
    func start(_ url: URL) throws
    /// Wie weit `url` ist. Blockiert, also nicht auf dem Main Actor aufrufen.
    func state(_ url: URL) -> DownloadState
}

// MARK: Suche

/// Eine Seite mit Treffer.
struct SearchPageHit: Hashable, Sendable {
    /// Seite ab 0.
    let page: Int
    /// Erstes Zeichen des ersten Treffers im Text der Seite, wie die Engine ihn liest.
    let charStart: Int
    /// Zahl der Zeichen des ersten Treffers.
    let charCount: Int
    /// Text um den ersten Treffer, eine Zeile, `…` wo gekürzt.
    let snippet: String
    /// Die Treffer in `snippet`, als Bereiche von Unicode-Skalarwerten.
    let highlights: [Range<Int>]

    /// Stelle des ersten Treffers zum Öffnen.
    var target: SearchTarget { SearchTarget(page: page, charStart: charStart, charCount: charCount) }
}

/// Die Treffer eines Dokuments.
struct SearchDocumentHits: Hashable, Sendable {
    /// Pfad relativ zur Wurzel der Bibliothek.
    let path: String
    /// Zahl der Seiten mit Treffer.
    let pageCount: Int
    /// Die ersten Seiten mit Treffer, aufsteigend.
    let pages: [SearchPageHit]
}

/// Ergebnis der Suche in einer Bibliothek.
struct SearchResult: Equatable, Sendable {
    /// Dokumente mit Treffer, mehr Seiten zuerst, dann nach Pfad.
    let documents: [SearchDocumentHits]
    /// Zahl aller Dokumente mit Treffer, auch jenseits der Grenze.
    let documentCount: Int
    /// Zahl aller Seiten mit Treffer.
    let pageCount: Int
    /// PDFs, in die die Suche nicht sehen konnte: noch nicht gelesen, nicht lesbar oder
    /// nicht geladen ohne älteren Text.
    let notSearched: Int

    static let empty = SearchResult(documents: [], documentCount: 0, pageCount: 0, notSearched: 0)
}

/// Wie weit der Index einer Bibliothek ist.
struct IndexProgress: Equatable, Sendable {
    var indexed = 0
    var pending = 0
    var failed = 0
    var notDownloaded = 0
    /// Der Index liest gerade.
    var busy = false
}

/// Stelle eines Treffers, an der ein Dokument öffnet.
struct SearchTarget: Hashable, Sendable {
    let page: Int
    let charStart: Int
    let charCount: Int
}

/// Volltextindex einer Bibliothek; in der App `CoreSearchIndex` aus dem Kern, in den Tests
/// eine Attrappe. Die Suche blockiert, also nicht auf dem Main Actor aufrufen.
protocol LibrarySearchIndex: AnyObject, Sendable {
    /// Die aktuellen PDFs der Bibliothek; kehrt sofort zurück, der Index liest im Hintergrund.
    func update(_ documents: [LibraryDocument])
    /// Neuer Ort der Bibliothek, etwa nachdem ihr Ordner umbenannt wurde.
    func setRoot(_ root: URL)
    /// Sucht in allen gelesenen Seiten, höchstens `maxDocuments` Dokumente mit ihren ersten
    /// Seiten.
    func search(_ query: String, maxDocuments: Int) throws(CoreError) -> SearchResult
    /// Alle Seiten mit Treffer im Dokument am Pfad `path`, aufsteigend.
    func searchDocument(_ query: String, path: String) throws(CoreError) -> [SearchPageHit]
    /// Wie weit der Index ist.
    func status() -> IndexProgress
    /// Gibt den Index frei und löscht seinen Ordner; wartet, bis sein Thread steht.
    func remove()
}

/// Eine Seite, ganz gerendert, mit den Rechtecken eines Treffers.
struct PagePreviewImage: @unchecked Sendable {
    let image: CGImage
    /// Größe der Seite in Punkten; darin liegen `rects`.
    let pageSize: CGSize
    let rects: [CGRect]
}
