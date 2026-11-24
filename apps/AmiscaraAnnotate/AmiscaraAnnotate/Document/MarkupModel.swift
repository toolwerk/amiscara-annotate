// Markierungen einer Hälfte: was die offene Datei für die Bibliothek ist, ihre
// Markierungen, die Auswahl im Text, das Menü und die Notiz (docs/app.md, Abschnitt
// „Markierungen“). Ohne die Typen des Kerns, die Tests geben eine Attrappe des Stores.
import CoreGraphics
import Foundation
import Observation
import os
#if os(macOS)
import AppKit
#else
import UIKit
#endif

@MainActor
@Observable
final class MarkupModel {
    /// Ob und wie die offene Datei Markierungen bekommen kann.
    enum Availability: Equatable {
        /// Kein Dokument offen.
        case none
        /// Die Datei liegt in keiner Bibliothek; Markieren folgt mit M4.
        case outsideLibrary
        /// Die Datei wird erkannt.
        case loading
        /// Markieren geht.
        case ready
        /// Kopie eines Dokuments: erst nach „Als eigenes Dokument übernehmen“.
        case copy
        /// Passt zu mehreren Dokumenten; Auswählen folgt mit M4.
        case ambiguous
        /// Erkennen gescheitert, mit Meldung.
        case failed(String)
    }

    /// Wofür das Menü steht.
    enum MenuTarget: Equatable {
        case selection
        case markup(String)
    }

    /// Das Menü an `location` (Punkte der Kachelansicht, oben links 0).
    struct Menu: Equatable {
        let target: MenuTarget
        let location: CGPoint
    }

    /// Die offene Notiz einer Markierung.
    struct NoteEditor: Equatable {
        let markup: String
        var text: String
        /// Wo das Fenster der Notiz steht (Punkte der Kachelansicht).
        let location: CGPoint
        /// Ob gerade getippt wird (Klartext) oder die Notiz gezeigt (Markdown).
        var editing: Bool
    }

    private(set) var availability: Availability = .none
    private(set) var markups: [MarkupItem] = []
    private(set) var colors: [MarkupColor] = MarkupColor.defaults
    private(set) var selection: TextSelection?
    var menu: Menu?
    private(set) var note: NoteEditor?
    /// Meldung zur letzten gescheiterten Änderung.
    var message: String?
    /// Art und Farbe für die nächste Markierung: die zuletzt gewählten.
    private(set) var lastType: MarkupType = .highlight
    private(set) var lastColor = MarkupColor.defaults[0].hex

    /// Ob die offene Datei Markierungen bekommen kann.
    var canMark: Bool { availability == .ready }

