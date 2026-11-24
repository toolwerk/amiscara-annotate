// Beobachtet einen Bibliotheksordner und meldet, dass sich darin etwas geändert hat und ob
// nur im Begleitordner; was genau, findet das Einlesen heraus (docs/app.md, Abschnitt
// „Bibliothek“). Auf dem Mac über die
// Dateiereignisse des Systems (FSEvents), weil Syncthing, das Terminal und andere Programme
// an der Dateikoordination vorbei schreiben; auf dem iPad über `NSFilePresenter`, weil dort
// nur die Dateikoordination Änderungen aus iCloud meldet (Datenkonzept, Abschnitt 6.4).
import Foundation
import OSLog

#if os(macOS)
import CoreServices
#endif

/// Ein laufender Beobachter; `stop()` beendet ihn.
protocol FolderWatching: AnyObject {
    func stop()
}

/// Eine Meldung des Beobachters.
struct FolderChange: Equatable, Sendable {
    /// Alles Gemeldete liegt im Begleitordner (Logs, Geräte): Es reicht, die Markierungen
    /// neu zu lesen, die PDFs bleiben, wie sie sind (#35). Im Zweifel `false`.
    var companionOnly: Bool
}

/// Beobachtet `url` samt Unterordnern und ruft `onChange` kurz nach einer Änderung auf, auf
/// einer eigenen Queue. Auf dem Mac sammelt FSEvents 0,3 s und meldet bei anhaltenden
/// Änderungen höchstens alle 0,3 s; auf dem iPad kommt die Meldung 0,3 s nach der letzten.
/// `companionFolder` ist der Begleitordner relativ zu `url` (`Amiscara Annotate/`); ohne ihn
/// ist keine Meldung `companionOnly`.
final class FolderWatcher: FolderWatching, @unchecked Sendable {
    /// So lange wird gesammelt, bevor `onChange` kommt.
    static let latency: TimeInterval = 0.3

    private let sink: ChangeSink
    /// Schützt `stream` bzw. `presenter`.
    private let lock = NSLock()
    #if os(macOS)
    private var stream: FSEventStreamRef?
    #else
    private var presenter: Presenter?
    #endif
    fileprivate static let log = Logger(subsystem: "net.staude.amiscara.annotate", category: "library")

    init(url: URL, companionFolder: String? = nil, onChange: @escaping @Sendable (FolderChange) -> Void) {
        // Ganz aufgelöst wie der Pfad des FSEvents-Stroms: Ist die Wurzel selbst ein Symlink,
        // tragen die Ereignisse ihr Ziel.
        sink = ChangeSink(
            root: url.standardizedFileURL.resolvingSymlinksInPath().path, companionFolder: companionFolder,
            onChange: onChange)
        #if os(macOS)
        stream = Self.startStream(url, sink: sink)
        #else
        let presenter = Presenter(url: url, sink: sink)
        NSFileCoordinator.addFilePresenter(presenter)
        self.presenter = presenter
        #endif
    }

    /// Beendet das Beobachten; danach kommt kein `onChange` mehr. Mehrfach aufrufbar.
    func stop() {
        sink.stop()
        lock.lock()
        defer { lock.unlock() }
        #if os(macOS)
        if let stream {
            FSEventStreamStop(stream)
            FSEventStreamInvalidate(stream)
            FSEventStreamRelease(stream)
            self.stream = nil
        }
        #else
        if let presenter {
            NSFileCoordinator.removeFilePresenter(presenter)
            presenter.cancel()
            self.presenter = nil
        }
        #endif
    }

    deinit {
        stop()
    }

    /// Ob `path` im Begleitordner `companionFolder` der Bibliothek `root` liegt oder der
    /// Begleitordner selbst ist. Beide Seiten ohne Symlinks und ohne `/private`, weil FSEvents
    /// und die Dateikoordination den Pfad mal so, mal so melden.
    nonisolated static func isCompanion(path: String, root: String, companionFolder: String) -> Bool {
        let folder = companionFolder.split(separator: "/").map(String.init)
        guard !folder.isEmpty else { return false }
        let base = canonical(root) + folder
        let parts = canonical(path)
        return parts.count >= base.count && Array(parts.prefix(base.count)) == base
    }

    /// Teile des Pfads; aufgelöst wird nur der Ordner darüber, denn eine gelöschte Datei
    /// lässt sich nicht mehr auflösen.
    private nonisolated static func canonical(_ path: String) -> [String] {
        let url = URL(fileURLWithPath: path)
        var parts = url.deletingLastPathComponent().standardizedFileURL.resolvingSymlinksInPath()
            .appendingPathComponent(url.lastPathComponent).pathComponents
        if parts.count > 1, parts[1] == "private" { parts.remove(at: 1) }
        return parts
    }

    #if os(macOS)
    private static let queue = DispatchQueue(label: "net.staude.amiscara.annotate.folder-watcher")

