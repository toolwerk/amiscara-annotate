// Erster Start (#50, docs/app.md, Abschnitt „Erster Start“): vier Schritte bis zur offenen
// Bibliothek. Ohne Kern und ohne Ansicht, damit die Tests ihn mit Attrappen durchgehen.
import Foundation
import Observation

/// Warum sich ein Ordner nicht als Bibliothek nehmen ließ, als Meldung.
struct WelcomeFailure: Error, Equatable {
    let message: String
}

@MainActor
@Observable
final class WelcomeModel {
    enum Step: Int, CaseIterable {
        /// Mac: Standardprogramm für PDF; iPad: Hinweis zum Pencil.
        case start
        case library
        case author
        case done
    }

    /// Wo die erste Bibliothek liegen soll.
    enum Place: Hashable {
        case cloud
        case existing
        case local
    }

    /// Wie die App an iCloud Drive kommt.
    enum CloudAccess: Equatable {
        /// Mac: der Ordner von iCloud Drive; die App legt ihren Ordner darin selbst an.
        case folder(URL)
        /// iPad: nur über die Ordnerauswahl des Systems, ohne eigenen iCloud-Container.
        case picker
        /// iCloud Drive ist auf diesem Mac aus.
        case off
    }

    static let doneKey = "welcomeDone"
    /// Name des Ordners, den die App anlegt.
    static let folderName = "Amiscara Annotate"

    private(set) var isShown: Bool
    private(set) var step = Step.start
    var place: Place {
        didSet { if place != oldValue { message = nil } }
    }
    /// Meldung im aktuellen Schritt.
    private(set) var message: String?
    /// Das Setzen des Standardprogramms läuft.
    private(set) var busy = false

    let cloud: CloudAccess
    @ObservationIgnored private let documents: URL
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let add: (URL) -> Result<String, WelcomeFailure>
    @ObservationIgnored private let remove: (String) -> Bool
    @ObservationIgnored private let open: (String) -> Void
    /// Die Bibliothek aus Schritt 2 mit ihrem Ordner.
    @ObservationIgnored private var chosen: (id: String, folder: URL)?

    /// `hasLibraries` sagt, ob das Regal schon einen Eintrag hat, nil, wenn es sich nicht lesen
    /// lässt: Dann zeigt das Fenster den Fehler statt des ersten Starts. `add` nimmt einen Ordner
    /// als Bibliothek, `remove` nimmt sie wieder heraus (false, wenn
    /// das nicht ging), `open` wählt sie am Ende.
    init(
        hasLibraries: Bool?, cloud: CloudAccess, documents: URL, defaults: UserDefaults = .standard,
        add: @escaping (URL) -> Result<String, WelcomeFailure>, remove: @escaping (String) -> Bool,
        open: @escaping (String) -> Void
    ) {
        self.cloud = cloud
        self.documents = documents
        self.defaults = defaults
        self.add = add
        self.remove = remove
        self.open = open
        place = cloud == .off ? .existing : .cloud
        isShown = hasLibraries == false && !defaults.bool(forKey: Self.doneKey)
        // Wer schon eine Bibliothek hat, sieht den ersten Start auch später nicht.
        if hasLibraries == true { defaults.set(true, forKey: Self.doneKey) }
    }

    /// Schritt 1 ohne Standardprogramm.
    func skipDefaultApp() {
        guard step == .start, !busy else { return }
        go(to: .library)
    }

    /// Schritt 1: `make` macht die App zum Standardprogramm und gibt bei einem Fehler die Meldung
    /// zurück; weiter geht es trotzdem.
    func useAsDefaultApp(_ make: () async -> String?) async {
        guard step == .start, !busy else { return }
        busy = true
        let failure = await make()
        busy = false
        go(to: .library)
        message = failure
    }

    /// Ob „Weiter“ in Schritt 2 die Ordnerauswahl des Systems öffnet.
    var needsPicker: Bool { place == .existing || (place == .cloud && cloud == .picker) }

    /// Schritt 2 ohne Ordnerauswahl: legt den Ordner an (ein vorhandener bleibt) und nimmt ihn.
    func useDefaultFolder() {
        guard step == .library else { return }
        let parent: URL
        switch (place, cloud) {
        case (.local, _): parent = documents
        case (.cloud, .folder(let drive)): parent = drive
        default: return
        }
        let folder = parent.appending(path: Self.folderName, directoryHint: .isDirectory)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        } catch {
            message = String(localized: "Der Ordner ließ sich nicht anlegen: \(error.localizedDescription)")
            return
        }
        use(folder)
    }

    /// Schritt 2: nimmt `folder` als Bibliothek. Scheitert es, bleibt der Schritt stehen. Wer
    /// zurückging und einen anderen Ordner wählt, bekommt nur den.
    func use(_ folder: URL) {
        guard step == .library else { return }
        if let chosen, Self.same(chosen.folder, folder) {
            go(to: .author)
            return
        }
        var result = add(folder)
        // Der neue Ordner kann den ersten enthalten oder in ihm liegen: erst nach dem Entfernen
        // passt er ins Regal. Geht es auch dann nicht, kommt der erste zurück.
        if case .failure = result, let first = chosen, remove(first.id) {
            chosen = nil
            result = add(folder)
            if case .failure = result, case .success(let id) = add(first.folder) {
                chosen = (id, first.folder)
            }
        }
        switch result {
        case .success(let id):
            if let chosen { _ = remove(chosen.id) }
            chosen = (id, folder)
            go(to: .author)
        case .failure(let failure):
            message = failure.message
        }
    }

    /// Die Ordnerauswahl des Systems ist gescheitert.
    func pickerFailed(_ error: any Error) {
        message = error.localizedDescription
    }

    /// Schritt 3: weiter, auch ohne Namen.
    func authorEntered() {
        guard step == .author else { return }
        go(to: .done)
    }

    func back() {
        guard !busy, let previous = Step(rawValue: step.rawValue - 1) else { return }
        go(to: previous)
    }

    /// „Zur Bibliothek“: Der erste Start ist vorbei, die Bibliothek ist gewählt.
    func finish() {
        guard step == .done, let chosen else { return }
        defaults.set(true, forKey: Self.doneKey)
        open(chosen.id)
        isShown = false
    }

    private func go(to next: Step) {
        message = nil
        step = next
    }

    private static func same(_ one: URL, _ other: URL) -> Bool {
        one.standardizedFileURL.resolvingSymlinksInPath().path
            == other.standardizedFileURL.resolvingSymlinksInPath().path
    }
}
