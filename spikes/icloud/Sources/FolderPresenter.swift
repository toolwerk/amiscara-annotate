// Beobachtet den gewählten Ordner mit NSFilePresenter und meldet eine Änderung erst,
// wenn 200 ms Ruhe eingetreten sind. So löst eine iCloud-Übertragung mit vielen
// Einzelmeldungen nur einen Durchlauf des Kerns aus (docs/datenkonzept.md, 6.4).
import Foundation

/// Meldet Änderungen im Ordner, zusammengefasst nach 200 ms Ruhe.
final class FolderPresenter: NSObject, NSFilePresenter, @unchecked Sendable {
    /// Ruhezeit, nach der eine Änderung gemeldet wird.
    private static let quietSeconds = 0.2

    let presentedItemURL: URL?
    let presentedItemOperationQueue: OperationQueue

    private let onChange: @Sendable () -> Void
    private let queue = DispatchQueue(label: "net.staude.amiscara.annotate.spike-icloud.presenter")
    private var pending: DispatchWorkItem?
    private var registered = false

    init(folder: URL, onChange: @escaping @Sendable () -> Void) {
        self.presentedItemURL = folder
        self.onChange = onChange
        let operations = OperationQueue()
        operations.maxConcurrentOperationCount = 1
        operations.name = "net.staude.amiscara.annotate.spike-icloud.presenter"
        self.presentedItemOperationQueue = operations
        super.init()
        NSFileCoordinator.addFilePresenter(self)
        registered = true
    }

    /// Meldet den Presenter ab. Danach kommen keine Änderungen mehr.
    func stop() {
        queue.sync {
            pending?.cancel()
            pending = nil
        }
        if registered {
            NSFileCoordinator.removeFilePresenter(self)
            registered = false
        }
    }

    deinit {
        if registered { NSFileCoordinator.removeFilePresenter(self) }
    }

    /// Sammelt Meldungen und ruft `onChange` erst nach `quietSeconds` ohne weitere.
    private func scheduleChange() {
        queue.async { [weak self] in
            guard let self else { return }
            self.pending?.cancel()
            let work = DispatchWorkItem { [weak self] in
                guard let self else { return }
                // Läuft schon auf `queue`, und ein neueres Paket hätte dieses vorher
                // abgebrochen: hier darf direkt zurückgesetzt werden. Über ein
                // verschachteltes async käme das Zurücksetzen zu spät und löschte die
                // Referenz auf ein neueres Paket, das dann nicht mehr abbrechbar wäre.
                self.pending = nil
                self.onChange()
            }
            self.pending = work
            self.queue.asyncAfter(deadline: .now() + Self.quietSeconds, execute: work)
        }
    }

    // MARK: NSFilePresenter

    func presentedItemDidChange() {
        scheduleChange()
    }

    func presentedSubitemDidChange(at url: URL) {
        scheduleChange()
    }

    func presentedSubitem(at oldURL: URL, didMoveTo newURL: URL) {
        scheduleChange()
    }

    func presentedSubitemDidAppear(at url: URL) {
        scheduleChange()
    }

    func accommodatePresentedItemDeletion(completionHandler: @escaping ((any Error)?) -> Void) {
        completionHandler(nil)
    }

    func accommodatePresentedSubitemDeletion(
        at url: URL, completionHandler: @escaping ((any Error)?) -> Void
    ) {
        scheduleChange()
        completionHandler(nil)
    }
}