    /// Startet einen Strom für `url` mit Ereignissen je Datei; `nil`, wenn das System keinen
    /// liefert (steht im Log, die Bibliothek liest dann nur bei Auswahl und Rückkehr neu ein).
    private static func startStream(_ url: URL, sink: ChangeSink) -> FSEventStreamRef? {
        // Der Strom hält den Empfänger selbst, so überlebt er einen Rückruf, der beim
        // Stoppen schon unterwegs ist.
        var context = FSEventStreamContext(
            version: 0, info: Unmanaged.passUnretained(sink).toOpaque(),
            retain: { info in
                guard let info else { return nil }
                _ = Unmanaged<ChangeSink>.fromOpaque(info).retain()
                return info
            },
            release: { info in
                guard let info else { return }
                Unmanaged<ChangeSink>.fromOpaque(info).release()
            },
            copyDescription: nil)
        let callback: FSEventStreamCallback = { _, info, count, paths, flags, _ in
            guard let info else { return }
            let sink = Unmanaged<ChangeSink>.fromOpaque(info).takeUnretainedValue()
            let list = Unmanaged<CFArray>.fromOpaque(paths).takeUnretainedValue() as? [String] ?? []
            // Muss das System neu einlesen lassen oder ist der Ordner selbst betroffen, gilt
            // die Meldung für die ganze Bibliothek.
            let rescan = FSEventStreamEventFlags(
                kFSEventStreamEventFlagMustScanSubDirs | kFSEventStreamEventFlagRootChanged)
            let whole = (0..<count).contains { flags[$0] & rescan != 0 }
            sink.fire(
                FolderChange(companionOnly: !whole && !list.isEmpty && list.allSatisfy(sink.isCompanion)))
        }
        // Mit aufgelösten Symlinks, denn die Ereignisse tragen den echten Pfad. `WatchRoot`
        // meldet auch, wenn der Ordner selbst umbenannt oder verschoben wird.
        let path = url.standardizedFileURL.resolvingSymlinksInPath().path
        guard
            let stream = FSEventStreamCreate(
                kCFAllocatorDefault, callback, &context, [path] as CFArray,
                FSEventStreamEventId(kFSEventStreamEventIdSinceNow), latency,
                FSEventStreamCreateFlags(
                    kFSEventStreamCreateFlagFileEvents | kFSEventStreamCreateFlagUseCFTypes
                        | kFSEventStreamCreateFlagWatchRoot))
        else {
            log.error("Kein Dateibeobachter für den Ordner")
            return nil
        }
        FSEventStreamSetDispatchQueue(stream, queue)
        guard FSEventStreamStart(stream) else {
            log.error("Dateibeobachter startet nicht")
            FSEventStreamInvalidate(stream)
            FSEventStreamRelease(stream)
            return nil
        }
        return stream
    }
    #endif
}

/// Gibt Änderungen an `onChange` weiter, bis `stop()` kommt.
private final class ChangeSink: @unchecked Sendable {
    private let lock = NSLock()
    private var stopped = false
    private let root: String
    private let companionFolder: String?
    private let onChange: @Sendable (FolderChange) -> Void

    init(root: String, companionFolder: String?, onChange: @escaping @Sendable (FolderChange) -> Void) {
        self.root = root
        self.companionFolder = companionFolder
        self.onChange = onChange
    }

    func isCompanion(_ path: String) -> Bool {
        guard let companionFolder else { return false }
        return FolderWatcher.isCompanion(path: path, root: root, companionFolder: companionFolder)
    }

    func fire(_ change: FolderChange) {
        lock.lock()
        let live = !stopped
        lock.unlock()
        if live { onChange(change) }
    }

    func stop() {
        lock.lock()
        stopped = true
        lock.unlock()
    }
}

#if !os(macOS)
/// Hört über die Dateikoordination auf den Ordner. Jede Meldung startet die Wartezeit neu,
/// danach kommt einmal `fire()`; nur im Begleitordner ist die Meldung, wenn es jede einzelne
/// war.
private final class Presenter: NSObject, NSFilePresenter, @unchecked Sendable {
    let presentedItemURL: URL?
    let presentedItemOperationQueue: OperationQueue
    /// Serielle Queue unter `presentedItemOperationQueue`; nur auf ihr wird `pending` gelesen
    /// und geschrieben.
    private let queue = DispatchQueue(label: "net.staude.amiscara.annotate.folder-presenter")
    private let sink: ChangeSink
    private var pending: DispatchWorkItem?
    /// Ob alles seit der letzten Meldung im Begleitordner lag; nur auf `queue`.
    private var companionOnly = true

    init(url: URL, sink: ChangeSink) {
        presentedItemURL = url
        self.sink = sink
        let operations = OperationQueue()
        operations.maxConcurrentOperationCount = 1
        operations.underlyingQueue = queue
        presentedItemOperationQueue = operations
        super.init()
    }

    /// Verwirft eine wartende Meldung.
    func cancel() {
        queue.async { [self] in
            pending?.cancel()
            pending = nil
            companionOnly = true
        }
    }

    /// Auf `queue`: startet die Wartezeit neu.
    private func changed(companion: Bool) {
        pending?.cancel()
        companionOnly = companionOnly && companion
        let item = DispatchWorkItem { [weak self] in
            guard let self else { return }
            let change = FolderChange(companionOnly: companionOnly)
            companionOnly = true
            pending = nil
            sink.fire(change)
        }
        pending = item
        queue.asyncAfter(deadline: .now() + FolderWatcher.latency, execute: item)
    }

    private func changed(at urls: URL...) {
        changed(companion: urls.allSatisfy { sink.isCompanion($0.path) })
    }

    // Der Ordner selbst geändert oder verschoben: die ganze Bibliothek.
    func presentedItemDidChange() { changed(companion: false) }
    func presentedItemDidMove(to newURL: URL) { changed(companion: false) }
    func presentedSubitemDidChange(at url: URL) { changed(at: url) }
    func presentedSubitemDidAppear(at url: URL) { changed(at: url) }
    func presentedSubitem(at oldURL: URL, didMoveTo newURL: URL) { changed(at: oldURL, newURL) }

    /// Gibt das Löschen sofort frei, sonst wartet das löschende Programm auf die App.
    func accommodatePresentedSubitemDeletion(
        at url: URL, completionHandler: @escaping @Sendable ((any Error)?) -> Void
    ) {
        completionHandler(nil)
        changed(at: url)
    }
}
#endif
