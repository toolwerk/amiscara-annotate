// Beobachtet einen Bibliotheksordner und meldet, dass sich darin etwas geändert hat; was,
// findet das Einlesen heraus (docs/app.md, Abschnitt „Bibliothek“). Auf dem Mac über die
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

/// Beobachtet `url` samt Unterordnern und ruft `onChange` kurz nach einer Änderung auf, auf
/// einer eigenen Queue. Auf dem Mac sammelt FSEvents 0,3 s und meldet bei anhaltenden
/// Änderungen höchstens alle 0,3 s; auf dem iPad kommt die Meldung 0,3 s nach der letzten.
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

    init(url: URL, onChange: @escaping @Sendable () -> Void) {
        sink = ChangeSink(onChange)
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
        let callback: FSEventStreamCallback = { _, info, _, _, _, _ in
            guard let info else { return }
            Unmanaged<ChangeSink>.fromOpaque(info).takeUnretainedValue().fire()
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
    private let onChange: @Sendable () -> Void

    init(_ onChange: @escaping @Sendable () -> Void) {
        self.onChange = onChange
    }

    func fire() {
        lock.lock()
        let live = !stopped
        lock.unlock()
        if live { onChange() }
    }

    func stop() {
        lock.lock()
        stopped = true
        lock.unlock()
    }
}

#if !os(macOS)
/// Hört über die Dateikoordination auf den Ordner. Jede Meldung startet die Wartezeit neu,
/// danach kommt einmal `fire()`.
private final class Presenter: NSObject, NSFilePresenter, @unchecked Sendable {
    let presentedItemURL: URL?
    let presentedItemOperationQueue: OperationQueue
    /// Serielle Queue unter `presentedItemOperationQueue`; nur auf ihr wird `pending` gelesen
    /// und geschrieben.
    private let queue = DispatchQueue(label: "net.staude.amiscara.annotate.folder-presenter")
    private let sink: ChangeSink
    private var pending: DispatchWorkItem?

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
        }
    }

    /// Auf `queue`: startet die Wartezeit neu.
    private func changed() {
        pending?.cancel()
        let sink = sink
        let item = DispatchWorkItem { sink.fire() }
        pending = item
        queue.asyncAfter(deadline: .now() + FolderWatcher.latency, execute: item)
    }

    func presentedItemDidChange() { changed() }
    func presentedItemDidMove(to newURL: URL) { changed() }
    func presentedSubitemDidChange(at url: URL) { changed() }
    func presentedSubitemDidAppear(at url: URL) { changed() }
    func presentedSubitem(at oldURL: URL, didMoveTo newURL: URL) { changed() }

    /// Gibt das Löschen sofort frei, sonst wartet das löschende Programm auf die App.
    func accommodatePresentedSubitemDeletion(
        at url: URL, completionHandler: @escaping @Sendable ((any Error)?) -> Void
    ) {
        completionHandler(nil)
        changed()
    }
}
#endif
