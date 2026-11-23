// Merkt sich einen Ordner oder eine Datei über den Neustart hinaus, ohne den Kern
// (docs/datenkonzept.md, Abschnitt 2): auf dem Mac als Security-Scoped Bookmark, auf dem
// iPad als einfaches Bookmark, das iPadOS für Orte außerhalb des Containers so verlangt.
import Foundation

enum FolderBookmarkError: Error, Equatable {
    /// Aus der URL lässt sich kein Bookmark machen.
    case cannotMake(String)
    /// Das Bookmark zeigt auf nichts mehr oder ist kaputt.
    case cannotResolve(String)
}

enum FolderBookmark {
    #if os(macOS)
    private static let makeOptions: URL.BookmarkCreationOptions = [.withSecurityScope]
    private static let resolveOptions: URL.BookmarkResolutionOptions = [.withSecurityScope]
    #else
    private static let makeOptions: URL.BookmarkCreationOptions = []
    private static let resolveOptions: URL.BookmarkResolutionOptions = []
    #endif

    /// Bookmark für `url`. Der Zugriff auf die gewählte URL läuft dabei, sonst verweigert
    /// iPadOS das Bookmark für einen Ort außerhalb des Containers.
    static func make(_ url: URL) throws(FolderBookmarkError) -> Data {
        let accessing = url.startAccessingSecurityScopedResource()
        defer { if accessing { url.stopAccessingSecurityScopedResource() } }
        do {
            return try url.bookmarkData(
                options: makeOptions, includingResourceValuesForKeys: nil, relativeTo: nil)
        } catch {
            throw .cannotMake(error.localizedDescription)
        }
    }

    /// Löst ein Bookmark auf. `stale` heißt: Das Bookmark gilt noch, sollte aber neu
    /// gemacht und gespeichert werden (Ordner verschoben, System aktualisiert).
    static func resolve(_ data: Data) throws(FolderBookmarkError) -> (url: URL, stale: Bool) {
        var stale = false
        do {
            let url = try URL(
                resolvingBookmarkData: data, options: resolveOptions, relativeTo: nil,
                bookmarkDataIsStale: &stale)
            return (url, stale)
        } catch {
            throw .cannotResolve(error.localizedDescription)
        }
    }
}