    /// Pause nach dem letzten Tippen, bevor die Notiz geschrieben wird.
    static let noteDelay: Duration = .seconds(2)
    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "markups")

    @ObservationIgnored private let libraries: (any MarkupLibraries)?
    @ObservationIgnored private let copyText: @MainActor (String) -> Void
    @ObservationIgnored private var document: (any OpenedDocument)?
    @ObservationIgnored private var url: URL?
    @ObservationIgnored private var place: (library: String, path: String)?
    @ObservationIgnored private var store: (any MarkupStore)?
    @ObservationIgnored private var ref: (any MarkupDocumentRef)?
    /// Steigt mit jedem Dokument; Antworten zu einem früheren zählen nicht.
    @ObservationIgnored private var generation = 0
    /// Zählt die Abfragen der Auswahl; nur die jüngste gilt. Der Beginn zählt für sich, damit
    /// ein Ziehen, das vor seiner Antwort weitergeht, ihn nicht verwirft.
    @ObservationIgnored private var beginQuery = 0
    @ObservationIgnored private var moveQuery = 0
    /// Ob der Beginn einer Auswahl noch auf den Kern wartet; Ziehen und Ende in der Zeit
    /// kommen danach.
    @ObservationIgnored private var beginning = false
    @ObservationIgnored private var pendingMove: CGPoint?
    @ObservationIgnored private var pendingEnd: CGPoint?
    /// Laufende Abfragen des Ziehens dieser Runde (`moveRound`); das Ende wartet auf sie.
    @ObservationIgnored private var movesInFlight = 0
    /// Steigt, wenn eine Auswahl endet oder abbricht; Abfragen einer älteren Runde zählen
    /// nicht mehr mit.
    @ObservationIgnored private var moveRound = 0
    /// Ob gerade eine Markierung entsteht; ein zweiter Klick legt keine zweite an.
    @ObservationIgnored private var creating = false
    /// Letztes Schreiben einer Notiz; das nächste wartet darauf, damit nie ein älterer Text
    /// zuletzt ankommt.
    @ObservationIgnored private var noteWrites: Task<Void, Never>?
    /// Zählt den Text der Notiz; ein Schreiben mit älterem Stand als dem zuletzt
    /// geschriebenen entfällt.
    @ObservationIgnored private var noteVersion = 0
    @ObservationIgnored private var writtenVersion = 0
    /// Getippt oder geschlossen, aber noch nicht im Log: wird beim Beenden sofort geschrieben.
    @ObservationIgnored private var unwritten: (markup: String, text: String?, version: Int, store: any MarkupStore)?
    @ObservationIgnored private var noteTask: Task<Void, Never>?
    /// Ob gerade geladen wird; ein Einlesen der Bibliothek währenddessen lädt danach neu.
    @ObservationIgnored private var loading = false
    @ObservationIgnored private var reloadQueued = false
    /// Zählt eigene Änderungen an den Markierungen, vor und nach dem Schreiben; ein Laden,
    /// das davor oder währenddessen begann, überschreibt sie nicht, sondern lädt danach neu.
    @ObservationIgnored private var localChanges = 0
    /// Ob gerade eine Kopie übernommen wird; ein zweiter Klick übernimmt nicht noch einmal.
    @ObservationIgnored private var adopting = false

    /// `libraries` sind die Bibliotheken der App (ohne gibt es keine Markierungen),
    /// `copyText` legt Text in die Zwischenablage.
    init(
        libraries: (any MarkupLibraries)? = nil,
        copyText: @escaping @MainActor (String) -> Void = MarkupModel.pasteboard
    ) {
        self.libraries = libraries
        self.copyText = copyText
    }

    /// Die Zwischenablage des Systems.
    static func pasteboard(_ text: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #else
        UIPasteboard.general.string = text
        #endif
    }

    // MARK: Dokument

    /// Ein anderes Dokument (oder keins) in der Hälfte: eine offene Notiz wird geschrieben,
    /// alles andere verworfen, dann die neue Datei erkannt.
    func setDocument(_ document: (any OpenedDocument)?, url: URL?) {
        saveNoteNow()
        generation += 1
        self.document = document
        store = nil
        ref = nil
        markups = []
        clearSelection()
        note = nil
        message = nil
        colors = MarkupColor.defaults
        self.url = url
        guard document != nil, let url else {
            place = nil
            availability = .none
            return
        }
        guard let libraries, let place = libraries.markupPlace(of: url) else {
            place = nil
            availability = .outsideLibrary
            return
        }
        self.place = place
        availability = .loading
        let generation = generation
        Task { await self.load(generation) }
    }

    /// Nach jedem Einlesen der Bibliothek: Änderungen anderer Geräte zeigen, eine noch nicht
    /// geladene Datei erneut versuchen.
    func reload() {
        guard document != nil else { return }
        if place == nil {
            // Die Bibliothek war beim Öffnen vielleicht noch nicht erreichbar.
            guard let url, let found = libraries?.markupPlace(of: url) else { return }
            place = found
            availability = .loading
        }
        if loading {
            reloadQueued = true
            return
        }
        let generation = generation
        Task { await self.load(generation) }
    }

    private func load(_ generation: Int) async {
        guard let libraries, let place, let document else { return }
        loading = true
        defer {
            loading = false
            if reloadQueued, generation == self.generation {
                reloadQueued = false
                reload()
            }
        }
        let changes = localChanges
        do throws(MarkupFailure) {
            if store == nil {
                // Ohne Begleitordner gibt es noch nichts zu zeigen; die erste Markierung legt ihn an.
                guard let opened = try await libraries.markupStore(library: place.library, create: false)
                else {
                    guard generation == self.generation else { return }
                    availability = .ready
                    return
                }
                guard generation == self.generation else { return }
                store = opened
            }
            guard let store else { return }
            // Noch kein Dokument (unbekannt, Kopie, mehrdeutig): vielleicht hat es inzwischen
            // eine andere Hälfte oder ein anderes Gerät angemeldet oder übernommen.
            if ref == nil || ref?.state != .document {
                let identified = try await store.identify(path: place.path)
                guard generation == self.generation else { return }
                // Eine Markierung dazwischen hat den neueren Handle; ein unbekannter ersetzt
                // nie einen anderen, sonst meldete eine laufende Markierung die Datei doppelt an.
                if ref == nil || (ref?.state != .document && identified.state != .unknown) { ref = identified }
            }
            guard let ref else { return }
            let shown = try await store.markups(of: ref, in: document)
            let colors = await store.colors()
            guard generation == self.generation else { return }
            self.colors = colors
            availability = Self.availability(of: ref.state)
            guard changes == localChanges else {
                // Eine eigene Änderung kam dazwischen: dieses Ergebnis ist schon veraltet.
                reloadQueued = true
                return
            }
            markups = shown
        } catch {
            guard generation == self.generation else { return }
            switch error {
            // Beim nächsten Einlesen der Bibliothek erneut.
            case .notDownloaded: availability = .loading
            default: availability = .failed(error.message)
            }
        }
    }

    private static func availability(of state: MarkupDocumentState) -> Availability {
        switch state {
        case .document, .unknown: .ready
        case .copy: .copy
        case .ambiguous: .ambiguous
        }
    }

    // MARK: Auswahl

    /// Ziehen beginnt an `point` der Seite `page` (Punkte der Seite): nur über Text, bis
    /// `tolerance` daneben, entsteht eine Auswahl.
    func beginSelection(page: Int, point: CGPoint, tolerance: CGFloat) async {
        guard let text = document as? TextSelecting else { return }
        menu = nil
        selection = nil
        beginQuery += 1
        moveQuery += 1
        let query = beginQuery
        let generation = generation
        beginning = true
        pendingMove = nil
        pendingEnd = nil
        let position = await text.textPosition(page: page, at: point, tolerance: tolerance)
        guard query == beginQuery, generation == self.generation else { return }
        beginning = false
        selection = position.map { TextSelection(page: page, anchor: $0, focus: $0) }
        // Ein Ziehen in der Zeit holt die Abfrage nach, ihr Ende dann auch das Loslassen.
        if let move = pendingMove {
            pendingMove = nil
            await moveSelection(to: move)
        } else if let end = pendingEnd {
            pendingEnd = nil
            endSelection(at: end)
        }
    }

    /// Das Ziehen ist an `point` der Seite der Auswahl (Punkte der Seite, auch außerhalb
    /// von ihr, dann am nächsten Zeichen).
    func moveSelection(to point: CGPoint) async {
        if beginning {
            pendingMove = point
            return
        }
        guard let text = document as? TextSelecting, let document, let current = selection else { return }
        moveQuery += 1
        let query = moveQuery
        let round = moveRound
        movesInFlight += 1
        defer {
            if round == moveRound { movesInFlight -= 1 }
            if round == moveRound, movesInFlight == 0, !beginning, let end = pendingEnd {
                pendingEnd = nil
                endSelection(at: end)
            }
        }
        let generation = generation
        let size =
            document.pageSizes.indices.contains(current.page) ? document.pageSizes[current.page] : .zero
        let inside = CGPoint(x: min(max(point.x, 0), size.width), y: min(max(point.y, 0), size.height))
        guard let focus = await text.textPosition(page: current.page, at: inside, tolerance: .greatestFiniteMagnitude)
        else { return }
        let range = min(current.anchor, focus)..<max(current.anchor, focus)
        let rects =
            range.isEmpty
            ? [] : await document.textRects(page: current.page, start: range.lowerBound, count: range.count)
        guard query == moveQuery, generation == self.generation, selection?.page == current.page else {
            return
        }
        selection?.focus = focus
        selection?.rects = rects
    }

    /// Das Ziehen endet an `location` (Punkte der Kachelansicht): mit Text in der Auswahl
    /// kommt das Menü.
    func endSelection(at location: CGPoint) {
        if beginning || movesInFlight > 0 {
            pendingEnd = location
            return
        }
        guard let selection else { return }
        if selection.isEmpty {
            self.selection = nil
        } else {
            menu = Menu(target: .selection, location: location)
        }
    }

    /// Auswahl und Menü weg (Escape, Tippen daneben).
    func clearSelection() {
        beginQuery += 1
        moveQuery += 1
        beginning = false
        movesInFlight = 0
        moveRound += 1
        pendingMove = nil
        pendingEnd = nil
        selection = nil
        menu = nil
    }

    /// Die Ansicht hat sich bewegt: das Menü passt nicht mehr zur Stelle.
    func viewMoved() {
        if menu != nil { menu = nil }
    }

    /// Klick oder Tippen ohne Link an `point` der Seite `page`: eine offene Auswahl oder ein
    /// offenes Menü schließt, sonst öffnet eine Markierung dort ihr Menü. true, wenn der
    /// Klick etwas bewirkt hat.
    @discardableResult
    func tapped(page: Int, point: CGPoint, tolerance: CGFloat, location: CGPoint) -> Bool {
        if selection != nil || menu != nil {
            clearSelection()
            return true
        }
        return openMenu(page: page, point: point, tolerance: tolerance, location: location)
    }

    /// Rechtsklick (Mac) an `point`: öffnet das Menü der Markierung dort.
    @discardableResult
    func openMenu(page: Int, point: CGPoint, tolerance: CGFloat, location: CGPoint) -> Bool {
        let hit = markups.last { $0.page == page && $0.contains(point, tolerance: tolerance) }
        guard let hit else { return false }
        selection = nil
        menu = Menu(target: .markup(hit.id), location: location)
        return true
    }

    /// Die Markierung, für die das Menü steht; nil für eine Auswahl.
    var menuMarkup: MarkupItem? {
        guard case .markup(let id) = menu?.target else { return nil }
        return markups.first { $0.id == id }
    }

    // MARK: Ändern

    /// Farbe gewählt: eine Auswahl wird markiert (in der zuletzt gewählten Art), eine
    /// Markierung bekommt die Farbe.
    func choose(color: MarkupColor) async {
        lastColor = color.hex
        switch menu?.target {
        case .selection: _ = await create(type: lastType, color: color.hex)
        case .markup(let id): await restyle(id, type: nil, color: color.hex)
        case nil: break
        }
    }

    /// Art gewählt: wie bei der Farbe.
    func choose(type: MarkupType) async {
        lastType = type
        switch menu?.target {
        case .selection: _ = await create(type: type, color: lastColor)
        case .markup(let id): await restyle(id, type: type, color: nil)
        case nil: break
        }
    }

    /// „Notiz“: eine Auswahl wird erst markiert, dann öffnet die Notiz.
    func openNote() async {
        guard let menu else { return }
        let id: String
        switch menu.target {
        case .selection:
            guard let created = await create(type: lastType, color: lastColor) else { return }
            id = created.id
        case .markup(let markup): id = markup
        }
        openNote(for: id, at: menu.location)
    }

    /// Öffnet die Notiz der Markierung `id` an `location`.
    func openNote(for id: String, at location: CGPoint) {
        guard let item = markups.first(where: { $0.id == id }) else { return }
        saveNoteNow()
        menu = nil
        note = NoteEditor(markup: id, text: item.note ?? "", location: location, editing: item.note == nil)
    }

    /// „Kopieren“: der Text der Auswahl oder der Markierung.
    func copy() async {
        if case .markup = menu?.target, let item = menuMarkup {
            copyText(item.quote)
            menu = nil
            return
        }
        guard let selection, !selection.isEmpty, let text = document as? TextSelecting else { return }
        let copied = await text.selectionText(page: selection.page, range: selection.range)
        guard !copied.isEmpty else { return }
        copyText(copied)
    }

    /// „Löschen“ im Menü einer Markierung: sie geht in den Papierkorb.
    func deleteMarkup() async {
        guard let item = menuMarkup, let store else { return }
        menu = nil
        if note?.markup == item.id {
            noteTask?.cancel()
            note = nil
        }
        localChanges += 1
        do throws(MarkupFailure) {
            try await store.delete(item.id)
            localChanges += 1
            markups.removeAll { $0.id == item.id }
        } catch {
            message = error.message
        }
    }

    /// Schreibt die Auswahl als Markierung und misst die Zeit bis zum Eintrag im Log.
    private func create(type: MarkupType, color: String) async -> MarkupItem? {
        guard let selection, !selection.isEmpty, let document, let place, let libraries, canMark, !creating else {
            return nil
        }
        creating = true
        defer { creating = false }
        let generation = generation
        do throws(MarkupFailure) {
            if store == nil {
                // Die erste Markierung der Bibliothek legt den Begleitordner an.
                let opened = try await libraries.markupStore(library: place.library, create: true)
                guard generation == self.generation else { return nil }
                if store == nil { store = opened }
            }
            guard let store, generation == self.generation else { return nil }
            if ref == nil {
                let identified = try await store.identify(path: place.path)
                guard generation == self.generation else { return nil }
                if ref == nil { ref = identified }
            }
            guard let ref, generation == self.generation else { return nil }
            guard ref.state == .document || ref.state == .unknown else {
                availability = Self.availability(of: ref.state)
                menu = nil
                return nil
            }
            let start = ContinuousClock.now
            localChanges += 1
            let item = try await store.create(
                in: ref, document: document, page: selection.page, range: selection.range, type: type,
                color: color)
            localChanges += 1
            let elapsed = start.duration(to: .now).components
            let milliseconds = Double(elapsed.seconds) * 1000 + Double(elapsed.attoseconds) / 1e15
            Self.logger.info("Markierung im Log nach \(milliseconds, format: .fixed(precision: 1)) ms")
            guard generation == self.generation else { return nil }
            markups.append(item)
            markups.sort { ($0.page, $0.corners.first?.topLeft.y ?? 0) < ($1.page, $1.corners.first?.topLeft.y ?? 0) }
            self.selection = nil
            menu = nil
            return item
        } catch {
            guard generation == self.generation else { return nil }
            message = error.message
            return nil
        }
    }

    private func restyle(_ id: String, type: MarkupType?, color: String?) async {
        guard let store, let index = markups.firstIndex(where: { $0.id == id }) else { return }
        let item = markups[index]
        let type = type ?? item.type
        let color = color ?? item.color
        guard type != item.type || color != item.color else { return }
        localChanges += 1
        do throws(MarkupFailure) {
            try await store.setStyle(id, type: type, color: color)
            localChanges += 1
            guard let index = markups.firstIndex(where: { $0.id == id }) else { return }
            markups[index].type = type
            markups[index].color = color
            markups[index].opacity = type.opacity
            markups[index].time = Date()
        } catch {
            message = error.message
        }
    }

    // MARK: Notiz

    /// Getippt: geschrieben wird `noteDelay` nach dem letzten Tippen und beim Schließen.
    func editNote(_ text: String) {
        guard let current = note, current.text != text else { return }
        note?.text = text
        note?.editing = true
        noteVersion += 1
        if let store { unwritten = (current.markup, Self.noteText(text), noteVersion, store) }
        noteTask?.cancel()
        noteTask = Task { [weak self] in
            try? await Task.sleep(for: Self.noteDelay)
            guard !Task.isCancelled, let self else { return }
            self.noteTask = nil
            await self.saveNote(self.note, store: self.store)
        }
    }

    /// Wechselt zwischen Tippen und Anzeigen; „Fertig“ schreibt dabei gleich.
    func setNoteEditing(_ editing: Bool) {
        if !editing { saveNoteNow() }
        note?.editing = editing
    }

    /// Die App geht in den Hintergrund oder wird beendet: was getippt, aber noch nicht
    /// geschrieben ist, kommt ins Log; mit `wait` (beim Beenden) im Thread des Aufrufers.
    func flushNote(wait: Bool) {
        guard wait else { return saveNoteNow() }
        noteTask?.cancel()
        noteTask = nil
        // Auch eine geschlossene Notiz, deren Schreiben noch in der Reihe steht.
        guard let pending = unwritten, pending.version > writtenVersion else { return }
        pending.store.setNoteNow(pending.markup, text: pending.text)
        writtenVersion = pending.version
        unwritten = nil
        if let index = markups.firstIndex(where: { $0.id == pending.markup }) { markups[index].note = pending.text }
    }

    /// Der Text, wie er geschrieben wird: nur Leerraum ist keine Notiz.
    private static func noteText(_ text: String) -> String? {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : text
    }

    /// Schließt die Notiz und schreibt, was noch nicht geschrieben ist.
    func closeNote() {
        saveNoteNow()
        note = nil
    }

    /// „Übernehmen“: die andere Fassung gilt, sie steht nicht mehr als andere da.
    func takeVersion(_ version: NoteVersion) async {
        guard note != nil else { return }
        noteTask?.cancel()
        noteTask = nil
        note?.text = version.text ?? ""
        noteVersion += 1
        await saveNote(note, store: store, dropping: [version.version])
    }

    /// „Verwerfen“: die eigene Fassung bleibt, die andere geht.
    func discardVersion(_ version: NoteVersion) async {
        noteTask?.cancel()
        noteTask = nil
        await saveNote(note, store: store, dropping: [version.version])
    }

    /// Schreibt eine Notiz, deren Tippen noch nicht geschrieben ist, gleich; mit Notiz und
    /// Store von jetzt, damit ein Wechsel des Dokuments sie nicht verliert.
    private func saveNoteNow() {
        guard noteTask != nil else { return }
        noteTask?.cancel()
        noteTask = nil
        let pending = note
        let store = store
        let version = noteVersion
        Task { await self.saveNote(pending, store: store, version: version) }
    }

    /// Schreibt nach dem vorigen Schreiben einer Notiz, nie daneben.
    private func saveNote(
        _ note: NoteEditor?, store: (any MarkupStore)?, dropping: [String] = [], version: Int? = nil
    ) async {
        let previous = noteWrites
        let version = version ?? noteVersion
        let write = Task { [weak self] in
            await previous?.value
            await self?.writeNote(note, store: store, dropping: dropping, version: version)
        }
        noteWrites = write
        await write.value
    }

    private func writeNote(_ note: NoteEditor?, store: (any MarkupStore)?, dropping: [String], version: Int) async {
        guard let note, let store else { return }
        // Ein neuerer Text ist schon geschrieben (etwa beim Beenden): dieser ist veraltet.
        guard version > writtenVersion || !dropping.isEmpty else { return }
        let text = Self.noteText(note.text)
        let shown = markups.first { $0.id == note.markup }
        // Unverändert ist nichts zu schreiben; eine Notiz eines anderen Dokuments schreibt
        // immer, weil ihr alter Text nicht mehr hier steht.
        if let shown, text == shown.note, dropping.isEmpty {
            writtenVersion = max(writtenVersion, version)
            if let pending = unwritten, pending.version <= version { unwritten = nil }
            return
        }
        localChanges += 1
        do throws(MarkupFailure) {
            try await store.setNote(note.markup, text: text, dropping: dropping)
            localChanges += 1
            writtenVersion = max(writtenVersion, version)
            if let pending = unwritten, pending.version <= version { unwritten = nil }
            guard let index = markups.firstIndex(where: { $0.id == note.markup }) else { return }
            markups[index].note = text
            markups[index].otherNotes.removeAll { dropping.contains($0.version) }
            markups[index].time = Date()
        } catch {
            message = error.message
        }
    }

    // MARK: Bibliothek

    /// Ändert die Bedeutung einer Farbe für alle Geräte der Bibliothek; leer entfernt sie.
    func setMeaning(_ meaning: String, for color: MarkupColor) async {
        guard let store else {
            message = String(localized: "Bedeutungen lassen sich erst nach der ersten Markierung der Bibliothek ändern.")
            return
        }
        let trimmed = meaning.trimmingCharacters(in: .whitespacesAndNewlines)
        var changed = colors
        guard let index = changed.firstIndex(where: { $0.id == color.id }) else { return }
        // Höchstens 100 Unicode-Zeichen, gezählt wie im Kern.
        changed[index].meaning =
            trimmed.isEmpty ? nil : String(String.UnicodeScalarView(trimmed.unicodeScalars.prefix(100)))
        do throws(MarkupFailure) {
            try await store.setColors(changed)
            colors = changed
        } catch {
            message = error.message
        }
    }

    /// „Als eigenes Dokument übernehmen“ für eine Kopie.
    func adoptCopy() async {
        guard availability == .copy, let store, let place, let document, !adopting else { return }
        adopting = true
        defer { adopting = false }
        let generation = generation
        localChanges += 1
        do throws(MarkupFailure) {
            // Vielleicht hat die andere Hälfte oder ein anderes Gerät sie schon übernommen;
            // dann gilt deren Dokument, sonst entstünde ein zweites mit denselben Markierungen.
            let fresh = try await store.identify(path: place.path)
            guard generation == self.generation else { return }
            ref = fresh
            if fresh.state == .copy { try await store.adoptCopy(fresh) }
            localChanges += 1
            let shown = try await store.markups(of: fresh, in: document)
            guard generation == self.generation else { return }
            markups = shown
            availability = Self.availability(of: fresh.state)
        } catch {
            message = error.message
        }
    }
}
