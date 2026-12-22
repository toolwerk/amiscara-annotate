import CoreGraphics
import Foundation
import XCTest

/// Text der Attrappe: eine Zeile bei y 396 bis 408 jeder Seite, ab x 72 je Zeichen 10
/// Punkte breit, 40 Zeichen.
extension FakeRenderer: TextSelecting {
    func textPosition(page: Int, at point: CGPoint, tolerance: CGFloat) async -> Int? {
        await passText()
        guard pageSizes.indices.contains(page) else { return nil }
        let line = CGRect(x: 72, y: 396, width: 400, height: 12)
        let dx = max(line.minX - point.x, point.x - line.maxX, 0)
        let dy = max(line.minY - point.y, point.y - line.maxY, 0)
        guard hypot(dx, dy) <= tolerance else { return nil }
        let column = (point.x - line.minX) / 10
        return Int(min(max(column.rounded(), 0), 40))
    }

    func selectionText(page: Int, range: Range<Int>) async -> String {
        "Zeichen \(range.lowerBound) bis \(range.upperBound)"
    }

    func copyAllowed() async -> Bool { await answerCopy() }

    static let line = "Die Varianz misst die Streuung der Werte"

    func pageLines(page: Int) async -> [PageTextLine] {
        guard pageSizes.indices.contains(page) else { return [] }
        var edges: [CGFloat] = []
        for index in 0..<40 {
            let left = 72 + CGFloat(index) * 10
            edges += [left, left + 10]
        }
        let rect = CGRect(x: 72, y: 396, width: 400, height: 12)
        return [PageTextLine(range: 0..<40, rect: rect, text: Self.line, edges: edges)]
    }

    func charBoundary(page: Int, index: Int, forward: Bool) async -> Int {
        min(max(index + (forward ? 1 : -1), 0), 40)
    }

    /// Wörter der Zeile beginnen nach einem Leerzeichen.
    func wordBoundary(page: Int, index: Int, forward: Bool) async -> Int {
        let text = Array(Self.line)
        if forward { return text.indices.first { $0 > index && text[$0] == " " } ?? 40 }
        return text.indices.last { $0 < index && ($0 == 0 || text[$0 - 1] == " ") } ?? 0
    }

    func lineNeighbor(page: Int, index: Int, down: Bool, x: CGFloat?) async -> (index: Int, x: CGFloat)? { nil }
}

/// Datei der Attrappe.
final class FakeMarkupDocument: MarkupDocumentRef, @unchecked Sendable {
    private let lock = NSLock()
    private var current: MarkupDocumentState

    init(_ state: MarkupDocumentState) { current = state }

    var state: MarkupDocumentState {
        get { lock.withLock { current } }
        set { lock.withLock { current = newValue } }
    }
}

/// Schritt der Attrappe: setzt die genannten Markierungen und Lesezeichen auf ihren Stand
/// davor (nil: weg).
final class FakeUndoStep: MarkupUndoStep, @unchecked Sendable {
    let restore: [(id: String, item: MarkupItem?)]
    let bookmarks: [(id: String, item: BookmarkItem?)]

    init(_ restore: [(id: String, item: MarkupItem?)], bookmarks: [(id: String, item: BookmarkItem?)] = []) {
        self.restore = restore
        self.bookmarks = bookmarks
    }
}

/// Store im Speicher: zeichnet Aufrufe auf und kann scheitern.
final class FakeMarkupStore: MarkupStore, @unchecked Sendable {
    private let lock = NSLock()
    private var items: [MarkupItem] = []
    private var marks: [BookmarkItem] = []
    private var stored: [MarkupColor] = MarkupColor.defaults
    private var log: [String] = []
    private var next = 0
    private var refs: [ObjectIdentifier] = []

    /// Die Dateien, in die Striche und Formen geschrieben wurden: je erkannter Datei eine.
    var createdInFiles: Set<ObjectIdentifier> { lock.withLock { Set(refs) } }
    private var identified: MarkupDocumentState = .unknown
    private var failing: MarkupFailure?
    private var outdating = false
    private var refreshResults: [MarkupRefreshResult?] = []
    private var refreshes = 0
    private var refreshPause: Duration = .zero
    private var syncSnapshot = SyncSnapshot.empty
    private var syncs = 0
    private var removedDevices: [String] = []
    private var storedLibraryID: String?
    private var paths: [String: String] = [:]
    private var backupList: [LibraryBackup] = []
    private var restoreOutcome: Result<RestoredBackup, MarkupFailure> = .success(
        RestoredBackup(written: 0, skipped: 0, waiting: 0, colors: false))
    private var restoredPaths: [String] = []

    private var autoEmbedded: [String] = []
    private var autoEmbedPause: Duration = .zero
    private var autoEmbedSetting: Bool?
    private var embedsHere = true

    /// Ob dieses Gerät das Einbett-Gerät der Bibliothek ist.
    var isEmbedDevice: Bool {
        get { lock.withLock { embedsHere } }
        set { lock.withLock { embedsHere = newValue } }
    }

    func becomeEmbedDevice() async throws(MarkupFailure) {
        try record("embedDevice")
        isEmbedDevice = true
    }

    private var writePause: Duration = .zero

    /// So lange dauern Notiz, Text, Strich und Löschen, bevor sie in der Aufzeichnung stehen:
    /// Wer nicht auf sie wartet, sieht sie dort noch nicht.
    func pauseWrites(_ pause: Duration) { lock.withLock { writePause = pause } }

    private func waitForWrite() async {
        let pause = lock.withLock { writePause }
        if pause > .zero { try? await Task.sleep(for: pause) }
    }

    /// Wie oft `autoEmbed` lief (#49), je Lauf die Zahl der Aufrufe mit Aufzeichnung davor.
    var autoEmbeds: [String] { lock.withLock { autoEmbedded } }

    /// So lange dauert jedes `autoEmbed`.
    func pauseAutoEmbed(_ pause: Duration) { lock.withLock { autoEmbedPause = pause } }

    /// Der zuletzt gesetzte Schalter „Beim Schließen automatisch einbetten“.
    var autoEmbedOn: Bool? { lock.withLock { autoEmbedSetting } }

    func setAutoEmbed(_ on: Bool) async throws(MarkupFailure) {
        try record("autoEmbed \(on)")
        lock.withLock { autoEmbedSetting = on }
    }

    func autoEmbed(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async -> Bool {
        let pause = lock.withLock { () -> Duration in
            autoEmbedded.append(log.joined(separator: ","))
            return autoEmbedPause
        }
        if pause > .zero { try? await Task.sleep(for: pause) }
        return true
    }

    /// Was `backups` meldet (#255).
    var backupEntries: [LibraryBackup] {
        get { lock.withLock { backupList } }
        set { lock.withLock { backupList = newValue } }
    }

    /// Was `restoreBackup` ergibt.
    var restoreResult: Result<RestoredBackup, MarkupFailure> {
        get { lock.withLock { restoreOutcome } }
        set { lock.withLock { restoreOutcome = newValue } }
    }

    /// Die zurückgespielten Sicherungen.
    var restored: [String] { lock.withLock { restoredPaths } }

    /// Was `syncStatus` meldet; `removeDevice` nimmt Geräte daraus.
    var sync: SyncSnapshot {
        get { lock.withLock { syncSnapshot } }
        set { lock.withLock { syncSnapshot = newValue } }
    }

    /// Wie oft `syncStatus` lief.
    var syncCount: Int { lock.withLock { syncs } }

    /// Die mit `removeDevice` entfernten Geräte.
    var removed: [String] { lock.withLock { removedDevices } }

    /// Wie oft `refresh` lief.
    var refreshCount: Int { lock.withLock { refreshes } }

    /// Die nächsten Ergebnisse von `refresh`, danach nichts Neues.
    func queueRefresh(_ results: MarkupRefreshResult?...) {
        lock.withLock { refreshResults.append(contentsOf: results) }
    }

    /// So lange dauert jedes `refresh`.
    func pauseRefresh(_ pause: Duration) {
        lock.withLock { refreshPause = pause }
    }

    /// Die Aufrufe, die etwas lesen oder schreiben, in ihrer Reihenfolge.
    var calls: [String] { lock.withLock { log } }

    /// Zustand, den `identify` meldet.
    var state: MarkupDocumentState {
        get { lock.withLock { identified } }
        set { lock.withLock { identified = newValue } }
    }

    /// Wenn gesetzt, scheitert jeder Aufruf mit Aufzeichnung damit.
    var failure: MarkupFailure? {
        get { lock.withLock { failing } }
        set { lock.withLock { failing = newValue } }
    }

    /// Wenn gesetzt, scheitert nur das Laden der Markierungen.
    var loadFailure: MarkupFailure? {
        get { lock.withLock { failingLoad } }
        set { lock.withLock { failingLoad = newValue } }
    }
    private var failingLoad: MarkupFailure?

    private func record(_ call: String) throws(MarkupFailure) {
        let failure = lock.withLock { () -> MarkupFailure? in
            log.append(call)
            return failing
        }
        if let failure { throw failure }
    }

    /// Mit `holdAnswers` steht ein Aufruf von `setNote`, `setGeometry`, `createShape` oder eine
    /// Änderung an einem Strich (`moveInk`, `setInkTool`, `setStyle`, `addTag`, `removeTag`) schon in
    /// der Aufzeichnung, seine Antwort, auch ein Fehler, kommt aber erst mit `releaseAnswers` (#353).
    private var answersHeld = false
    private var answersWaiting: [CheckedContinuation<Void, Never>] = []

    func holdAnswers() { lock.withLock { answersHeld = true } }

    var answersWaitingCount: Int { lock.withLock { answersWaiting.count } }

    func releaseAnswers() {
        let waiting = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            answersHeld = false
            defer { answersWaiting = [] }
            return answersWaiting
        }
        for continuation in waiting { continuation.resume() }
    }

    private func recordAndWait(_ call: String) async throws(MarkupFailure) {
        var failed: MarkupFailure?
        do throws(MarkupFailure) { try record(call) } catch { failed = error }
        if lock.withLock({ answersHeld }) {
            await withCheckedContinuation { continuation in lock.withLock { answersWaiting.append(continuation) } }
        }
        if let failed { throw failed }
    }

    var notes: [String: String?] { lock.withLock { Dictionary(uniqueKeysWithValues: items.map { ($0.id, $0.note) }) } }

    /// Was der Store gerade hält.
    var current: [MarkupItem] { lock.withLock { items } }

    /// Wenn gesetzt, ist jeder Schritt veraltet, als hätte ein anderes Gerät geändert.
    var outdated: Bool {
        get { lock.withLock { outdating } }
        set { lock.withLock { outdating = newValue } }
    }

    /// Ein Schritt, der `ids` auf ihren Stand von jetzt zurücksetzt; unter der Sperre.
    private func snapshot(_ ids: [String]) -> FakeUndoStep {
        FakeUndoStep(
            ids.map { id in (id, items.first { $0.id == id }) },
            bookmarks: ids.map { id in (id, marks.first { $0.id == id }) })
    }

    func apply(_ step: any MarkupUndoStep) async throws(MarkupFailure) -> MarkupUndoResult {
        guard let step = step as? FakeUndoStep else { return .outdated(here: false) }
        try record("apply \(step.restore.map(\.id))")
        return lock.withLock { () -> MarkupUndoResult in
            if outdating { return .outdated(here: false) }
            let redo = snapshot(step.restore.map(\.id))
            for (id, item) in step.restore {
                if let index = items.firstIndex(where: { $0.id == id }) {
                    if let item { items[index] = item } else { items.remove(at: index) }
                } else if let item {
                    items.append(item)
                }
            }
            for (id, item) in step.bookmarks {
                if let index = marks.firstIndex(where: { $0.id == id }) {
                    if let item { marks[index] = item } else { marks.remove(at: index) }
                } else if let item {
                    marks.append(item)
                }
            }
            return .done(redo: redo)
        }
    }

    func deleteAll(_ ids: [String]) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        await waitForWrite()
        try record("deleteAll \(ids)")
        return lock.withLock { () -> FakeUndoStep? in
            let live = ids.filter { id in items.contains { $0.id == id } }
            guard !live.isEmpty else { return nil }
            let step = snapshot(live)
            items.removeAll { live.contains($0.id) }
            return step
        }
    }

    func setWidth(_ id: String, width: CGFloat) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        try record("width \(id) \(width)")
        return lock.withLock {
            let step = snapshot([id])
            if let index = items.firstIndex(where: { $0.id == id }) { items[index].lineWidth = width }
            return step
        }
    }

    /// Eine Markierung, als hätte ein anderes Gerät sie geschrieben.
    func add(_ item: MarkupItem) { lock.withLock { items.append(item) } }

    /// Mit `holdIdentify` wartet das Erkennen einer Datei, bis `releaseIdentify` kommt.
    private var identifyHeld = false
    private var identifyWaiting: [CheckedContinuation<Void, Never>] = []

    func holdIdentify() { lock.withLock { identifyHeld = true } }

    var identifyWaitingCount: Int { lock.withLock { identifyWaiting.count } }

    func releaseIdentify() {
        let waiting = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            identifyHeld = false
            defer { identifyWaiting = [] }
            return identifyWaiting
        }
        for continuation in waiting { continuation.resume() }
    }

    func identify(path: String) async throws(MarkupFailure) -> any MarkupDocumentRef {
        try record("identify \(path)")
        if lock.withLock({ identifyHeld }) {
            await withCheckedContinuation { continuation in lock.withLock { identifyWaiting.append(continuation) } }
        }
        return FakeMarkupDocument(state)
    }

    func identify(file: URL) async throws(MarkupFailure) -> any MarkupDocumentRef {
        try record("identify file \(file.path)")
        return FakeMarkupDocument(state)
    }

    private var candidateList: [MarkupCandidate] = []
    private var chosen: MarkupDocumentState = .document

    /// Was `candidates` meldet.
    var candidatesResult: [MarkupCandidate] {
        get { lock.withLock { candidateList } }
        set { lock.withLock { candidateList = newValue } }
    }

    /// Zustand der Datei nach `choose`.
    var chosenState: MarkupDocumentState {
        get { lock.withLock { chosen } }
        set { lock.withLock { chosen = newValue } }
    }

    func candidates(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> [MarkupCandidate] {
        try record("candidates")
        return ref.state == .ambiguous ? candidatesResult : []
    }

    func choose(_ candidate: String?, in ref: any MarkupDocumentRef) async throws(MarkupFailure) {
        try record("choose \(candidate ?? "neu")")
        (ref as? FakeMarkupDocument)?.state = chosenState
    }

    func markups(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> [MarkupItem]
    {
        if let loadFailure { throw loadFailure }
        let read = lock.withLock { items }
        // Mit `holdMarkups` wartet die Antwort mit dem gelesenen Stand, bis `releaseMarkups` kommt.
        if lock.withLock({ markupsHeld }) {
            await withCheckedContinuation { continuation in
                lock.withLock { markupsWaiting.append(continuation) }
            }
        }
        return read
    }

    private var markupsHeld = false
    private var markupsWaiting: [CheckedContinuation<Void, Never>] = []

    func holdMarkups() { lock.withLock { markupsHeld = true } }

    var markupsWaitingCount: Int { lock.withLock { markupsWaiting.count } }

    func releaseMarkups() {
        let waiting = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            markupsHeld = false
            defer { markupsWaiting = [] }
            return markupsWaiting
        }
        for continuation in waiting { continuation.resume() }
    }

    func create(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, range: Range<Int>,
        type: MarkupType, color: String
    ) async throws(MarkupFailure) -> NewMarkup {
        try record("create \(page) \(range) \(type) \(color)")
        let item = lock.withLock { () -> MarkupItem in
            next += 1
            let left = 72 + CGFloat(range.lowerBound) * 10
            let right = 72 + CGFloat(range.upperBound) * 10
            let item = MarkupItem(
                id: "m\(next)", type: type, color: color, opacity: type.opacity, page: page,
                corners: [
                    MarkupCorners(
                        topLeft: CGPoint(x: left, y: 396), topRight: CGPoint(x: right, y: 396),
                        bottomLeft: CGPoint(x: left, y: 408), bottomRight: CGPoint(x: right, y: 408))
                ], chars: range, quote: "Wort", note: nil, time: Date(), author: nil, own: true)
            items.append(item)
            return item
        }
        (ref as? FakeMarkupDocument)?.state = .document
        return NewMarkup(item: item, undo: FakeUndoStep([(item.id, nil)]))
    }

    func setStyle(_ id: String, type: MarkupType, color: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        await waitForWrite()
        try await recordAndWait("style \(id) \(type) \(color)")
        return lock.withLock {
            let step = snapshot([id])
            guard let index = items.firstIndex(where: { $0.id == id }) else { return step }
            items[index].type = type
            items[index].color = color
            return step
        }
    }

    func setNote(_ id: String, text: String?, dropping: [String]) async throws(MarkupFailure) {
        await waitForWrite()
        try await recordAndWait("note \(id) \(text ?? "-") \(dropping)")
        lock.withLock {
            guard let index = items.firstIndex(where: { $0.id == id }) else { return }
            items[index].note = text
            items[index].otherNotes.removeAll { dropping.contains($0.version) }
        }
    }

    func setNoteNow(_ id: String, text: String?) {
        _ = try? record("noteNow \(id) \(text ?? "-")")
        lock.withLock {
            guard let index = items.firstIndex(where: { $0.id == id }) else { return }
            items[index].note = text
        }
    }

    func delete(_ id: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        await waitForWrite()
        try record("delete \(id)")
        return lock.withLock {
            let step = snapshot([id])
            items.removeAll { $0.id == id }
            marks.removeAll { $0.id == id }
            if reanchorSummary.orphans.contains(where: { $0.id == id && $0.quote != nil }) {
                reanchorSummary.total -= 1
            }
            reanchorSummary.orphans.removeAll { $0.id == id }
            return step
        }
    }

    /// Wie eine Lage im Log steht: Punkte gerundet auf ganze Zahlen.
    static func describe(_ geometry: ShapeGeometry) -> String {
        switch geometry {
        case .point(let p): "point \(Int(p.x.rounded())),\(Int(p.y.rounded()))"
        case .rect(let r):
            "rect \(Int(r.minX.rounded())),\(Int(r.minY.rounded())) \(Int(r.width.rounded()))x\(Int(r.height.rounded()))"
        case .line(let a, let b):
            "line \(Int(a.x.rounded())),\(Int(a.y.rounded()))-\(Int(b.x.rounded())),\(Int(b.y.rounded()))"
        }
    }

    func createShape(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, type: MarkupType,
        geometry: ShapeGeometry, color: String, text: String?, width: CGFloat?
    ) async throws(MarkupFailure) -> NewMarkup {
        try await recordAndWait(
            "shape \(page) \(type) \(Self.describe(geometry)) \(color) \(text ?? "-")"
                + (width.map { $0 == 2 ? "" : " width \($0)" } ?? ""))
        let item = lock.withLock { () -> MarkupItem in
            refs.append(ObjectIdentifier(ref as AnyObject))
            next += 1
            let item = MarkupItem(
                id: "s\(next)", type: type, color: color, opacity: type.opacity, page: page, corners: [], chars: 0..<0,
                quote: "", note: text, time: Date(), author: nil, own: true, geometry: geometry,
                lineWidth: type.shapeClass == .area || type.shapeClass == .stroke ? width ?? 2 : nil,
                fontSize: type == .textbox ? 12 : nil)
            items.append(item)
            return item
        }
        (ref as? FakeMarkupDocument)?.state = .document
        return NewMarkup(item: item, undo: FakeUndoStep([(item.id, nil)]))
    }

    func setGeometry(_ id: String, document: any OpenedDocument, geometry: ShapeGeometry) async throws(MarkupFailure)
        -> (any MarkupUndoStep)?
    {
        try await recordAndWait("geometry \(id) \(Self.describe(geometry))")
        return lock.withLock {
            let step = snapshot([id])
            guard let index = items.firstIndex(where: { $0.id == id }) else { return step }
            items[index].geometry = geometry
            return step
        }
    }

    /// Mit `holdText` wartet `setText`, bis `releaseText` kommt.
    private var textHeld = false
    private var textWaiting: [CheckedContinuation<Void, Never>] = []

    func holdText() { lock.withLock { textHeld = true } }

    var textWaitingCount: Int { lock.withLock { textWaiting.count } }

    func releaseText() {
        let waiting = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            textHeld = false
            defer { textWaiting = [] }
            return textWaiting
        }
        for continuation in waiting { continuation.resume() }
    }

    func setText(_ id: String, document: any OpenedDocument, text: String, geometry: ShapeGeometry?)
        async throws(MarkupFailure)
    {
        if lock.withLock({ textHeld }) {
            await withCheckedContinuation { continuation in lock.withLock { textWaiting.append(continuation) } }
        }
        await waitForWrite()
        try record("text \(id) \(text) \(geometry.map(Self.describe) ?? "-")")
        lock.withLock {
            guard let index = items.firstIndex(where: { $0.id == id }) else { return }
            items[index].note = text
            if let geometry { items[index].geometry = geometry }
        }
    }

    func setTextNow(_ id: String, document: any OpenedDocument, text: String, geometry: ShapeGeometry?) {
        _ = try? record("textNow \(id) \(text)")
    }
    /// Mit `holdInk` wartet das Anlegen eines Strichs, bis `releaseInk` kommt.
    private var inkHeld = false
    private var inkWaiting: [CheckedContinuation<Void, Never>] = []

    func holdInk() { lock.withLock { inkHeld = true } }

    var inkWaitingCount: Int { lock.withLock { inkWaiting.count } }

    func releaseInk() {
        let waiting = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            inkHeld = false
            defer { inkWaiting = [] }
            return inkWaiting
        }
        for continuation in waiting { continuation.resume() }
    }

    func createInk(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, tool: InkTool, color: String,
        strokes: [InkStroke]
    ) async throws(MarkupFailure) -> NewMarkup {
        if lock.withLock({ inkHeld }) {
            await withCheckedContinuation { continuation in lock.withLock { inkWaiting.append(continuation) } }
        }
        await waitForWrite()
        let first = strokes.first?.points.first?.location ?? .zero
        try record("ink \(page) \(tool) \(color) \(strokes.count) \(Int(first.x.rounded())),\(Int(first.y.rounded()))")
        let item = lock.withLock { () -> MarkupItem in
            refs.append(ObjectIdentifier(ref as AnyObject))
            next += 1
            let item = MarkupItem(
                id: "i\(next)", type: .ink, color: color, opacity: tool.opacity, page: page, corners: [], chars: 0..<0,
                quote: "", note: nil, time: Date(), author: nil, own: true, ink: strokes, inkTool: tool)
            items.append(item)
            return item
        }
        (ref as? FakeMarkupDocument)?.state = .document
        return NewMarkup(item: item, undo: FakeUndoStep([(item.id, nil)]))
    }

    func moveInk(_ id: String, document: any OpenedDocument, by delta: CGSize) async throws(MarkupFailure)
        -> (any MarkupUndoStep)?
    {
        await waitForWrite()
        try await recordAndWait("moveInk \(id) \(Int(delta.width.rounded())),\(Int(delta.height.rounded()))")
        return lock.withLock {
            let step = snapshot([id])
            guard let index = items.firstIndex(where: { $0.id == id }) else { return step }
            items[index].ink = items[index].ink?.map { $0.moved(by: delta) }
            return step
        }
    }

    func setInkTool(_ id: String, tool: InkTool) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        await waitForWrite()
        try await recordAndWait("inkTool \(id) \(tool)")
        return lock.withLock {
            let step = snapshot([id])
            guard let index = items.firstIndex(where: { $0.id == id }) else { return step }
            items[index].inkTool = tool
            return step
        }
    }

    /// Kennung der Bibliothek und Pfade der Dokumente nach Kennung, für Links (#45).
    var libraryID: String? {
        get { lock.withLock { storedLibraryID } }
        set { lock.withLock { storedLibraryID = newValue } }
    }
    var documentPaths: [String: String] {
        get { lock.withLock { paths } }
        set { lock.withLock { paths = newValue } }
    }

    func libraryUUID() async -> String? { libraryID }

    func documentPath(_ doc: String) async throws(MarkupFailure) -> String? {
        try record("documentPath \(doc)")
        return documentPaths[doc]
    }

    func colors() async -> [MarkupColor] { lock.withLock { stored } }
    /// Fehler beim Lesen der Farben, bevor sie geändert werden.
    var colorsFailure: MarkupFailure?
    func storedColors() async throws(MarkupFailure) -> [MarkupColor] {
        if let colorsFailure { throw colorsFailure }
        return await colors()
    }

    func setColors(_ colors: [MarkupColor]) async throws(MarkupFailure) {
        try record("colors")
        lock.withLock { stored = colors }
    }

    func adoptCopy(_ ref: any MarkupDocumentRef) async throws(MarkupFailure) {
        try record("adopt")
        (ref as? FakeMarkupDocument)?.state = .document
    }

    private var reanchorSummary = ReanchorSummary(
        total: 0, found: 0, anchored: 0, orphans: [], newVersion: false, pagesNow: 0)
    private var reanchors = 0

    /// Was `reanchor` meldet; `placeOrphan` nimmt die gesetzte Markierung heraus.
    var reanchorResult: ReanchorSummary {
        get { lock.withLock { reanchorSummary } }
        set { lock.withLock { reanchorSummary = newValue } }
    }

    /// Wie oft `reanchor` lief; nicht in `calls`, weil es nach jedem Laden läuft.
    var reanchorCount: Int { lock.withLock { reanchors } }

    func reanchor(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> ReanchorSummary
    {
        lock.withLock {
            reanchors += 1
            return reanchorSummary
        }
    }

    func placeOrphan(
        _ id: String, of ref: any MarkupDocumentRef, in document: any OpenedDocument, page: Int, range: Range<Int>
    ) async throws(MarkupFailure) {
        try record("place \(id) \(page) \(range)")
        lock.withLock {
            if reanchorSummary.orphans.contains(where: { $0.id == id }) { reanchorSummary.found += 1 }
            reanchorSummary.orphans.removeAll { $0.id == id }
            reanchorSummary.anchored = 0
        }
    }

    func keepOrphanAsNote(_ id: String, of ref: any MarkupDocumentRef, in document: any OpenedDocument)
        async throws(MarkupFailure) -> (any MarkupUndoStep)?
    {
        try record("keep \(id)")
        return lock.withLock {
            if reanchorSummary.orphans.contains(where: { $0.id == id }) { reanchorSummary.total -= 1 }
            reanchorSummary.orphans.removeAll { $0.id == id }
            reanchorSummary.anchored = 0
            return FakeUndoStep([])
        }
    }

    private var importLog: [MarkupDocumentState] = []
    private var hiding = 0

    /// Zustände der Datei bei jedem Übernehmen aus dem PDF; nicht in `calls`, damit die
    /// anderen Tests ihre Aufrufe weiter genau prüfen.
    var imports: [MarkupDocumentState] { lock.withLock { importLog } }

    /// Wie viele Originale das Übernehmen ausblendet.
    var hiddenOnImport: Int {
        get { lock.withLock { hiding } }
        set { lock.withLock { hiding = newValue } }
    }

    func importPDF(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> Int
    {
        lock.withLock {
            importLog.append(ref.state)
            return hiding
        }
    }

    func refresh() async -> MarkupRefreshResult? {
        let (result, pause) = lock.withLock {
            refreshes += 1
            let result = refreshResults.isEmpty ? MarkupRefreshResult(changed: 0, evicted: 0) : refreshResults.removeFirst()
            return (result, refreshPause)
        }
        if pause > .zero { try? await Task.sleep(for: pause) }
        return result
    }

    func syncStatus() async throws(MarkupFailure) -> SyncSnapshot {
        let failure = lock.withLock { () -> MarkupFailure? in
            syncs += 1
            return failing
        }
        if let failure { throw failure }
        return sync
    }

    func createLibrary() async throws(MarkupFailure) -> Bool {
        try record("createLibrary")
        return lock.withLock {
            let created = syncSnapshot.libraryMissing
            syncSnapshot.libraryMissing = false
            return created
        }
    }

    func removeDevice(_ device: String) async throws(MarkupFailure) {
        try record("removeDevice \(device)")
        lock.withLock {
            removedDevices.append(device)
            syncSnapshot.devices.removeAll { $0.id == device }
        }
    }

    func backups() async throws(MarkupFailure) -> [LibraryBackup] {
        lock.withLock { backupList }
    }

    func restoreBackup(path: String) async throws(MarkupFailure) -> RestoredBackup {
        let outcome = lock.withLock { () -> Result<RestoredBackup, MarkupFailure> in
            restoredPaths.append(path)
            return restoreOutcome
        }
        return try outcome.get()
    }

    func setRoot(_ root: URL) {}

    // MARK: Tags und Lesezeichen

    private var news: SyncedReadingPlace?
    private var readingLog: [String] = []
    private var writesReading = true
    private var newsReads = 0

    /// Die jüngste Lesestelle über alle Geräte, wie `readingNews` sie meldet.
    var reading: SyncedReadingPlace? {
        get { lock.withLock { news } }
        set { lock.withLock { news = newValue } }
    }

    /// Ob `setReading` schreibt (true) oder der Kern nichts verlangt.
    var readingWrites: Bool {
        get { lock.withLock { writesReading } }
        set { lock.withLock { writesReading = newValue } }
    }

    /// Die Aufrufe von `setReading` und `setReadingNow`, getrennt von `calls`.
    var readingCalls: [String] { lock.withLock { readingLog } }

    /// Wie oft `readingNews` gefragt wurde.
    var readingNewsReads: Int { lock.withLock { newsReads } }

    func setReading(in ref: any MarkupDocumentRef, place: ReadingPlace, final: Bool, moved: Bool)
        async throws(MarkupFailure) -> Bool
    {
        let wrote = lock.withLock { () -> Bool in
            readingLog.append("reading \(place.page) \(final ? "final" : "on")\(moved ? "" : " unmoved")")
            // Unbewegt schreibt der Kern nur, solange kein Gerät eine Lesestelle hat.
            if !moved, news != nil { return false }
            guard writesReading else { return false }
            news = SyncedReadingPlace(
                page: place.page, offset: place.offset, mode: place.settings.mode, device: "dieses", own: true,
                deviceName: "Mac", timeMs: 1)
            return true
        }
        if wrote { (ref as? FakeMarkupDocument)?.state = .document }
        return wrote
    }

    func setReadingNow(in ref: any MarkupDocumentRef, place: ReadingPlace, moved: Bool) {
        lock.withLock { readingLog.append("readingNow \(place.page)\(moved ? "" : " unmoved")") }
    }

    func readingNews(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> SyncedReadingPlace? {
        lock.withLock {
            newsReads += 1
            return news
        }
    }

    /// Was der Store an Lesezeichen hält.
    var currentBookmarks: [BookmarkItem] { lock.withLock { marks } }

    /// Ein Lesezeichen, als hätte ein anderes Gerät es gesetzt.
    func add(_ bookmark: BookmarkItem) { lock.withLock { marks.append(bookmark) } }

    func bookmarks(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> [BookmarkItem] {
        lock.withLock { marks.sorted { ($0.page, $0.created ?? .distantPast) < ($1.page, $1.created ?? .distantPast) } }
    }

    func createBookmark(in ref: any MarkupDocumentRef, page: Int, name: String) async throws(MarkupFailure)
        -> NewBookmark
    {
        try record("bookmark \(page) \(name)")
        let item = lock.withLock { () -> BookmarkItem in
            next += 1
            let now = Date()
            let item = BookmarkItem(
                id: "b\(next)", page: page, name: name, time: now, author: nil, own: true, created: now)
            marks.append(item)
            return item
        }
        (ref as? FakeMarkupDocument)?.state = .document
        return NewBookmark(item: item, undo: FakeUndoStep([], bookmarks: [(item.id, nil)]))
    }

    func renameBookmark(_ id: String, name: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        try record("rename \(id) \(name)")
        return lock.withLock {
            let step = snapshot([id])
            guard let index = marks.firstIndex(where: { $0.id == id }) else { return nil }
            marks[index].name = name
            return step
        }
    }

    func addTag(_ id: String, tag: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        await waitForWrite()
        try await recordAndWait("tag \(id) \(tag)")
        return lock.withLock {
            let step = snapshot([id])
            if let index = items.firstIndex(where: { $0.id == id }) {
                guard !items[index].tags.contains(tag) else { return nil }
                items[index].tags.append(tag)
            } else if let index = marks.firstIndex(where: { $0.id == id }) {
                guard !marks[index].tags.contains(tag) else { return nil }
                marks[index].tags.append(tag)
            }
            return step
        }
    }

    func removeTag(_ id: String, tag: String) async throws(MarkupFailure) -> (any MarkupUndoStep)? {
        await waitForWrite()
        try await recordAndWait("untag \(id) \(tag)")
        return lock.withLock {
            let step = snapshot([id])
            if let index = items.firstIndex(where: { $0.id == id }) {
                items[index].tags.removeAll { $0 == tag }
            } else if let index = marks.firstIndex(where: { $0.id == id }) {
                marks[index].tags.removeAll { $0 == tag }
            }
            return step
        }
    }

    /// Wie der Kern: Rand und führendes # weg, Schreibung eines bekannten Tags.
    func normalizeTag(_ input: String, known: [String]) -> String? {
        let tag = input.drop { $0 == "#" || $0.isWhitespace }.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !tag.isEmpty else { return nil }
        let usable = known.filter { !$0.hasPrefix("#") }
        return usable.first { $0 == tag } ?? usable.first { $0.lowercased() == tag.lowercased() } ?? tag
    }

    /// Wie der Kern, einfach gerechnet: innerhalb eines Filters „oder“, zwischen „und“.
    func filterList(_ entries: [AnnotationEntry], filter: AnnotationFilter, palette: [String])
        -> AnnotationListResult
    {
        func admits(_ entry: AnnotationEntry) -> Bool {
            (filter.kinds.isEmpty || filter.kinds.contains(entry.kind))
                && (filter.colors.isEmpty || entry.color.map { filter.colors.contains($0.uppercased()) } == true)
                && (filter.tags.isEmpty || entry.tags.contains { filter.tags.contains($0) })
                && (filter.authors.isEmpty || filter.authors.contains(entry.author))
        }
        func counts<Value: Hashable>(_ values: [Value]) -> [AnnotationCount<Value>] {
            var order: [Value] = []
            var number: [Value: Int] = [:]
            for value in values {
                if number[value] == nil { order.append(value) }
                number[value, default: 0] += 1
            }
            return order.map { AnnotationCount(value: $0, count: number[$0] ?? 0) }
        }
        let kinds = counts(entries.map(\.kind)).sorted {
            (AnnotationKind.allCases.firstIndex(of: $0.value) ?? 0) < (AnnotationKind.allCases.firstIndex(of: $1.value) ?? 0)
        }
        let place = { (color: String) in palette.firstIndex(of: color) ?? Int.max }
        let colors = counts(entries.compactMap { $0.color?.uppercased() }).sorted {
            (place($0.value), $0.value) < (place($1.value), $1.value)
        }
        let tags = counts(entries.flatMap { Array(Set($0.tags)) }).sorted { $0.value.lowercased() < $1.value.lowercased() }
        let authors = counts(entries.map(\.author))
        return AnnotationListResult(
            visible: entries.filter(admits).map(\.id), kinds: kinds, colors: colors, tags: tags, authors: authors)
    }
}

/// Eine Bibliothek unter `/Bibliothek`; ihr Store entsteht ohne Begleitordner erst mit
/// `create`. Jede andere Datei hat ihre Markierungen in der Ablage für Einzeldateien
/// (`single`), ebenso erst mit `create`.
@MainActor
final class FakeLibraries: MarkupLibraries {
    let store = FakeMarkupStore()
    let single = FakeMarkupStore()
    /// Ob es den Begleitordner schon gibt.
    var exists = false
    /// Ob es die Ablage für Einzeldateien schon gibt.
    var singleExists = false
    /// Ob die Bibliothek gerade nicht erreichbar ist.
    var unreachable = false
    private(set) var opened: [Bool] = []
    private(set) var singleOpened: [Bool] = []
    var failure: MarkupFailure?

    /// Wenn gesetzt, liegt jede Datei dort.
    var placeOverride: MarkupPlace?

    func markupPlace(of url: URL) -> MarkupPlace {
        if let placeOverride { return placeOverride }
        let path = url.standardizedFileURL.path
        guard path.hasPrefix("/Bibliothek/") else { return .single(url) }
        return unreachable ? .unreachable : .library(id: "lib", path: String(path.dropFirst("/Bibliothek/".count)))
    }

    /// Mit `holdOpening` wartet das Anlegen eines Stores (`create`), bis `releaseOpening` kommt.
    private var openingHeld = false
    private var openingWaiting: [CheckedContinuation<Void, Never>] = []

    func holdOpening() { openingHeld = true }

    var openingWaitingCount: Int { openingWaiting.count }

    func releaseOpening() {
        openingHeld = false
        let waiting = openingWaiting
        openingWaiting = []
        for continuation in waiting { continuation.resume() }
    }

    func markupStore(for place: MarkupPlace, create: Bool) async throws(MarkupFailure) -> (any MarkupStore)? {
        if create, openingHeld { await withCheckedContinuation { openingWaiting.append($0) } }
        switch place {
        case .library:
            opened.append(create)
            if let failure { throw failure }
            guard exists || create else { return nil }
            exists = true
            return store
        case .single:
            singleOpened.append(create)
            if let failure { throw failure }
            guard singleExists || create else { return nil }
            singleExists = true
            return single
        case .unreachable:
            throw .failed("nicht erreichbar")
        }
    }

    /// Wie oft ein Rückgängig alle Hälften neu zeigen ließ.
    private(set) var changes = 0

    func markupsChanged() { changes += 1 }
}

@MainActor
final class MarkupModelTests: XCTestCase {
    private let file = URL(fileURLWithPath: "/Bibliothek/Statistik/Skript.pdf")
    private var copied: [String] = []

    private func model(_ libraries: FakeLibraries) -> MarkupModel {
        MarkupModel(libraries: libraries, copyText: { [weak self] in self?.copied.append($0) })
    }

    /// Wartet, bis `condition` gilt, höchstens fünf Sekunden (die Notiz wartet zwei).
    private func eventually(
        _ condition: @autoclosure () -> Bool, file: StaticString = #filePath, line: UInt = #line
    ) async {
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(2))
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }

    /// Wählt die Zeichen 2 bis 6 auf Seite 1 aus und lässt los.
    private func select(_ model: MarkupModel) async {
        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 400), tolerance: 3)
        await model.moveSelection(to: CGPoint(x: 132, y: 402))
        model.endSelection(at: CGPoint(x: 200, y: 300))
    }

    /// Ein wartendes Schreiben der Lesestelle, das älter ist als das sofortige beim Wechsel
    /// in den Hintergrund, entfällt; ein späteres gilt wieder (#40).
    func testAWaitingOlderReadingWriteGivesWayToOneWrittenAtOnce() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 20), url: file, localPlace: true)
        await eventually(model.availability == .ready)
        let place = { (page: Int) in ReadingPlace(page: page, offset: 0, settings: ViewSettings()) }
        model.saveReading(place(3), final: false)
        model.saveReading(place(4), final: false)
        model.saveReading(place(5), final: true, wait: true)
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(libraries.store.readingCalls, ["readingNow 5"])

        model.saveReading(place(6), final: false)
        await eventually(libraries.store.readingCalls == ["readingNow 5", "reading 6 on"])
    }

    /// Ohne Begleitordner zeigt die Datei nichts und öffnet nichts an; die erste Markierung
    /// legt ihn an, erkennt die Datei und schreibt in Art und Farbe der Wahl.
    func testFirstMarkupCreatesTheCompanionFolder() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        XCTAssertEqual(libraries.opened, [false])
        XCTAssertTrue(libraries.store.calls.isEmpty)

        await select(model)
        XCTAssertEqual(model.selection?.range, 2..<6)
        XCTAssertEqual(model.selection?.rects, [CGRect(x: 92, y: 396, width: 40, height: 12)])
        XCTAssertEqual(model.menu, MarkupModel.Menu(target: .selection, location: CGPoint(x: 200, y: 300)))

        await model.choose(color: MarkupColor.defaults[2])
        XCTAssertEqual(libraries.opened, [false, true])
        XCTAssertEqual(
            libraries.store.calls, ["identify Statistik/Skript.pdf", "create 1 2..<6 highlight #0A84FF"])
        XCTAssertEqual(model.markups.map(\.color), ["#0A84FF"])
        XCTAssertNil(model.selection)
        XCTAssertNil(model.menu)

        // Die nächste Auswahl nimmt die zuletzt gewählte Farbe, mit der gewählten Art.
        await select(model)
        await model.choose(type: .underline)
        XCTAssertEqual(libraries.store.calls.last, "create 1 2..<6 underline #0A84FF")
        XCTAssertEqual(libraries.opened, [false, true], "der Store bleibt")
    }

    /// Ziehen außerhalb des Texts beginnt keine Auswahl; eine leere Auswahl verschwindet beim
    /// Loslassen; Escape und Tippen daneben schließen Auswahl und Menü.
    func testSelectionNeedsTextAndCloses() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)

        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 300), tolerance: 3)
        XCTAssertNil(model.selection)
        await model.moveSelection(to: CGPoint(x: 132, y: 400))
        XCTAssertNil(model.selection)

        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 400), tolerance: 3)
        model.endSelection(at: .zero)
        XCTAssertNil(model.selection)
        XCTAssertNil(model.menu)

        await select(model)
        XCTAssertNotNil(model.menu)
        model.viewMoved()
        XCTAssertNil(model.menu, "Scrollen schließt das Menü")
        XCTAssertNotNil(model.selection)
        XCTAssertTrue(model.tapped(page: 1, point: CGPoint(x: 300, y: 100), tolerance: 2, location: .zero))
        XCTAssertNil(model.selection)
        XCTAssertFalse(model.tapped(page: 1, point: CGPoint(x: 300, y: 100), tolerance: 2, location: .zero))

        // Ziehen über den Rand der Seite hinaus bleibt am nächsten Zeichen.
        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 400), tolerance: 3)
        await model.moveSelection(to: CGPoint(x: 900, y: 2000))
        XCTAssertEqual(model.selection?.range, 2..<40)
        model.clearSelection()
        XCTAssertNil(model.selection)
    }

    /// Kopieren nimmt den Text der Auswahl, an einer Markierung ihr Zitat.
    func testCopyTakesSelectionOrQuote() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready && model.canCopy)
        await select(model)
        await model.copy()
        XCTAssertEqual(copied, ["Zeichen 2 bis 6"])
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertTrue(model.tapped(page: 1, point: CGPoint(x: 100, y: 402), tolerance: 0, location: .zero))
        await model.copy()
        XCTAssertEqual(copied.last, "Wort")
    }

    /// Verbietet das PDF das Kopieren, kopieren weder Auswahl noch Markierung etwas; ein
    /// anderes Dokument ohne Verbot gibt es wieder frei (#284).
    func testCopyDeniedByThePDFCopiesNothing() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        let locked = FakeRenderer(pages: 3)
        await locked.denyCopy()
        model.setDocument(locked, url: file)
        await eventually(model.availability == .ready)
        // Die Antwort des Kerns abwarten: sie darf `canCopy` nicht freigeben.
        let answered = await locked.copyAllowed()
        XCTAssertFalse(answered)
        await Task.yield()
        XCTAssertFalse(model.canCopy)
        await select(model)
        XCTAssertNotNil(model.menu)
        await model.copy()
        XCTAssertEqual(copied, [])
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertTrue(model.tapped(page: 1, point: CGPoint(x: 100, y: 402), tolerance: 0, location: .zero))
        XCTAssertNotNil(model.menuMarkup)
        await model.copy()
        XCTAssertEqual(copied, [])

        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.canCopy)
    }

    /// Beim Wechsel von einem erlaubten zu einem gesperrten Dokument ist Kopieren sofort
    /// gesperrt, und eine verspätete Antwort des alten Dokuments gibt es nicht wieder frei
    /// (#284).
    func testALateAnswerOfThePreviousDocumentDoesNotUnlockCopy() async {
        let model = model(FakeLibraries())
        let allowed = FakeRenderer(pages: 3)
        await allowed.holdCopy()
        model.setDocument(allowed, url: file)
        var waiting = 0
        for _ in 0..<500 where waiting == 0 {
            waiting = await allowed.copyWaitingCount
            if waiting == 0 { try? await Task.sleep(for: .milliseconds(2)) }
        }
        XCTAssertEqual(waiting, 1)

        let locked = FakeRenderer(pages: 3)
        await locked.denyCopy()
        model.setDocument(locked, url: file)
        XCTAssertFalse(model.canCopy)
        // Die alte Antwort (erlaubt) kommt erst jetzt und zählt nicht mehr.
        await allowed.releaseCopy()
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertFalse(model.canCopy)
        await select(model)
        await model.copy()
        XCTAssertEqual(copied, [])

        // Erlaubt geladen, dann ein gesperrtes, dessen Antwort noch aussteht: schon gesperrt.
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.canCopy)
        let pending = FakeRenderer(pages: 3)
        await pending.holdCopy()
        model.setDocument(pending, url: file)
        XCTAssertFalse(model.canCopy)
        await pending.releaseCopy()
        await eventually(model.canCopy)
    }

    /// An einer Markierung ändern Farbe und Art sie, Löschen entfernt sie.
    func testChangeAndDeleteAMarkup() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        guard let id = model.markups.first?.id else { return XCTFail("keine Markierung") }

        // Rechtsklick (oder Tippen) daneben trifft nichts, auf ihr öffnet ihr Menü.
        XCTAssertFalse(model.openMenu(page: 1, point: CGPoint(x: 200, y: 402), tolerance: 1, location: .zero))
        XCTAssertFalse(model.openMenu(page: 2, point: CGPoint(x: 100, y: 402), tolerance: 1, location: .zero))
        XCTAssertTrue(model.openMenu(page: 1, point: CGPoint(x: 133, y: 402), tolerance: 2, location: .zero))
        XCTAssertEqual(model.menuMarkup?.id, id)
        await model.choose(color: MarkupColor.defaults[3])
        await model.choose(type: .strikeout)
        XCTAssertEqual(model.markups.first?.color, "#FF453A")
        XCTAssertEqual(model.markups.first?.type, .strikeout)
        XCTAssertEqual(model.markups.first?.opacity, 1)
        // Dieselbe Farbe noch einmal schreibt nichts.
        let before = libraries.store.calls.count
        await model.choose(color: MarkupColor.defaults[3])
        XCTAssertEqual(libraries.store.calls.count, before)

        await model.deleteMarkup()
        XCTAssertTrue(model.markups.isEmpty)
        XCTAssertEqual(libraries.store.calls.last, "delete \(id)")
        XCTAssertNil(model.menu)
    }

    /// Die Notiz wird nach der Pause geschrieben, beim Schließen sofort, und leer entfernt.
    func testNoteIsWrittenAfterThePauseAndOnClose() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.openNote()
        guard let id = model.markups.first?.id, let editor = model.note else { return XCTFail("keine Notiz") }
        XCTAssertEqual(editor.markup, id)
        XCTAssertTrue(editor.editing, "eine neue Notiz beginnt beim Tippen")

        model.editNote("Gilt **nur** hier")
        XCTAssertFalse(libraries.store.calls.contains { $0.hasPrefix("note") }, "noch in der Pause")
        await eventually(libraries.store.calls.contains("note \(id) Gilt **nur** hier []"))
        await eventually(model.markups.first?.note == "Gilt **nur** hier")

        model.editNote("Neu")
        model.closeNote()
        XCTAssertNil(model.note)
        await eventually(libraries.store.calls.last == "note \(id) Neu []")

        // Wieder geöffnet zeigt sie den Text (Markdown), ein leerer Text entfernt sie.
        model.openNote(for: id, at: .zero)
        XCTAssertEqual(model.note?.text, "Neu")
        XCTAssertEqual(model.note?.editing, false)
        model.editNote("  ")
        model.closeNote()
        await eventually(libraries.store.calls.last == "note \(id) - []")
        XCTAssertNil(model.markups.first?.note)
    }

    /// Eine offene Notiz wird geschrieben, auch wenn die Hälfte ein anderes Dokument zeigt.
    func testNoteIsWrittenWhenTheDocumentChanges() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.openNote()
        guard let id = model.markups.first?.id else { return XCTFail("keine Markierung") }
        model.editNote("Kurz vor dem Wechsel")
        model.setDocument(FakeRenderer(pages: 1), url: URL(fileURLWithPath: "/Bibliothek/b.pdf"))
        await eventually(libraries.store.calls.contains("note \(id) Kurz vor dem Wechsel []"))
    }

    /// Scheitert das Schreiben einer Notiz in den Store eines vorigen Dokuments, weil dessen
    /// Bibliothek fehlt, bleibt das neue Dokument bereit (#238).
    func testUnreachableOldDocumentLeavesTheNewOneAlone() async {
        let libraries = FakeLibraries()
        libraries.singleExists = true
        libraries.single.state = .document
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.openNote()
        model.editNote("Kurz vor dem Wechsel")
        libraries.store.failure = .unreachable
        model.setDocument(FakeRenderer(pages: 1), url: URL(fileURLWithPath: "/Downloads/a.pdf"))
        await eventually(model.availability == .ready)
        await eventually(model.message != nil)
        XCTAssertEqual(model.availability, .ready)
        XCTAssertTrue(model.isSingleFile)
    }

    /// Eine offene Notiz bleibt mit ihrem Text stehen, wenn die Bibliothek unerreichbar wird, und
    /// wird geschrieben, sobald sie zurück ist (#238).
    func testOpenNoteSurvivesAnUnreachableLibrary() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.openNote()
        guard let id = model.markups.first?.id else { return XCTFail("keine Markierung") }
        libraries.unreachable = true
        libraries.store.failure = .unreachable
        model.reload()
        XCTAssertEqual(model.availability, .unreachable)
        XCTAssertNil(model.tool)
        // Weiter getippt: Das Schreiben nach der Pause scheitert, der Text bleibt stehen.
        model.editNote("Während der Trennung")
        let call = "note \(id) Während der Trennung []"
        await eventually(libraries.store.calls.contains(call))
        XCTAssertEqual(model.note?.text, "Während der Trennung")
        XCTAssertEqual(model.availability, .unreachable)

        libraries.unreachable = false
        libraries.store.failure = nil
        model.reload()
        await eventually(libraries.store.calls.filter { $0 == call }.count == 2)
        await eventually(libraries.store.notes[id] == "Während der Trennung")
        await eventually(model.availability == .ready)
    }

    /// Trifft der Fehler eines Schreibens erst ein, wenn die Bibliothek schon zurück ist, bleibt das
    /// Dokument bereit, und der Text der offenen Notiz wird geschrieben (#353).
    func testLateFailureAfterTheReturnKeepsTheDocumentReady() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.openNote()
        guard let id = model.markups.first?.id else { return XCTFail("keine Markierung") }
        libraries.unreachable = true
        libraries.store.failure = .unreachable
        model.reload()
        libraries.store.holdAnswers()
        model.editNote("Während der Trennung")
        await eventually(libraries.store.answersWaitingCount == 1)

        libraries.unreachable = false
        libraries.store.failure = nil
        model.reload()
        await eventually(model.availability == .ready)
        libraries.store.releaseAnswers()
        await eventually(libraries.store.notes[id] == "Während der Trennung")
        XCTAssertEqual(model.availability, .ready)
        XCTAssertEqual(model.note?.text, "Während der Trennung")

        // Fällt die Bibliothek danach wieder weg, gilt der Fehler wie zuvor.
        libraries.store.failure = .unreachable
        model.editNote("Noch einmal weg")
        model.setNoteEditing(false)
        await eventually(model.availability == .unreachable)
    }

    /// Dasselbe ohne offene Notiz: Die Datei lädt nach der Rückkehr neu, der verspätete Fehler
    /// eines Verschiebens zeigt nur seine Meldung (#353).
    func testLateFailureOfAMoveAfterTheReturnOnlyShowsItsMessage() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .shape(.rect)
        model.beginShapeDrag(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 200, y: 160))
        await model.endShapeDrag()
        libraries.store.failure = .unreachable
        libraries.store.holdAnswers()
        model.beginShapeDrag(page: 1, point: CGPoint(x: 100, y: 130), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 120, y: 140))
        let move = Task { await model.endShapeDrag() }
        await eventually(libraries.store.answersWaitingCount == 1)

        libraries.unreachable = true
        model.reload()
        XCTAssertEqual(model.availability, .unreachable)
        libraries.unreachable = false
        libraries.store.failure = nil
        model.reload()
        await eventually(model.availability == .ready)
        libraries.store.releaseAnswers()
        await move.value
        XCTAssertEqual(model.availability, .ready)
        XCTAssertNotNil(model.message)
        XCTAssertEqual(model.markups.count, 1)
    }

    /// Andere Fassungen: Übernehmen setzt ihren Text, Verwerfen behält den eigenen; beide
    /// nennen die Fassung.
    func testOtherVersionsAreTakenOrDropped() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let corners = MarkupCorners(
            topLeft: CGPoint(x: 72, y: 396), topRight: CGPoint(x: 112, y: 396),
            bottomLeft: CGPoint(x: 72, y: 408), bottomRight: CGPoint(x: 112, y: 408))
        libraries.store.add(
            MarkupItem(
                id: "a", type: .highlight, color: "#FFD60A", opacity: 0.4, page: 0, corners: [corners],
                chars: 0..<4, quote: "Wort", note: "Mac",
                otherNotes: [NoteVersion(version: "v1", text: "iPad"), NoteVersion(version: "v2", text: nil)],
                time: nil, author: nil, own: false))
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.markups.count == 1)
        XCTAssertEqual(libraries.opened, [false])
        model.openNote(for: "a", at: .zero)
        await model.takeVersion(NoteVersion(version: "v1", text: "iPad"))
        XCTAssertEqual(libraries.store.calls.last, "note a iPad [\"v1\"]")
        XCTAssertEqual(model.markups.first?.note, "iPad")
        XCTAssertEqual(model.markups.first?.otherNotes.map(\.version), ["v2"])
        await model.discardVersion(NoteVersion(version: "v2", text: nil))
        XCTAssertEqual(libraries.store.calls.last, "note a iPad [\"v2\"]")
        XCTAssertEqual(model.markups.first?.otherNotes, [])
    }

    /// Eine Kopie markiert erst nach dem Übernehmen; ohne Bibliotheken der App markiert keine
    /// Datei, kopieren geht dort trotzdem.
    func testCopiesAndFilesOutsideALibrary() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .copy
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .copy)
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertFalse(libraries.store.calls.contains { $0.hasPrefix("create") })
        await model.adoptCopy()
        XCTAssertEqual(model.availability, .ready)
        XCTAssertEqual(libraries.store.calls.last, "adopt")
        XCTAssertTrue(model.canEmbed, "übernommen ist sie ein Dokument (#331)")

        let outside = MarkupModel(copyText: { [weak self] in self?.copied.append($0) })
        outside.setDocument(FakeRenderer(pages: 3), url: URL(fileURLWithPath: "/Downloads/a.pdf"))
        XCTAssertEqual(outside.availability, .outsideLibrary)
        // Das Recht zum Kopieren gilt auch außerhalb einer Bibliothek (#284).
        await eventually(outside.canCopy)
        await select(outside)
        XCTAssertNotNil(outside.menu)
        XCTAssertFalse(outside.canMark)
        await outside.copy()
        XCTAssertEqual(copied, ["Zeichen 2 bis 6"])
    }

    /// Eine Datei außerhalb jeder Bibliothek markiert wie eine darin, in der Ablage für
    /// Einzeldateien; die erste Markierung legt sie an, die Bibliothek bleibt unberührt (#164).
    func testSingleFilesAreMarkedInTheirOwnStore() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        let downloads = URL(fileURLWithPath: "/Downloads/a.pdf")
        model.setDocument(FakeRenderer(pages: 3), url: downloads)
        await eventually(model.availability == .ready)
        XCTAssertTrue(model.isSingleFile)
        XCTAssertEqual(libraries.singleOpened, [false])
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertEqual(libraries.singleOpened, [false, true])
        XCTAssertEqual(libraries.single.calls, ["identify file /Downloads/a.pdf", "create 1 2..<6 highlight #FFD60A"])
        XCTAssertEqual(model.markups.count, 1)
        XCTAssertEqual(libraries.opened, [], "die Bibliothek bleibt unberührt")
        XCTAssertTrue(libraries.store.calls.isEmpty)
    }

    /// Eine Datei einer nicht erreichbaren Bibliothek markiert nicht und öffnet keinen Store;
    /// ist die Bibliothek wieder da, lädt sie aus ihr (#164).
    func testUnreachableLibraryMarksOnceItIsBack() async {
        let libraries = FakeLibraries()
        libraries.unreachable = true
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        XCTAssertEqual(model.availability, .unreachable)
        await select(model)
        XCTAssertNotNil(model.menu)
        XCTAssertFalse(model.canMark)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertEqual(libraries.opened, [])
        XCTAssertEqual(libraries.singleOpened, [], "nicht in die Ablage für Einzeldateien")
        model.reload()
        XCTAssertEqual(model.availability, .unreachable)

        libraries.unreachable = false
        libraries.exists = true
        libraries.store.state = .document
        model.reload()
        await eventually(model.availability == .ready)
        XCTAssertEqual(libraries.opened, [false])
        XCTAssertEqual(libraries.store.calls, ["identify Statistik/Skript.pdf"])
        XCTAssertFalse(model.isSingleFile)
    }

    /// Wird die Bibliothek eines offenen Dokuments unerreichbar (ausgehängt, weggezogen), zeigt
    /// es den Hinweis, das Werkzeug ist aus, und nichts wird geschrieben; ist sie zurück, geht
    /// es ohne Zutun weiter (#238).
    func testLibraryGoingUnreachableStopsMarking() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        model.tool = .ink(.marker)
        let calls = libraries.store.calls.count

        libraries.unreachable = true
        model.reload()
        XCTAssertEqual(model.availability, .unreachable)
        XCTAssertNil(model.tool)
        XCTAssertFalse(model.canMark)
        XCTAssertNil(model.message, "kein Fehlerdialog")
        model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 50, y: 50)))
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertEqual(libraries.store.calls.count, calls, "nichts geschrieben")
        XCTAssertEqual(libraries.singleOpened, [], "nicht in die Ablage für Einzeldateien")

        libraries.unreachable = false
        model.reload()
        await eventually(model.availability == .ready)
        XCTAssertFalse(model.isSingleFile)
    }

    /// Merkt erst der Kern beim Schreiben, dass die Bibliothek fehlt, wechselt das Dokument in
    /// den Hinweis und nennt ihn statt eines Dateifehlers (#238).
    func testUnreachableWhileWritingShowsTheHint() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        libraries.store.failure = .unreachable
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertEqual(model.availability, .unreachable)
        XCTAssertEqual(model.message, String(localized: "Die Bibliothek dieser Datei ist nicht erreichbar."))
        XCTAssertNil(model.tool)

        libraries.store.failure = nil
        model.reload()
        await eventually(model.availability == .ready)
    }

    /// Eine neue Pop-up-Notiz, deren erstes Zeichen erst nach dem Wegfall der Bibliothek kam,
    /// entsteht nach ihrer Rückkehr mit diesem Text (#238).
    func testNewNoteTypedWhileAwayIsCreatedOnReturn() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        model.tool = .note
        model.tapped(page: 1, point: CGPoint(x: 300, y: 200), tolerance: 1, location: .zero)
        await eventually(model.note != nil)

        libraries.unreachable = true
        libraries.store.failure = .unreachable
        model.reload()
        XCTAssertEqual(model.availability, .unreachable)
        model.editNote("H")
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertFalse(model.markups.contains { $0.type == .note }, "noch nicht angelegt")
        XCTAssertEqual(model.note?.text, "H")

        libraries.unreachable = false
        libraries.store.failure = nil
        model.reload()
        await eventually(model.markups.contains { $0.type == .note })
        await eventually(model.availability == .ready)
        let created = libraries.store.calls.filter { $0.hasPrefix("shape") && $0.hasSuffix(" H") }
        XCTAssertFalse(created.isEmpty)
        XCTAssertNotNil(model.note, "die Notiz bleibt offen")
        XCTAssertNil(model.note?.place, "jetzt eine angelegte Notiz")
    }

    /// Eine Lesestelle eines anderen Geräts, wie sie die Bibliothek anbieten würde.
    private static let otherDevice = SyncedReadingPlace(
        page: 7, offset: 0, mode: .continuous, device: "anderes", own: false, deviceName: "iPad",
        timeMs: 2)

    /// Eine Einzeldatei liest und schreibt keine Lesestelle über alle Geräte: Ihre Ablage
    /// synchronisiert nicht, die Stelle bleibt in `reading.json` (#40, #164).
    func testSingleFileHasNoReadingAcrossDevices() async {
        let libraries = FakeLibraries()
        libraries.singleExists = true
        libraries.single.state = .document
        libraries.single.reading = Self.otherDevice
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 20), url: URL(fileURLWithPath: "/Downloads/a.pdf"))
        await eventually(model.availability == .ready)
        XCTAssertTrue(model.isSingleFile)
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(libraries.single.readingNewsReads, 0)
        XCTAssertNil(model.readingOffer)

        let place = { (page: Int) in ReadingPlace(page: page, offset: 0, settings: ViewSettings()) }
        model.saveReading(place(3), final: false)
        model.saveReading(place(4), final: true)
        model.saveReading(place(5), final: true, wait: true)
        model.saveReading(place(5), final: true, moved: false)
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(libraries.single.readingCalls, [])
        XCTAssertEqual(libraries.store.readingCalls, [])
        XCTAssertEqual(libraries.opened, [], "die Bibliothek bleibt unberührt")
    }

    /// Eine Datei einer nicht erreichbaren Bibliothek liest und schreibt keine Lesestelle
    /// über alle Geräte und öffnet dafür keinen Store (#40, #164).
    func testUnreachableLibraryHasNoReadingAcrossDevices() async {
        let libraries = FakeLibraries()
        libraries.unreachable = true
        libraries.exists = true
        libraries.store.state = .document
        libraries.store.reading = Self.otherDevice
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 20), url: file)
        XCTAssertEqual(model.availability, .unreachable)

        let place = { (page: Int) in ReadingPlace(page: page, offset: 0, settings: ViewSettings()) }
        model.saveReading(place(3), final: false)
        model.saveReading(place(4), final: true)
        model.saveReading(place(5), final: true, wait: true)
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(libraries.store.readingCalls, [])
        XCTAssertEqual(libraries.store.readingNewsReads, 0)
        XCTAssertNil(model.readingOffer)
        XCTAssertEqual(libraries.opened, [])
        XCTAssertEqual(libraries.singleOpened, [], "nicht in die Ablage für Einzeldateien")
    }

    /// Kommt eine offene Einzeldatei in eine Bibliothek, gilt nichts mehr aus der Ablage für
    /// Einzeldateien: Markierungen, Verwaiste und Hinweis sind weg, gelesen wird die Bibliothek.
    func testASingleFileThatJoinsALibraryForgetsItsStore() async {
        let libraries = FakeLibraries()
        libraries.singleExists = true
        libraries.single.state = .document
        libraries.single.add(
            MarkupItem(
                id: "s", type: .highlight, color: "#FFD60A", opacity: 0.4, page: 0, corners: [], chars: 0..<4,
                quote: "Wort", note: nil, otherNotes: [], time: nil, author: nil, own: true))
        libraries.single.reanchorResult = ReanchorSummary(
            total: 2, found: 1, anchored: 0,
            orphans: [
                OrphanItem(
                    id: "o", type: .highlight, color: "#FFD60A", quote: "weg", page: 0, note: false, reason: .notFound,
                    suggestion: nil)
            ], newVersion: false, pagesNow: 3)
        let model = model(libraries)
        let downloads = URL(fileURLWithPath: "/Downloads/a.pdf")
        model.setDocument(FakeRenderer(pages: 3), url: downloads)
        await eventually(model.markups.count == 1 && model.reanchorNotice != nil)
        XCTAssertEqual(model.orphans.map(\.id), ["o"])

        // Der Ordner kommt als Bibliothek dazu (die Attrappe ordnet die Datei jetzt ihr zu).
        libraries.placeOverride = .library(id: "lib", path: "a.pdf")
        model.reload()
        XCTAssertTrue(model.markups.isEmpty)
        XCTAssertTrue(model.orphans.isEmpty)
        XCTAssertNil(model.reanchorNotice)
        XCTAssertFalse(model.isSingleFile)
        await eventually(model.availability == .ready)
        XCTAssertEqual(libraries.opened, [false])
    }

    /// Eine mehrdeutige Datei zeigt die Kandidaten; das gewählte fehlende Dokument macht sie
    /// markierbar, ein vorhandenes zur Kopie, die nach dem Übernehmen markiert (#164).
    func testAmbiguousFileOffersItsCandidates() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .ambiguous
        let candidates = [
            MarkupCandidate(id: "a", path: "Statistik/Blatt 3.pdf", pages: 4, annotations: 12, present: false),
            MarkupCandidate(id: "b", path: "Statistik/Blatt 4.pdf", pages: 4, annotations: 3, present: true),
        ]
        libraries.store.candidatesResult = candidates
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ambiguous)
        XCTAssertEqual(libraries.store.imports, [], "eine mehrdeutige Datei liest nichts aus dem PDF")
        await model.showCandidates()
        XCTAssertTrue(model.showsCandidates)
        XCTAssertEqual(model.candidates, candidates)
        // Ohne Kandidaten (alle im Papierkorb) bleibt „Neues Dokument“.
        libraries.store.candidatesResult = []
        model.showsCandidates = false
        await model.showCandidates()
        XCTAssertTrue(model.showsCandidates)
        XCTAssertEqual(model.candidates, [])
        libraries.store.candidatesResult = candidates

        let reanchors = libraries.store.reanchorCount
        await model.chooseCandidate("a")
        XCTAssertFalse(model.showsCandidates)
        await eventually(model.availability == .ready)
        await eventually(libraries.store.reanchorCount > reanchors)
        XCTAssertTrue(libraries.store.calls.contains("choose a"))
        XCTAssertEqual(libraries.store.imports, [.document], "nach der Wahl wie ein Dokument")

        // Ein vorhandenes Dokument gewählt: eine Kopie, auch nach dem nächsten Einlesen.
        libraries.store.chosenState = .copy
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ambiguous)
        await model.showCandidates()
        await model.chooseCandidate("b")
        await eventually(model.availability == .copy)
        model.reload()
        await eventually(libraries.store.calls.filter { $0.hasPrefix("identify") }.count == 4)
        await eventually(model.availability == .copy)
        await model.adoptCopy()
        XCTAssertEqual(libraries.store.calls.last, "adopt")
        XCTAssertEqual(model.availability, .ready)

        // Ein neues Dokument.
        libraries.store.chosenState = .document
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ambiguous)
        await model.chooseCandidate(nil)
        XCTAssertTrue(libraries.store.calls.contains("choose neu"))
        await eventually(model.availability == .ready)
    }

    /// Die Annotationen des PDFs werden einmal je geöffnetem Dokument übernommen, nur mit
    /// Begleitordner und nicht für eine Kopie; blendet die Engine dabei Originale aus,
    /// rendert die Ansicht neu.
    func testAnnotationsOfThePDFAreTakenOverOncePerDocument() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        XCTAssertEqual(libraries.store.imports, [], "ohne Begleitordner nichts")

        libraries.exists = true
        libraries.store.hiddenOnImport = 2
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.pdfRevision == 1)
        XCTAssertEqual(libraries.store.imports, [.unknown])
        model.reload()
        await eventually(libraries.store.calls.filter { $0.hasPrefix("identify") }.count == 2)
        await eventually(model.availability == .ready)
        XCTAssertEqual(libraries.store.imports, [.unknown], "einmal je Dokument")

        libraries.store.hiddenOnImport = 0
        libraries.store.state = .document
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(libraries.store.imports.count == 2)
        await eventually(model.availability == .ready)
        XCTAssertEqual(model.pdfRevision, 1, "nichts ausgeblendet, nichts neu")

        libraries.store.state = .copy
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .copy)
        XCTAssertEqual(libraries.store.imports, [.unknown, .document], "eine Kopie liest nichts")
    }

    /// Scheitert das Schreiben, steht eine Meldung da und nichts ist markiert; eine noch nicht
    /// geladene Datei versucht das nächste Einlesen erneut.
    func testFailuresAndRetry() async {
        let libraries = FakeLibraries()
        libraries.failure = .notDownloaded
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(libraries.opened.count == 1)
        await eventually(model.availability == .loading)
        libraries.failure = nil
        model.reload()
        await eventually(model.availability == .ready)

        libraries.store.failure = .failed("Platte voll")
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertTrue(model.markups.isEmpty)
        XCTAssertEqual(model.message, MarkupFailure.failed("Platte voll").message)
    }

    /// Eine neue Bedeutung gilt nach dem Schreiben; vor dem ersten Begleitordner gibt es
    /// eine Meldung.
    func testMeaningOfAColor() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await model.setMeaning("Prüfung", for: MarkupColor.defaults[2])
        XCTAssertNotNil(model.message)
        model.message = nil
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        await model.setMeaning("  Prüfung ", for: MarkupColor.defaults[2])
        XCTAssertEqual(model.colors[2].meaning, "Prüfung")
        XCTAssertEqual(libraries.store.calls.last, "colors")
        // Was inzwischen an einer anderen Farbe geändert wurde, bleibt.
        var elsewhere = model.colors
        elsewhere[0].meaning = "Klausur"
        try? await libraries.store.setColors(elsewhere)
        await model.setMeaning("Frage", for: MarkupColor.defaults[2])
        XCTAssertEqual(model.colors[0].meaning, "Klausur")
        XCTAssertEqual(model.colors[2].meaning, "Frage")
        await model.setMeaning("", for: MarkupColor.defaults[2])
        XCTAssertNil(model.colors[2].meaning)
    }

    /// Wenige Punkte neben einem Viereck zählen nur mit Toleranz; ein gedrehtes Viereck
    /// trifft nur in seinem Umriss.
    func testHitTestOfCorners() {
        let corners = MarkupCorners(
            topLeft: CGPoint(x: 10, y: 10), topRight: CGPoint(x: 50, y: 10),
            bottomLeft: CGPoint(x: 10, y: 22), bottomRight: CGPoint(x: 50, y: 22))
        XCTAssertTrue(corners.contains(CGPoint(x: 30, y: 16)))
        XCTAssertFalse(corners.contains(CGPoint(x: 52, y: 16)))
        XCTAssertTrue(corners.contains(CGPoint(x: 52, y: 16), tolerance: 3))
        // Um 90 Grad gedreht: die Zeile läuft senkrecht.
        let turned = MarkupCorners(
            topLeft: CGPoint(x: 22, y: 10), topRight: CGPoint(x: 22, y: 50),
            bottomLeft: CGPoint(x: 10, y: 10), bottomRight: CGPoint(x: 10, y: 50))
        XCTAssertTrue(turned.contains(CGPoint(x: 16, y: 40)))
        XCTAssertFalse(turned.contains(CGPoint(x: 40, y: 16)))
        XCTAssertEqual(turned.bounds, CGRect(x: 10, y: 10, width: 12, height: 40))
        XCTAssertEqual(turned.height, 12)
    }

    /// Ein zweiter Klick, während die erste Markierung noch entsteht, legt keine zweite an.
    func testDoubleClickCreatesOneMarkup() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        async let first: () = model.choose(color: MarkupColor.defaults[0])
        async let second: () = model.choose(color: MarkupColor.defaults[0])
        _ = await (first, second)
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("create") }.count, 1)
        XCTAssertEqual(model.markups.count, 1)
    }

    /// Eine Datei, die noch kein Dokument war, wird beim nächsten Einlesen neu erkannt: ihre
    /// Markierungen aus einer anderen Hälfte oder von einem anderen Gerät erscheinen.
    func testUnknownFileIsIdentifiedAgainOnReload() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("identify") }.count, 1)

        libraries.store.state = .document
        libraries.store.add(
            MarkupItem(
                id: "fremd", type: .highlight, color: "#FFD60A", opacity: 0.4, page: 0,
                corners: [], chars: 0..<4, quote: "Wort", note: nil, time: nil, author: nil, own: false))
        model.reload()
        await eventually(model.markups.count == 1)
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("identify") }.count, 2)
        // Ein Dokument wird nicht noch einmal erkannt.
        model.reload()
        await eventually(!libraries.store.calls.isEmpty)
        try? await Task.sleep(for: .milliseconds(20))
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("identify") }.count, 2)
    }

    /// Loslassen, während das Ziehen noch auf den Kern wartet: das Menü kommt danach mit der
    /// ganzen Auswahl.
    func testEndWaitsForTheLastMove() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        let renderer = FakeRenderer(pages: 3)
        model.setDocument(renderer, url: file)
        await eventually(model.availability == .ready)
        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 400), tolerance: 3)
        await renderer.holdText()
        let move = Task { await model.moveSelection(to: CGPoint(x: 132, y: 402)) }
        while await renderer.textWaitingCount == 0 { await Task.yield() }
        model.endSelection(at: CGPoint(x: 10, y: 20))
        XCTAssertNil(model.menu, "das Ende wartet auf die Abfrage")
        await renderer.releaseText()
        await move.value
        XCTAssertEqual(model.selection?.range, 2..<6)
        XCTAssertEqual(model.menu?.target, .selection)

        // Escape mitten im Ziehen: die späte Abfrage zählt nicht, das nächste Ziehen wartet
        // wieder richtig.
        model.clearSelection()
        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 400), tolerance: 3)
        await renderer.holdText()
        let stale = Task { await model.moveSelection(to: CGPoint(x: 132, y: 402)) }
        while await renderer.textWaitingCount == 0 { await Task.yield() }
        model.clearSelection()
        await renderer.releaseText()
        await stale.value
        await model.beginSelection(page: 1, point: CGPoint(x: 92, y: 400), tolerance: 3)
        await renderer.holdText()
        let next = Task { await model.moveSelection(to: CGPoint(x: 152, y: 402)) }
        while await renderer.textWaitingCount == 0 { await Task.yield() }
        model.endSelection(at: .zero)
        XCTAssertNil(model.menu)
        await renderer.releaseText()
        await next.value
        XCTAssertEqual(model.selection?.range, 2..<8)
        XCTAssertNotNil(model.menu)
    }

    /// Beim Beenden kommt eine getippte Notiz sofort ins Log, ohne auf die Pause zu warten.
    func testNoteIsFlushedWhenTheAppQuits() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.openNote()
        guard let id = model.markups.first?.id else { return XCTFail("keine Markierung") }
        model.editNote("Kurz vor dem Beenden")
        model.flushNote(wait: true)
        XCTAssertEqual(libraries.store.calls.last, "noteNow \(id) Kurz vor dem Beenden")
        XCTAssertEqual(model.markups.first?.note, "Kurz vor dem Beenden")
        // Geschlossen und gleich beendet: auch dann kommt die Notiz noch ins Log.
        model.editNote("Geschlossen")
        model.closeNote()
        model.flushNote(wait: true)
        XCTAssertTrue(libraries.store.calls.contains("noteNow \(id) Geschlossen"))
        // Eine ältere Fassung in der Reihe überschreibt die beim Beenden geschriebene nicht.
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(libraries.store.calls.contains("note \(id) Geschlossen []"), "nicht doppelt")
        model.openNote(for: id, at: .zero)
        // „Fertig“ schreibt und zeigt die Notiz in Markdown.
        model.editNote("Fertig getippt")
        model.setNoteEditing(false)
        XCTAssertEqual(model.note?.editing, false)
        await eventually(libraries.store.calls.last == "note \(id) Fertig getippt []")
    }

    /// Eine Bedeutung hat höchstens 100 Unicode-Zeichen, gezählt wie im Kern.
    func testMeaningIsCutLikeTheCore() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        // Jede Flagge sind zwei Unicode-Zeichen, aber ein Graphem.
        await model.setMeaning(String(repeating: "🇩🇪", count: 60), for: MarkupColor.defaults[0])
        XCTAssertEqual(model.colors[0].meaning?.unicodeScalars.count, 100)
    }

    /// Hat die andere Hälfte die Kopie schon übernommen, übernimmt diese sie nicht noch
    /// einmal, sondern zeigt das Dokument; das nächste Einlesen erkennt es auch von selbst.
    func testCopyAdoptedElsewhereIsNotAdoptedTwice() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .copy
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .copy)
        libraries.store.state = .document
        await model.adoptCopy()
        XCTAssertEqual(model.availability, .ready)
        XCTAssertFalse(libraries.store.calls.contains("adopt"))

        let other = self.model(libraries)
        libraries.store.state = .copy
        other.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(other.availability == .copy)
        libraries.store.state = .document
        other.reload()
        await eventually(other.availability == .ready)
    }

    /// Ein Laden, das vor einer eigenen Änderung begann, bringt eine gelöschte Markierung
    /// nicht zurück, sondern lädt danach neu.
    func testLoadingDoesNotUndoALocalChange() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        let renderer = FakeRenderer(pages: 3)
        model.setDocument(renderer, url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        guard let id = model.markups.first?.id else { return XCTFail("keine Markierung") }
        // Das Laden liest die Markierungen, das Löschen kommt, bevor es sie zeigt.
        libraries.store.holdMarkups()
        model.reload()
        await eventually(libraries.store.markupsWaitingCount == 1)
        XCTAssertTrue(model.openMenu(page: 1, point: CGPoint(x: 100, y: 402), tolerance: 0, location: .zero))
        await model.deleteMarkup()
        XCTAssertTrue(model.markups.isEmpty)
        libraries.store.releaseMarkups()
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(model.markups.contains { $0.id == id }, "die veraltete Liste gilt nicht")
    }

    /// Beginnt ein Laden, während eine Löschung geschrieben wird, zeigt es den alten Stand
    /// nicht.
    func testLoadingDuringAWriteDoesNotUndoIt() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertTrue(model.openMenu(page: 1, point: CGPoint(x: 100, y: 402), tolerance: 0, location: .zero))
        libraries.store.holdMarkups()
        // Das Laden beginnt nach dem Zählen vor dem Schreiben und liest den Stand davor.
        let delete = Task { await model.deleteMarkup() }
        model.reload()
        await eventually(libraries.store.markupsWaitingCount == 1)
        await delete.value
        libraries.store.releaseMarkups()
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(model.markups.isEmpty)
    }

    // MARK: Notizen, Textfelder und Formen

    private func ready(_ libraries: FakeLibraries) async -> MarkupModel {
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        return model
    }

    /// Ziehen mit dem Werkzeug legt eine Form an: eine Änderung beim Loslassen, danach ist
    /// die Auswahl wieder aktiv und die Form ausgewählt.
    func testDraggingWithAToolCreatesOneShape() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .shape(.rect)
        XCTAssertTrue(model.claimsDrag(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 1, zoom: 1, anyShape: false))
        model.beginShapeDrag(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 150, y: 130))
        model.moveShapeDrag(to: CGPoint(x: 200, y: 160))
        XCTAssertEqual(model.displayed.last?.geometry, .rect(CGRect(x: 100, y: 100, width: 100, height: 60)))
        XCTAssertFalse(libraries.store.calls.contains { $0.hasPrefix("shape") }, "nichts vor dem Loslassen")
        await model.endShapeDrag()
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("shape") }, ["shape 1 rect rect 100,100 100x60 #FFD60A -"])
        XCTAssertNil(model.tool, "danach wieder die Auswahl")
        XCTAssertEqual(model.selectedShape, model.markups.first?.id)
        XCTAssertNotNil(model.selectionMark(zoom: 2))
        XCTAssertEqual(model.selectionMark(zoom: 2)?.handleSize, 4)
    }

    /// Ein Klick mit dem Werkzeug setzt die Standardgröße, auf der Seite gehalten.
    func testClickWithAToolPlacesTheDefaultSize() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .shape(.arrow)
        XCTAssertTrue(model.claimsTap(page: 0, point: CGPoint(x: 580, y: 50), tolerance: 1))
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 580, y: 50), tolerance: 1, location: .zero))
        await eventually(libraries.store.calls.contains { $0.hasPrefix("shape") })
        XCTAssertEqual(libraries.store.calls.last, "shape 0 arrow line 540,50-612,50 #FFD60A -")
        XCTAssertNil(model.tool)

        // Ein kurzes Ziehen gilt als Klick.
        model.tool = .shape(.ellipse)
        model.beginShapeDrag(page: 0, point: CGPoint(x: 10, y: 10), tolerance: 1, location: .zero, zoom: 2)
        model.moveShapeDrag(to: CGPoint(x: 11, y: 10))
        await model.endShapeDrag()
        XCTAssertEqual(libraries.store.calls.last, "shape 0 ellipse rect 10,10 72x48 #FFD60A -")
    }

    /// Eine zweite Form, die beginnt, während die erste noch geschrieben wird, entsteht danach
    /// statt zu entfallen (#353).
    func testAShapeDrawnWhileAnotherIsWrittenIsKept() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        libraries.store.holdAnswers()
        model.tool = .shape(.arrow)
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 580, y: 50), tolerance: 1, location: .zero))
        await eventually(libraries.store.answersWaitingCount == 1)

        model.tool = .shape(.ellipse)
        model.beginShapeDrag(page: 0, point: CGPoint(x: 10, y: 10), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 110, y: 60))
        let second = Task { await model.endShapeDrag() }
        await eventually(model.tool == nil)
        // Eine andere Breite für die nächste Form gilt nicht für die wartende.
        model.toolBox.setWeight(.thick, for: .ellipse)
        for _ in 0..<20 { await Task.yield() }
        XCTAssertEqual(
            libraries.store.calls.filter { $0.hasPrefix("shape") }.count, 1, "die zweite wartet auf die erste")
        libraries.store.releaseAnswers()
        await second.value
        XCTAssertEqual(
            libraries.store.calls.filter { $0.hasPrefix("shape") },
            ["shape 0 arrow line 540,50-612,50 #FFD60A -", "shape 0 ellipse rect 10,10 100x50 #FFD60A -"])
        XCTAssertEqual(Set(model.markups.map(\.type)), [.arrow, .ellipse])
        XCTAssertEqual(model.selectedShape, model.markups.first { $0.type == .ellipse }?.id)
    }

    /// Verschieben und Größe ändern schreiben je eine Änderung beim Loslassen; ohne
    /// Auswahl zieht ein Finger (iPad) keine Form, die Maus (Mac) schon.
    func testMovingAndResizingWriteOnceEach() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .shape(.rect)
        model.beginShapeDrag(page: 1, point: CGPoint(x: 100, y: 100), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 200, y: 160))
        await model.endShapeDrag()
        guard let id = model.markups.first?.id else { return XCTFail("keine Form") }
        model.cancelShapes()
        XCTAssertNil(model.selectedShape)
        // Am Strich, nicht innen, solange sie nicht ausgewählt ist.
        XCTAssertFalse(model.claimsDrag(page: 1, point: CGPoint(x: 150, y: 130), tolerance: 1, zoom: 1, anyShape: true))
        XCTAssertFalse(model.claimsDrag(page: 1, point: CGPoint(x: 100, y: 130), tolerance: 1, zoom: 1, anyShape: false))
        XCTAssertTrue(model.claimsDrag(page: 1, point: CGPoint(x: 100, y: 130), tolerance: 1, zoom: 1, anyShape: true))

        model.beginShapeDrag(page: 1, point: CGPoint(x: 100, y: 130), tolerance: 1, location: .zero, zoom: 1)
        XCTAssertEqual(model.selectedShape, id)
        model.moveShapeDrag(to: CGPoint(x: 120, y: 140))
        model.moveShapeDrag(to: CGPoint(x: 130, y: 150))
        await model.endShapeDrag()
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("geometry") }, ["geometry \(id) rect 130,120 100x60"])
        // Ausgewählt zählt auch innen, und der Anfasser unten rechts ändert die Größe.
        XCTAssertTrue(model.claimsDrag(page: 1, point: CGPoint(x: 180, y: 150), tolerance: 1, zoom: 1, anyShape: false))
        model.beginShapeDrag(page: 1, point: CGPoint(x: 231, y: 181), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 260, y: 200))
        await model.endShapeDrag()
        XCTAssertEqual(libraries.store.calls.last, "geometry \(id) rect 130,120 130x80")
        XCTAssertEqual(model.markups.first?.geometry, .rect(CGRect(x: 130, y: 120, width: 130, height: 80)))
        // Über den Rand gezogen bleibt sie auf der Seite.
        model.beginShapeDrag(page: 1, point: CGPoint(x: 180, y: 150), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: -500, y: 150))
        await model.endShapeDrag()
        XCTAssertEqual(libraries.store.calls.last, "geometry \(id) rect 0,120 130x80")
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("geometry") }.count, 3)
    }

    /// Menü einer Form: Farbe, die Art ihrer Klasse, Löschen auch mit der Taste.
    func testShapeMenuChangesColorKindAndDeletes() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .shape(.line)
        XCTAssertTrue(model.tapped(page: 2, point: CGPoint(x: 100, y: 100), tolerance: 1, location: .zero))
        await eventually(model.markups.count == 1)
        guard let id = model.markups.first?.id else { return XCTFail("keine Linie") }
        XCTAssertTrue(model.tapped(page: 2, point: CGPoint(x: 130, y: 101), tolerance: 2, location: .zero))
        XCTAssertEqual(model.menuMarkup?.id, id)
        XCTAssertEqual(model.menuMarkup?.type.siblings, [.line, .arrow])
        await model.choose(type: .arrow)
        await model.choose(color: MarkupColor.defaults[1])
        XCTAssertEqual(model.markups.first?.type, .arrow)
        XCTAssertEqual(libraries.store.calls.suffix(2), ["style \(id) arrow #FFD60A", "style \(id) arrow #30D158"])
        // Die Art einer Form wird nicht die nächste Art für Text.
        await select(model)
        await model.choose(color: MarkupColor.defaults[0])
        XCTAssertEqual(libraries.store.calls.last, "create 1 2..<6 highlight #FFD60A")

        model.clearSelection()
        XCTAssertTrue(model.openMenu(page: 2, point: CGPoint(x: 130, y: 101), tolerance: 2, location: .zero))
        model.menu = nil
        XCTAssertTrue(model.deleteSelectedShape())
        await eventually(libraries.store.calls.last == "delete \(id)")
        XCTAssertFalse(model.markups.contains { $0.id == id })
        XCTAssertFalse(model.deleteSelectedShape(), "nichts mehr ausgewählt")
    }

    /// Eine Pop-up-Notiz entsteht erst mit dem ersten Zeichen; leer geschlossen bleibt nichts.
    func testPopupNoteNeedsAFirstCharacter() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .note
        XCTAssertTrue(model.tapped(page: 1, point: CGPoint(x: 300, y: 200), tolerance: 1, location: CGPoint(x: 5, y: 6)))
        await eventually(model.note != nil)
        XCTAssertEqual(model.note?.place, MarkupModel.NotePlace(page: 1, point: CGPoint(x: 300, y: 200), color: "#FFD60A"))
        XCTAssertEqual(model.displayed.last?.type, .note, "das Symbol steht schon")
        model.closeNote()
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(libraries.store.calls.isEmpty, "leer geschlossen schreibt nichts")
        XCTAssertTrue(model.displayed.isEmpty)
        XCTAssertEqual(libraries.opened, [false], "kein Begleitordner für eine leere Notiz")

        model.tool = .note
        model.tapped(page: 1, point: CGPoint(x: 300, y: 200), tolerance: 1, location: .zero)
        await eventually(model.note != nil)
        model.editNote("H")
        await eventually(libraries.store.calls.contains("shape 1 note point 300,200 #FFD60A H"))
        guard let id = model.markups.first?.id else { return XCTFail("keine Notiz") }
        XCTAssertEqual(model.note?.markup, id)
        model.editNote("Hier **nachrechnen**")
        model.closeNote()
        await eventually(libraries.store.calls.last == "note \(id) Hier **nachrechnen** []")
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("shape") }.count, 1)

        // Ein Klick öffnet ihren Text und ihr Menü; geleert geht sie in den Papierkorb.
        XCTAssertTrue(model.tapped(page: 1, point: CGPoint(x: 300, y: 200), tolerance: 1, location: .zero))
        XCTAssertEqual(model.note?.markup, id)
        XCTAssertEqual(model.menuMarkup?.id, id)
        model.editNote("")
        model.closeNote()
        await eventually(libraries.store.calls.last == "delete \(id)")
        XCTAssertTrue(model.markups.isEmpty)
    }

    /// Ein Textfeld entsteht mit dem ersten Zeichen, wächst mit dem Text und schreibt nach
    /// der Pause und beim Schließen; geleert geht es in den Papierkorb.
    func testTextBoxIsCreatedWithItsFirstCharacterAndGrows() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .textbox
        model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: CGPoint(x: 200, y: 300), zoom: 2)
        await eventually(model.textBox != nil)
        XCTAssertEqual(model.textBox?.rect, CGRect(x: 72, y: 100, width: 180, height: 36))
        XCTAssertEqual(model.textBox?.origin, CGPoint(x: 200, y: 300))
        model.closeTextBox()
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(libraries.store.calls.isEmpty, "leer geschlossen schreibt nichts")

        model.tool = .textbox
        model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero)
        await eventually(model.textBox != nil)
        model.editText("K")
        await eventually(libraries.store.calls.contains("shape 0 textbox rect 72,100 180x36 #FFD60A K"))
        guard let id = model.markups.first?.id else { return XCTFail("kein Textfeld") }
        XCTAssertEqual(model.textBox?.markup, id)
        XCTAssertFalse(model.displayed.contains { $0.id == id }, "das Feld zum Tippen steht darüber")
        let long = String(repeating: "Klausur Kapitel drei bis fünf ", count: 4)
        model.editText(long)
        let height = model.textBox?.rect.height ?? 0
        XCTAssertGreaterThan(height, 36, "es wächst mit dem Text")
        model.closeTextBox()
        await eventually(libraries.store.calls.last?.hasPrefix("text \(id) \(long)") == true)
        XCTAssertEqual(model.markups.first?.geometry?.bounds().height ?? 0, height, accuracy: 0.001)

        // Menü: „Text bearbeiten“ öffnet es wieder; geleert geht es in den Papierkorb.
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 100, y: 110), tolerance: 1, location: .zero))
        model.editTextBox()
        XCTAssertEqual(model.textBox?.markup, id)
        XCTAssertEqual(model.textBox?.text, long)
        model.editText("")
        model.viewMoved()
        XCTAssertNil(model.textBox, "Scrollen schließt das Feld")
        await eventually(libraries.store.calls.last == "delete \(id)")
    }

    /// Wechselt das Dokument, schreibt ein offenes Textfeld noch seinen Text, und eine
    /// geleerte Pop-up-Notiz geht in den Papierkorb.
    func testTextBoxAndEmptiedNoteAreWrittenWhenTheDocumentChanges() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .textbox
        model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero)
        await eventually(model.textBox != nil)
        model.editText("H")
        await eventually(model.textBox?.markup != nil)
        guard let box = model.textBox?.markup else { return XCTFail("kein Textfeld") }
        model.editText("Hallo Welt")
        model.setDocument(FakeRenderer(pages: 2), url: URL(fileURLWithPath: "/Bibliothek/Anderes.pdf"))
        await eventually(libraries.store.calls.contains { $0.hasPrefix("text \(box) Hallo Welt") })

        await eventually(model.availability == .ready)
        model.tool = .note
        model.tapped(page: 0, point: CGPoint(x: 50, y: 50), tolerance: 1, location: .zero)
        await eventually(model.note != nil)
        model.editNote("N")
        await eventually(model.markups.contains { $0.type == .note })
        guard let note = model.markups.first(where: { $0.type == .note })?.id else { return XCTFail("keine Notiz") }
        model.editNote("")
        model.setDocument(FakeRenderer(pages: 2), url: file)
        await eventually(libraries.store.calls.contains("delete \(note)"))
        XCTAssertFalse(libraries.store.calls.contains("note \(note) - []"), "nicht leer geschrieben")
    }

    /// Die erste Pop-up-Notiz einer Bibliothek legt den Begleitordner an und schreibt auch
    /// ihren ganzen Text, wenn sie gleich geschlossen wird.
    func testFirstPopupNoteOfALibraryKeepsItsText() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .note
        model.tapped(page: 0, point: CGPoint(x: 50, y: 50), tolerance: 1, location: .zero)
        await eventually(model.note != nil)
        model.editNote("H")
        model.editNote("Hallo")
        model.closeNote()
        await eventually(libraries.store.calls.contains { $0.hasPrefix("note ") && $0.contains("Hallo") })
        XCTAssertEqual(libraries.opened, [false, true])
    }

    /// Ein aufgezogenes Textfeld behält beim Tippen seine Höhe und wächst erst darüber hinaus.
    func testDrawnTextBoxKeepsItsHeight() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .textbox
        model.beginShapeDrag(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero, zoom: 1)
        model.moveShapeDrag(to: CGPoint(x: 272, y: 220))
        await model.endShapeDrag()
        XCTAssertEqual(model.textBox?.rect, CGRect(x: 72, y: 100, width: 200, height: 120))
        model.editText("a")
        XCTAssertEqual(model.textBox?.rect.height, 120)
        await eventually(libraries.store.calls.contains("shape 0 textbox rect 72,100 200x120 #FFD60A a"))
    }

    /// Ein neues Textfeld ersetzt ein offenes erst, nachdem dieses geschrieben hat.
    func testNewTextBoxWritesTheOpenOneFirst() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .textbox
        model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero)
        await eventually(model.textBox != nil)
        model.editText("A")
        await eventually(model.textBox?.markup != nil)
        guard let first = model.textBox?.markup else { return XCTFail("kein Textfeld") }
        model.editText("Alles drin")
        model.tool = .textbox
        model.tapped(page: 0, point: CGPoint(x: 72, y: 300), tolerance: 1, location: .zero)
        await eventually(libraries.store.calls.contains { $0.hasPrefix("text \(first) Alles drin") })
        XCTAssertEqual(model.textBox?.markup, nil, "das neue Feld ist noch ein Entwurf")
    }

    /// Hält die Antworten des Stores an, legt einen Pfeil an (er wartet auf seine Antwort) und
    /// dahinter ein Textfeld und eine Pop-up-Notiz, je mit dem ersten Zeichen und weiterem Text.
    private func queueBehindAHeldShape(_ model: MarkupModel, _ store: FakeMarkupStore) async {
        store.holdAnswers()
        model.tool = .shape(.arrow)
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 300, y: 50), tolerance: 1, location: .zero))
        await eventually(store.answersWaitingCount == 1)
        model.tool = .textbox
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero))
        await eventually(model.textBox != nil)
        model.editText("H")
        model.editText("Hallo Welt")
        model.tool = .note
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 50, y: 300), tolerance: 1, location: .zero))
        await eventually(model.note != nil)
        model.editNote("N")
        model.editNote("Notiz")
        XCTAssertEqual(store.calls.filter { $0.hasPrefix("shape") }.count, 1, "alles wartet auf den Pfeil")
    }

    /// Form, Textfeld und Pop-up-Notiz, die beim Schließen oder beim Wechsel in eine Datei mit
    /// anderem Store noch warten, kommen in den Store des Dokuments, in dem sie begannen, Textfeld
    /// und Notiz mit dem ganzen Text (#355).
    func testAnnotationsWaitingWhenTheDocumentClosesAreWritten() async {
        let single = URL(fileURLWithPath: "/Downloads/a.pdf")
        for next in [nil, single] {
            let libraries = FakeLibraries()
            let model = await ready(libraries)
            await queueBehindAHeldShape(model, libraries.store)
            model.setDocument(next.map { _ in FakeRenderer(pages: 2) }, url: next)
            libraries.store.releaseAnswers()
            await eventually(libraries.store.current.first { $0.type == .textbox }?.note == "Hallo Welt")
            await eventually(libraries.store.current.first { $0.type == .note }?.note == "Notiz")
            XCTAssertEqual(libraries.store.current.map(\.type), [.arrow, .textbox, .note])
            XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("shape") }.count, 3, "jede nur einmal")
            XCTAssertTrue(model.markups.isEmpty, "das andere Dokument zeigt sie nicht")
            XCTAssertTrue(libraries.single.current.isEmpty)
            await eventually(libraries.changes > 0)
            if next != nil { XCTAssertEqual(model.availability, .ready) }
        }
    }

    /// Fällt die Bibliothek weg, solange eine Form wartet, versucht die App es trotzdem und meldet,
    /// dass es scheiterte (#355).
    func testAShapeWaitingWhenTheLibraryGoesAwayIsReported() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        await queueSecondShape(model, libraries.store)
        libraries.unreachable = true
        model.reload()
        XCTAssertEqual(model.availability, .unreachable)
        XCTAssertNil(model.message)
        libraries.store.failure = .unreachable
        libraries.store.releaseAnswers()
        await eventually(model.message != nil)
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("shape") }.count, 2, "die zweite wurde versucht")
        XCTAssertEqual(libraries.store.current.count, 1)
    }

    /// Scheitert eine wartende Form erst nach dem Wechsel, bleibt das neue Dokument derselben
    /// Bibliothek bereit, und eine Meldung sagt es (#355).
    func testAShapeFailingAfterTheDocumentChangedLeavesTheNewOneReady() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        await queueSecondShape(model, libraries.store)
        model.setDocument(FakeRenderer(pages: 2), url: URL(fileURLWithPath: "/Bibliothek/Anderes.pdf"))
        await eventually(model.availability == .ready)
        libraries.store.failure = .unreachable
        libraries.store.releaseAnswers()
        await eventually(model.message != nil)
        XCTAssertEqual(model.availability, .ready)
    }

    /// Ein Pfeil wartet auf seine Antwort, ein Rechteck dahinter.
    private func queueSecondShape(_ model: MarkupModel, _ store: FakeMarkupStore) async {
        store.holdAnswers()
        model.tool = .shape(.arrow)
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 300, y: 50), tolerance: 1, location: .zero))
        await eventually(store.answersWaitingCount == 1)
        model.tool = .shape(.rect)
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 100, y: 300), tolerance: 1, location: .zero))
        await eventually(model.tool == nil)
    }

    /// Das erste Textfeld und die erste Pop-up-Notiz einer Bibliothek schreiben ihren ganzen Text,
    /// auch wenn das Dokument schließt, solange der Begleitordner noch entsteht (#355).
    func testFirstTextBoxAndNoteOfALibraryKeepTheirTextWhenTheDocumentCloses() async {
        for type in [MarkupType.textbox, .note] {
            let libraries = FakeLibraries()
            let model = await ready(libraries)
            libraries.holdOpening()
            model.tool = type == .note ? .note : .textbox
            XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero))
            await eventually(model.textBox != nil || model.note != nil)
            if type == .note { model.editNote("H") } else { model.editText("H") }
            await eventually(libraries.openingWaitingCount == 1)
            if type == .note { model.editNote("Hallo Welt") } else { model.editText("Hallo Welt") }
            model.setDocument(nil, url: nil)
            libraries.releaseOpening()
            await eventually(libraries.store.current.first?.note == "Hallo Welt")
            XCTAssertEqual(libraries.store.current.map(\.type), [type])
            XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("shape") }.count, 1, "\(type) nur einmal angelegt")
        }
    }

    /// Beim Beenden schreibt das erste Textfeld einer Bibliothek, das erst nach dem Schließen
    /// angelegt wurde, seinen Text sofort in den Store, in den es kam (#355).
    func testQuittingWritesTheFirstTextBoxOfALibraryCreatedAfterClosing() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        libraries.holdOpening()
        libraries.store.holdText()
        model.tool = .textbox
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero))
        await eventually(model.textBox != nil)
        model.editText("H")
        await eventually(libraries.openingWaitingCount == 1)
        model.editText("Hallo Welt")
        model.setDocument(nil, url: nil)
        libraries.releaseOpening()
        // Angelegt; das Schreiben des ganzen Texts beim Schließen wartet.
        await eventually(libraries.store.textWaitingCount == 1)
        model.flushNote(wait: true)
        XCTAssertTrue(libraries.store.calls.contains("textNow s1 Hallo Welt"), "\(libraries.store.calls)")
        libraries.store.releaseText()
    }

    /// Warten ein Strich und eine Form, während eine Datei ohne Begleitordner schließt, melden
    /// beide Reihen die Datei nur einmal an: Sie schreiben in dieselbe erkannte Datei (#355).
    func testAStrokeAndAShapeWaitingAtClosingShareTheRecognizedFile() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        libraries.holdOpening()
        model.tool = .ink(.pen)
        model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 100, y: 100)))
        model.tool = .shape(.rect)
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 100, y: 300), tolerance: 1, location: .zero))
        await eventually(libraries.openingWaitingCount == 2)
        libraries.store.holdIdentify()
        model.setDocument(nil, url: nil)
        libraries.releaseOpening()
        await eventually(libraries.store.identifyWaitingCount == 2)
        libraries.store.releaseIdentify()
        await eventually(libraries.store.current.count == 2)
        XCTAssertEqual(libraries.store.createdInFiles.count, 1, "die Datei wird nur einmal angemeldet")
    }

    /// Ein neues Textfeld hinter einer Form wird geleert, das Dokument wechselt in derselben
    /// Bibliothek, und das späte Löschen scheitert: Das neue Dokument bleibt bereit (#355).
    func testALateDeletionOfAnEmptiedTextBoxLeavesTheNewDocumentReady() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        libraries.store.holdAnswers()
        model.tool = .shape(.arrow)
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 300, y: 50), tolerance: 1, location: .zero))
        await eventually(libraries.store.answersWaitingCount == 1)
        model.tool = .textbox
        XCTAssertTrue(model.tapped(page: 0, point: CGPoint(x: 72, y: 100), tolerance: 1, location: .zero))
        await eventually(model.textBox != nil)
        model.editText("H")
        model.editText("")
        model.setDocument(FakeRenderer(pages: 2), url: URL(fileURLWithPath: "/Bibliothek/Anderes.pdf"))
        await eventually(model.availability == .ready)
        // Der Pfeil antwortet, das Anlegen des Textfelds hält gleich wieder an.
        libraries.store.releaseAnswers()
        libraries.store.holdAnswers()
        await eventually(libraries.store.answersWaitingCount == 1)
        libraries.store.failure = .unreachable
        libraries.store.releaseAnswers()
        await eventually(libraries.store.calls.contains("delete s2"))
        await eventually(model.message != nil)
        XCTAssertEqual(model.availability, .ready)
        XCTAssertEqual(libraries.store.current.map(\.type), [.arrow, .textbox], "das Löschen scheiterte")
    }

    // MARK: Freihand

    /// Ein Strich von `from` nach rechts, `count` Punkte im Abstand 10.
    private func stroke(from start: CGPoint, count: Int = 4) -> InkStroke {
        InkStroke(
            points: (0..<count).map {
                InkPoint(
                    location: CGPoint(x: start.x + CGFloat($0) * 10, y: start.y), pressure: 1, time: Double($0) * 8)
            }, width: 2, height: 2)
    }

    /// Jeder Strich steht sofort da, wird als eigene Annotation geschrieben (der erste legt
    /// den Begleitordner an und meldet die Datei an), und das Werkzeug bleibt aktiv.
    func testEveryStrokeIsShownAtOnceWrittenAloneAndTheToolStays() async {
        let libraries = FakeLibraries()
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        model.tool = .ink(.pen)
        XCTAssertEqual(model.inkStyle, MarkupModel.InkStyle(tool: .pen, color: MarkupColor.defaults[0].hex, width: 2))
        XCTAssertFalse(model.placingTool)
        // Mit der Freihand gilt ein Ziehen nicht den Formen und ein Klick keinem Werkzeug.
        XCTAssertFalse(model.claimsDrag(page: 1, point: CGPoint(x: 10, y: 10), tolerance: 2, zoom: 1, anyShape: true))
        XCTAssertFalse(model.claimsTap(page: 1, point: CGPoint(x: 10, y: 10), tolerance: 2))

        libraries.store.holdInk()
        model.addInk(page: 1, stroke: stroke(from: CGPoint(x: 100, y: 200)))
        model.addInk(page: 1, stroke: stroke(from: CGPoint(x: 100, y: 100)))
        XCTAssertEqual(model.markups.count, 2, "beide Striche stehen sofort da")
        XCTAssertEqual(model.markups.map(\.ink?.first?.points.first?.location.y), [100, 200])
        XCTAssertTrue(model.markups.allSatisfy { $0.id.hasPrefix(MarkupItem.inkDraftPrefix) })
        await eventually(libraries.store.inkWaitingCount == 1)
        libraries.store.releaseInk()
        await eventually(model.markups.allSatisfy { $0.id.hasPrefix("i") })
        // Nacheinander geschrieben: die Datei wird nur einmal erkannt.
        XCTAssertEqual(
            libraries.store.calls,
            ["identify Statistik/Skript.pdf", "ink 1 pen #FFD60A 1 100,200", "ink 1 pen #FFD60A 1 100,100"])
        XCTAssertEqual(libraries.opened, [false, true])
        XCTAssertEqual(model.tool, .ink(.pen), "das Werkzeug bleibt aktiv")
        XCTAssertEqual(model.markups.map(\.ink?.first?.points.first?.location.y), [100, 200])

        // Escape legt das Werkzeug ab.
        model.cancelShapes()
        XCTAssertNil(model.tool)
        XCTAssertNil(model.inkStyle)
        model.addInk(page: 1, stroke: stroke(from: CGPoint(x: 0, y: 0)))
        XCTAssertEqual(model.markups.count, 2, "ohne Werkzeug kein Strich")
    }

    /// Scheitert das Schreiben, verschwindet der Strich wieder, mit Meldung.
    func testFailedStrokeIsTakenBack() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        model.tool = .ink(.marker)
        libraries.store.failure = .failed("voll")
        model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 50, y: 50)))
        XCTAssertEqual(model.markups.count, 1)
        XCTAssertEqual(model.markups.first?.opacity, 0.4)
        await eventually(model.markups.isEmpty)
        XCTAssertNotNil(model.message)
        XCTAssertEqual(model.tool, .ink(.marker))
    }

    /// Ein Strich wird wie eine Form ausgewählt, gezogen (auf der Seite gehalten, ein
    /// Schreiben beim Loslassen), umgefärbt, in der Stiftart gewechselt und gelöscht.
    func testStrokeIsSelectedMovedRestyledAndDeleted() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let ink = MarkupItem(
            id: "x1", type: .ink, color: "#1C1C1E", opacity: 1, page: 0, corners: [], chars: 0..<0, quote: "",
            note: nil, time: nil, author: nil, own: true, ink: [stroke(from: CGPoint(x: 100, y: 100))], inkTool: .pen)
        libraries.store.add(ink)
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 1), url: file)
        await eventually(model.markups.count == 1)

        // Auf dem Strich, nicht daneben.
        XCTAssertTrue(model.claimsDrag(page: 0, point: CGPoint(x: 115, y: 101), tolerance: 2, zoom: 1, anyShape: true))
        XCTAssertFalse(model.claimsDrag(page: 0, point: CGPoint(x: 115, y: 110), tolerance: 2, zoom: 1, anyShape: true))
        model.beginShapeDrag(page: 0, point: CGPoint(x: 115, y: 101), tolerance: 2, location: .zero, zoom: 1)
        XCTAssertEqual(model.selectedShape, "x1")
        // Nach links über den Rand: der Strich endet am Rand der Seite.
        model.moveShapeDrag(to: CGPoint(x: -500, y: 121))
        XCTAssertEqual(model.displayed.first?.ink?.first?.points.first?.location, CGPoint(x: 0, y: 120))
        XCTAssertEqual(model.markups.first?.ink?.first?.points.first?.location, CGPoint(x: 100, y: 100))
        await model.endShapeDrag()
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("moveInk") }, ["moveInk x1 -100,20"])
        XCTAssertEqual(model.markups.first?.ink?.first?.points.first?.location, CGPoint(x: 0, y: 120))

        // Menü: Farben, Stiftarten, Löschen.
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 10, y: 120), tolerance: 2, location: .zero))
        XCTAssertEqual(model.selectionMark(zoom: 1)?.id, "x1")
        await model.choose(color: MarkupColor.defaults[3])
        XCTAssertEqual(model.markups.first?.color, MarkupColor.defaults[3].hex)
        XCTAssertEqual(model.markups.first?.opacity, 1)
        await model.choose(inkTool: .marker)
        XCTAssertEqual(model.markups.first?.inkTool, .marker)
        XCTAssertEqual(model.markups.first?.opacity, 0.4)
        await model.choose(color: MarkupColor.defaults[1])
        XCTAssertEqual(model.markups.first?.opacity, 0.4, "der Marker bleibt durchscheinend")
        XCTAssertTrue(model.deleteSelectedShape())
        await eventually(model.markups.isEmpty)
        XCTAssertEqual(
            libraries.store.calls.filter { !$0.hasPrefix("identify") },
            [
                "moveInk x1 -100,20", "style x1 ink #FF453A", "inkTool x1 marker", "style x1 ink #30D158",
                "delete x1",
            ])
    }

    /// Was einen Strich schon vor dem Schreiben meint (Menü, Auswahl), meint danach seine
    /// Kennung aus dem Kern; Löschen in der Zeit wartet auf das Schreiben.
    func testDraftActionsFollowTheWrittenStroke() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        model.tool = .ink(.pen)
        libraries.store.holdInk()
        model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 100, y: 100)))
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        let draft = model.selectedShape
        XCTAssertEqual(draft.map { $0.hasPrefix(MarkupItem.inkDraftPrefix) }, true)
        await eventually(libraries.store.inkWaitingCount == 1)
        libraries.store.releaseInk()
        await eventually(model.selectedShape?.hasPrefix("i") == true)
        XCTAssertEqual(model.menuMarkup?.id, model.selectedShape)
        await model.deleteMarkup()
        XCTAssertTrue(model.markups.isEmpty)
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("delete") }, ["delete i1"])
    }

    /// Zeichnet je Höhe in `heights` einen Strich ab x 100; der erste hält beim Schreiben an.
    private func drawHeld(_ heights: [CGFloat], in model: MarkupModel, _ store: FakeMarkupStore) async {
        model.tool = .ink(.pen)
        store.holdInk()
        for y in heights { model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 100, y: y))) }
        await eventually(store.inkWaitingCount == 1)
    }

    /// Schnell gezeichnete Striche, die beim Schließen noch hinter dem laufenden warten,
    /// kommen in den Store des Dokuments, in dem sie entstanden (#328).
    func testStrokesWaitingWhenTheDocumentClosesAreWritten() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100, 200, 300], in: model, libraries.store)
        model.setDocument(nil, url: nil)
        libraries.store.releaseInk()
        await eventually(libraries.store.current.count == 3)
        XCTAssertEqual(
            libraries.store.calls.filter { $0.hasPrefix("ink") },
            ["ink 0 pen #FFD60A 1 100,100", "ink 0 pen #FFD60A 1 100,200", "ink 0 pen #FFD60A 1 100,300"])
        XCTAssertTrue(model.markups.isEmpty, "das Dokument ist geschlossen")
        await eventually(libraries.changes == 1)
    }

    /// Auch die allerersten Striche einer Bibliothek und einer Einzeldatei: Store und Datei
    /// fehlen beim Schließen noch.
    func testFirstStrokesOfAFileAreWrittenAfterClosing() async {
        let single = URL(fileURLWithPath: "/Downloads/a.pdf")
        for (url, identified) in [(file, "identify Statistik/Skript.pdf"), (single, "identify file /Downloads/a.pdf")] {
            let libraries = FakeLibraries()
            let store = url == single ? libraries.single : libraries.store
            let model = model(libraries)
            model.setDocument(FakeRenderer(pages: 3), url: url)
            await eventually(model.availability == .ready)
            model.tool = .ink(.pen)
            for y in [100, 200] { model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 100, y: CGFloat(y)))) }
            model.setDocument(nil, url: nil)
            await eventually(store.current.count == 2)
            XCTAssertEqual(
                store.calls.filter { $0.hasPrefix("identify") }, [identified], "die Datei wird nur einmal angemeldet")
        }
    }

    /// Geht die Bibliothek weg, während eine Notiz offen ist, bleibt der Store stehen; die
    /// wartenden Striche kommen trotzdem hinein (#238, #328).
    func testStrokesWaitingWhenTheLibraryGoesAwayWithAnOpenNoteAreWritten() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100, 200], in: model, libraries.store)
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 200), tolerance: 2, location: .zero))
        await model.openNote()
        XCTAssertNotNil(model.note)
        libraries.unreachable = true
        model.reload()
        XCTAssertEqual(model.availability, .unreachable)
        XCTAssertNotNil(model.note, "die Notiz bleibt offen")
        libraries.store.releaseInk()
        await eventually(libraries.store.current.count == 2)
    }

    /// Scheitert ein erneutes Laden, während Striche warten, werden sie trotzdem geschrieben.
    func testStrokesWaitingWhenLoadingAgainFailsAreWritten() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let model = await ready(libraries)
        await drawHeld([100, 200], in: model, libraries.store)
        libraries.store.loadFailure = .failed("gerade nicht lesbar")
        model.reload()
        await eventually(!model.canMark)
        libraries.store.releaseInk()
        await eventually(libraries.store.current.count == 2)
    }

    /// Ein Tag für einen wartenden Strich geht nach einem Wechsel nicht in das neue Dokument.
    func testATagForAWaitingStrokeStaysOutOfTheNextDocument() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100], in: model, libraries.store)
        guard let draft = model.markups.first?.id else { return XCTFail("kein Strich") }
        let tagged = Task { await model.addTag("wichtig", to: draft) }
        for _ in 0..<20 { await Task.yield() }
        model.setDocument(FakeRenderer(pages: 3), url: URL(fileURLWithPath: "/Bibliothek/Anderes.pdf"))
        await eventually(model.availability == .ready)
        libraries.store.releaseInk()
        await tagged.value
        // Der Tag kommt an den Strich im alten Dokument (#337), das neue bleibt ohne ihn.
        XCTAssertEqual(libraries.store.current.map(\.tags), [["wichtig"]])
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("tag ") }, ["tag i1 wichtig"])
        XCTAssertTrue(model.markups.allSatisfy { $0.tags.isEmpty })
        XCTAssertEqual(model.documentTags, [])
    }

    /// Öffnet das Menü des wartenden Strichs bei y 100, startet `change`, wechselt zu `next`
    /// (nil: Dokument zu) und gibt den Strich frei, wenn `release` (#337).
    private func changeWaitingStroke(
        _ libraries: FakeLibraries, then next: URL? = nil, release: Bool = true,
        _ change: @escaping @MainActor (MarkupModel) async -> Void
    ) async -> (model: MarkupModel, changed: Task<Void, Never>) {
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100], in: model, libraries.store)
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        let changed = Task { await change(model) }
        for _ in 0..<20 { await Task.yield() }
        model.setDocument(next.map { _ in FakeRenderer(pages: 3) }, url: next)
        if next != nil { await eventually(model.availability == .ready) }
        if release { libraries.store.releaseInk() }
        return (model, changed)
    }

    /// Verschieben, Umfärben, Stiftart und Tag eines wartenden Strichs gelten auch, wenn das
    /// Dokument gleich danach schließt (#337).
    func testAMoveOfAWaitingStrokeSurvivesClosing() async {
        let libraries = FakeLibraries()
        let (_, changed) = await changeWaitingStroke(libraries) { model in
            model.beginShapeDrag(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero, zoom: 1)
            model.moveShapeDrag(to: CGPoint(x: 115, y: 150))
            await model.endShapeDrag()
        }
        await changed.value
        await eventually(libraries.store.current.first?.ink?.first?.points.first?.location == CGPoint(x: 100, y: 150))
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("moveInk") }, ["moveInk i1 0,50"])
    }

    func testAColorOfAWaitingStrokeSurvivesClosing() async {
        let libraries = FakeLibraries()
        let (model, changed) = await changeWaitingStroke(libraries) { await $0.choose(color: MarkupColor.defaults[3]) }
        await changed.value
        await eventually(libraries.store.current.first?.color == MarkupColor.defaults[3].hex)
        XCTAssertNil(model.message)
    }

    func testAPenKindOfAWaitingStrokeSurvivesClosing() async {
        let libraries = FakeLibraries()
        let (_, changed) = await changeWaitingStroke(libraries) { await $0.choose(inkTool: .marker) }
        await changed.value
        await eventually(libraries.store.current.first?.inkTool == .marker)
    }

    func testATagOfAWaitingStrokeSurvivesClosing() async {
        let libraries = FakeLibraries()
        let (_, changed) = await changeWaitingStroke(libraries) { model in
            guard let id = model.markups.first?.id else { return XCTFail("kein Strich") }
            await model.addTag("#wichtig", to: id)
        }
        await changed.value
        await eventually(libraries.store.current.first?.tags == ["wichtig"])
    }

    /// Rot und gleich wieder zurück, dann zu: Auch die Rückkehr kommt an, obwohl der Strich beim
    /// Aufruf noch die alte Farbe zeigte.
    func testAChangeBackOfAWaitingStrokeSurvivesClosing() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100], in: model, libraries.store)
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        let original = MarkupColor.defaults[0]
        XCTAssertEqual(model.markups.first?.color, original.hex)
        let first = Task { await model.choose(color: MarkupColor.defaults[3]) }
        for _ in 0..<20 { await Task.yield() }
        let second = Task { await model.choose(color: original) }
        for _ in 0..<20 { await Task.yield() }
        model.setDocument(nil, url: nil)
        libraries.store.releaseInk()
        await first.value
        await second.value
        XCTAssertEqual(
            libraries.store.calls.filter { $0.hasPrefix("style") },
            ["style i1 ink \(MarkupColor.defaults[3].hex)", "style i1 ink \(original.hex)"])
        XCTAssertEqual(libraries.store.current.first?.color, original.hex)
    }

    /// Kommt danach eine Einzeldatei mit eigenem Store, geht die Änderung trotzdem in den alten.
    func testAChangeOfAWaitingStrokeGoesToItsOwnStore() async {
        let libraries = FakeLibraries()
        let (model, changed) = await changeWaitingStroke(libraries, then: URL(fileURLWithPath: "/Downloads/a.pdf")) {
            await $0.choose(color: MarkupColor.defaults[3])
        }
        await changed.value
        await eventually(libraries.store.current.first?.color == MarkupColor.defaults[3].hex)
        XCTAssertFalse(libraries.single.calls.contains { $0.hasPrefix("style") })
        XCTAssertTrue(model.markups.isEmpty, "das neue Dokument zeigt den Strich nicht")
        XCTAssertNil(model.message)
    }

    /// Zwei Änderungen nacheinander: Die zweite beginnt erst, wenn die erste geantwortet hat.
    func testChangesOfAWaitingStrokeKeepTheirOrder() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100], in: model, libraries.store)
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        let first = Task { await model.choose(color: MarkupColor.defaults[3]) }
        for _ in 0..<20 { await Task.yield() }
        let second = Task { await model.choose(color: MarkupColor.defaults[1]) }
        for _ in 0..<20 { await Task.yield() }
        libraries.store.holdAnswers()
        libraries.store.releaseInk()
        await eventually(libraries.store.answersWaitingCount == 1)
        for _ in 0..<20 { await Task.yield() }
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("style") }.count, 1, "die zweite wartet")
        libraries.store.releaseAnswers()
        await first.value
        await second.value
        XCTAssertEqual(
            libraries.store.calls.filter { $0.hasPrefix("style") },
            ["style i1 ink \(MarkupColor.defaults[3].hex)", "style i1 ink \(MarkupColor.defaults[1].hex)"])
        XCTAssertEqual(libraries.store.current.first?.color, MarkupColor.defaults[1].hex)
    }

    /// Erst geändert, dann gelöscht: Das Löschen wartet auf die Änderung, ohne Meldung.
    func testAWaitingStrokeChangedAndDeletedBeforeClosingIsDeletedLast() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100], in: model, libraries.store)
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        let changed = Task { await model.choose(color: MarkupColor.defaults[3]) }
        for _ in 0..<20 { await Task.yield() }
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        XCTAssertTrue(model.deleteSelectedShape())
        for _ in 0..<20 { await Task.yield() }
        model.setDocument(nil, url: nil)
        libraries.store.releaseInk()
        await changed.value
        await eventually(libraries.store.current.isEmpty && libraries.store.calls.contains("delete i1"))
        XCTAssertEqual(
            libraries.store.calls.filter { $0.hasPrefix("style") || $0.hasPrefix("delete") },
            ["style i1 ink \(MarkupColor.defaults[3].hex)", "delete i1"])
        XCTAssertNil(model.message)
    }

    /// Scheitert die Änderung nach dem Wechsel, sagt es eine Meldung; das neue Dokument bleibt
    /// bereit, auch wenn die Bibliothek dieselbe ist.
    func testAChangeFailingAfterTheDocumentChangedLeavesTheNewOneReady() async {
        let libraries = FakeLibraries()
        libraries.store.pauseWrites(.milliseconds(150))
        let (model, changed) = await changeWaitingStroke(
            libraries, then: URL(fileURLWithPath: "/Bibliothek/Anderes.pdf")
        ) { await $0.choose(color: MarkupColor.defaults[3]) }
        await eventually(libraries.store.current.count == 1)
        libraries.store.failure = .unreachable
        await changed.value
        XCTAssertNotNil(model.message)
        XCTAssertEqual(model.availability, .ready)
        XCTAssertEqual(libraries.store.current.first?.color, MarkupColor.defaults[0].hex, "der Strich bleibt, wie er war")
    }

    /// Wartet das Löschen eines Strichs auf eine Änderung und scheitert es erst nach dem Wechsel,
    /// bleibt das neue Dokument derselben Bibliothek bereit (#337).
    func testADeletionFailingAfterTheDocumentChangedLeavesTheNewOneReady() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let ink = MarkupItem(
            id: "x1", type: .ink, color: "#1C1C1E", opacity: 1, page: 0, corners: [], chars: 0..<0, quote: "",
            note: nil, time: nil, author: nil, own: true, ink: [stroke(from: CGPoint(x: 100, y: 100))], inkTool: .pen)
        libraries.store.add(ink)
        let model = await ready(libraries)
        await eventually(model.markups.count == 1)
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        libraries.store.holdAnswers()
        let changed = Task { await model.choose(color: MarkupColor.defaults[3]) }
        await eventually(libraries.store.answersWaitingCount == 1)
        XCTAssertTrue(model.deleteSelectedShape())
        model.setDocument(FakeRenderer(pages: 3), url: URL(fileURLWithPath: "/Bibliothek/Anderes.pdf"))
        await eventually(model.availability == .ready)
        XCTAssertNil(model.message)
        libraries.store.failure = .unreachable
        libraries.store.releaseAnswers()
        await changed.value
        for pending in model.pendingWrites { await pending.value }
        XCTAssertTrue(libraries.store.calls.contains("delete x1"))
        XCTAssertNotNil(model.message, "das Löschen meldet seinen Fehler")
        XCTAssertEqual(model.availability, .ready)
    }

    /// Wie beim Löschen: Radieren, das auf eine Änderung wartet und erst nach dem Wechsel
    /// scheitert, lässt das neue Dokument bereit (#337).
    func testErasingFailingAfterTheDocumentChangedLeavesTheNewOneReady() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let ink = MarkupItem(
            id: "x1", type: .ink, color: "#1C1C1E", opacity: 1, page: 0, corners: [], chars: 0..<0, quote: "",
            note: nil, time: nil, author: nil, own: true, ink: [stroke(from: CGPoint(x: 100, y: 100))], inkTool: .pen)
        libraries.store.add(ink)
        let model = await ready(libraries)
        await eventually(model.markups.count == 1)
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        libraries.store.holdAnswers()
        let changed = Task { await model.choose(color: MarkupColor.defaults[3]) }
        await eventually(libraries.store.answersWaitingCount == 1)
        model.tool = .eraser
        model.beginErase(page: 0, point: CGPoint(x: 115, y: 100), zoom: 1)
        let erased = Task { await model.endErase() }
        for _ in 0..<20 { await Task.yield() }
        model.setDocument(FakeRenderer(pages: 3), url: URL(fileURLWithPath: "/Bibliothek/Anderes.pdf"))
        await eventually(model.availability == .ready)
        XCTAssertNil(model.message)
        libraries.store.failure = .unreachable
        libraries.store.releaseAnswers()
        await changed.value
        await erased.value
        XCTAssertTrue(libraries.store.calls.contains { $0.hasPrefix("deleteAll") })
        XCTAssertNotNil(model.message, "das Radieren meldet seinen Fehler")
        XCTAssertEqual(model.availability, .ready)
    }

    /// Erst geändert, dann radiert: Das Radieren wartet auf die Änderung.
    func testAWaitingStrokeChangedAndErasedIsErasedLast() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100], in: model, libraries.store)
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
        let changed = Task { await model.choose(color: MarkupColor.defaults[3]) }
        for _ in 0..<20 { await Task.yield() }
        model.tool = .eraser
        model.beginErase(page: 0, point: CGPoint(x: 115, y: 100), zoom: 1)
        let erased = Task { await model.endErase() }
        for _ in 0..<20 { await Task.yield() }
        libraries.store.releaseInk()
        await changed.value
        await erased.value
        XCTAssertEqual(
            libraries.store.calls.filter { $0.hasPrefix("style") || $0.hasPrefix("deleteAll") },
            ["style i1 ink \(MarkupColor.defaults[3].hex)", "deleteAll [\"i1\"]"])
        XCTAssertEqual(libraries.store.current, [])
        XCTAssertNil(model.message)
    }

    /// Beim allerersten Strich einer Bibliothek gibt es den Begleitordner noch nicht: Stiftart
    /// und Löschen gelten trotzdem (#337).
    func testPenKindDeletionAndErasingOfTheFirstStrokeWithoutCompanionFolder() async {
        for action in ["Stiftart", "Löschen", "Radieren"] {
            let libraries = FakeLibraries()
            let model = await ready(libraries)
            model.tool = .ink(.pen)
            model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 100, y: 100)))
            model.tool = nil
            XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 100), tolerance: 2, location: .zero))
            switch action {
            case "Löschen":
                XCTAssertTrue(model.deleteSelectedShape())
                await eventually(libraries.store.calls.contains("delete i1"))
                await eventually(libraries.store.current.isEmpty)
            case "Radieren":
                model.tool = .eraser
                model.beginErase(page: 0, point: CGPoint(x: 115, y: 100), zoom: 1)
                await model.endErase()
                XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("deleteAll") }, ["deleteAll [\"i1\"]"])
                XCTAssertEqual(libraries.store.current, [])
                XCTAssertTrue(model.markups.isEmpty)
            default:
                await model.choose(inkTool: .marker)
                XCTAssertEqual(libraries.store.current.first?.inkTool, .marker)
                XCTAssertEqual(model.markups.first?.inkTool, .marker)
            }
            XCTAssertNil(model.message)
        }
    }

    /// Schließt das Dokument, während die Datei gerade erkannt wird, gilt diese Antwort: Eine
    /// Einzeldatei ist auf dem iPad danach vielleicht nicht mehr lesbar.
    func testStrokesUseTheFileRecognizedWhileTheDocumentCloses() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        model.tool = .ink(.pen)
        libraries.store.holdIdentify()
        for y in [100, 200] { model.addInk(page: 0, stroke: stroke(from: CGPoint(x: 100, y: CGFloat(y)))) }
        await eventually(libraries.store.identifyWaitingCount == 1)
        model.setDocument(nil, url: nil)
        libraries.store.releaseIdentify()
        await eventually(libraries.store.current.count == 2)
        XCTAssertEqual(libraries.store.calls.filter { $0.hasPrefix("identify") }.count, 1)
    }

    /// Die Hälfte geht gleich nach dem Schließen weg (Tab geschlossen): das Schreiben hält das Modell.
    func testStrokesAreWrittenAfterTheModelIsReleased() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        var model: MarkupModel? = await ready(libraries)
        model?.tool = .ink(.pen)
        for y in [100, 200] { model?.addInk(page: 0, stroke: stroke(from: CGPoint(x: 100, y: CGFloat(y)))) }
        model?.setDocument(nil, url: nil)
        model = nil
        await eventually(libraries.store.current.count == 2)
    }

    /// Lädt die App die Datei neu (nach dem Einbetten beim Schließen, #49), stehen die Striche
    /// danach auch in der neu geladenen Ansicht.
    func testStrokesWaitingWhenTheFileLoadsAgainAreWrittenAndShown() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100, 200], in: model, libraries.store)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.availability == .ready)
        libraries.store.releaseInk()
        await eventually(libraries.changes == 1)
        // Wie die Ansicht: jede Änderung der Bibliothek lädt die Markierungen neu.
        model.reload()
        await eventually(model.markups.map(\.id) == ["i1", "i2"])
    }

    /// Eine Notiz an einem wartenden Strich und das Löschen eines wartenden Strichs gelten
    /// auch nach dem Schließen: gelöscht kommt er nicht wieder.
    func testNoteAndDeletionOfAWaitingStrokeSurviveClosing() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100, 200, 300], in: model, libraries.store)
        model.tool = nil
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 200), tolerance: 2, location: .zero))
        XCTAssertTrue(model.deleteSelectedShape())
        // Das Löschen läuft an und wartet auf den Strich.
        for _ in 0..<20 { await Task.yield() }
        XCTAssertTrue(model.openMenu(page: 0, point: CGPoint(x: 115, y: 300), tolerance: 2, location: .zero))
        await model.openNote()
        model.editNote("Wichtig")
        model.setDocument(nil, url: nil)
        libraries.store.releaseInk()
        await eventually(libraries.store.calls.contains("delete i2"))
        await eventually(libraries.store.notes["i3"] == "Wichtig")
        await eventually(libraries.store.current.map(\.id) == ["i1", "i3"])
    }

    /// Radierte Striche, die beim Schließen noch warten, sind danach gelöscht, auch der, den
    /// der Kern vor dem Schließen noch geschrieben hat.
    func testErasedWaitingStrokesStayErasedAfterClosing() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100, 200], in: model, libraries.store)
        model.tool = .eraser
        model.beginErase(page: 0, point: CGPoint(x: 115, y: 100), zoom: 1)
        model.moveErase(to: CGPoint(x: 115, y: 200))
        let erased = Task { await model.endErase() }
        for _ in 0..<20 { await Task.yield() }
        // Der erste kommt noch vor dem Schließen in den Store, der zweite wartet weiter.
        libraries.store.releaseInk()
        libraries.store.holdInk()
        await eventually(libraries.store.current.count == 1 && libraries.store.inkWaitingCount == 1)
        model.setDocument(nil, url: nil)
        libraries.store.releaseInk()
        await erased.value
        await eventually(libraries.store.calls.contains { $0.hasPrefix("deleteAll") })
        XCTAssertEqual(libraries.store.current, [])
        // Nach dem Strich meldet auch das Radieren die Änderung, damit offene Ansichten neu laden.
        await eventually(libraries.changes == 2)
    }

    /// Scheitert das Schreiben nach dem Wechsel, sagt es eine Meldung.
    func testAStrokeFailingAfterTheDocumentChangedIsReported() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        let model = await ready(libraries)
        await drawHeld([100, 200], in: model, libraries.store)
        model.setDocument(nil, url: nil)
        libraries.store.failure = .failed("voll")
        libraries.store.releaseInk()
        await eventually(model.message != nil)
    }

    /// Die erste Annotation macht die Datei zum Dokument: „In PDF schreiben…“ geht gleich, ohne
    /// dass das Dokument neu lädt; eine Einzeldatei lädt sonst nie von selbst neu.
    func testTheFirstAnnotationAllowsEmbedding() async {
        let kinds: [(String, @MainActor (MarkupModel) async -> Void)] = [
            ("Markierung", { model in
                await self.select(model)
                await model.choose(color: MarkupColor.defaults[0])
            }),
            ("Form", { model in
                model.tool = .shape(.rect)
                model.tapped(page: 0, point: CGPoint(x: 100, y: 100), tolerance: 1, location: .zero)
            }),
            ("Strich", { model in
                model.tool = .ink(.pen)
                model.addInk(page: 0, stroke: self.stroke(from: CGPoint(x: 100, y: 100)))
            }),
            ("Lesezeichen", { model in _ = await model.toggleBookmark(page: 0, name: "Seite 1") }),
        ]
        for (name, annotate) in kinds {
            for path in [file, URL(fileURLWithPath: "/Downloads/Einzeln.pdf")] {
                let libraries = FakeLibraries()
                let model = model(libraries)
                model.setDocument(FakeRenderer(pages: 3), url: path)
                await eventually(model.availability == .ready)
                XCTAssertFalse(model.canEmbed, "noch kein Dokument")
                await annotate(model)
                await eventually(model.canEmbed)
                XCTAssertTrue(model.canEmbed, "\(name) in \(path.lastPathComponent)")
            }
        }
    }

    /// Auch eine Lesestelle macht die Datei einer Bibliothek zum Dokument (#331).
    func testTheFirstReadingPlaceAllowsEmbedding() async {
        let libraries = FakeLibraries()
        let model = await ready(libraries)
        XCTAssertFalse(model.canEmbed, "noch kein Dokument")
        model.saveReading(ReadingPlace(page: 2, offset: 0, settings: ViewSettings()), final: false)
        await eventually(model.canEmbed)
    }

    // MARK: Neue Fassung (#37)

    private func orphan(_ id: String, quote: String?, suggestion: OrphanItem.Suggestion? = nil) -> OrphanItem {
        OrphanItem(
            id: id, type: .highlight, color: "#FFD60A", quote: quote, page: 1, note: false,
            reason: quote == nil ? .pageMissing : .notFound, suggestion: suggestion)
    }

    /// Nach dem Neu-Verankern zeigt der Hinweis die Zahlen und die Verwaisten; „Von Hand setzen“
    /// nimmt die nächste Auswahl statt des Menüs, „Hier verankern“ den Vorschlag, „Später“
    /// blendet den Hinweis bis zum nächsten Öffnen aus.
    func testReanchorNoticeAndPlacingOrphans() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let suggestion = OrphanItem.Suggestion(
            page: 0, chars: 4..<9, corners: [], text: "Wörter", similarity: 0.91)
        let similar = orphan("o1", quote: "Worte", suggestion: suggestion)
        let lost = orphan("o2", quote: "Satz")
        let page = orphan("o3", quote: nil)
        libraries.store.reanchorResult = ReanchorSummary(
            total: 3, found: 1, anchored: 1, orphans: [similar, lost, page], newVersion: true, pagesBefore: 2,
            pagesNow: 3)
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.reanchorNotice != nil)
        XCTAssertEqual(model.orphans.map(\.id), ["o1", "o2", "o3"])
        XCTAssertEqual(model.reanchorNotice?.pagesBefore, 2)
        XCTAssertEqual(model.reanchorNotice?.found, 1)

        // Ohne Zitat lässt sich nichts von Hand setzen.
        model.startPlacing(page)
        XCTAssertNil(model.placing)
        model.startPlacing(lost)
        XCTAssertEqual(model.placing, lost)
        await select(model)
        await eventually(libraries.store.calls.contains("place o2 1 2..<6"))
        await eventually(model.placing == nil)
        XCTAssertNil(model.menu, "kein Menü beim Setzen")
        await eventually(!model.orphans.contains { $0.id == "o2" })

        await model.acceptSuggestion(similar)
        XCTAssertEqual(libraries.store.calls.last, "place o1 0 4..<9")
        await eventually(model.orphans.map(\.id) == ["o3"])
        XCTAssertNotNil(model.reanchorNotice, "verankert in diesem Öffnen")

        // Löschen nimmt sie aus Liste und Hinweis, ohne neues Laden.
        await model.deleteAnnotation("o3")
        XCTAssertEqual(libraries.store.calls.last, "delete o3")
        XCTAssertTrue(model.orphans.isEmpty)
        XCTAssertEqual(model.reanchorNotice?.orphans, [])

        model.dismissReanchorNotice()
        XCTAssertNil(model.reanchorNotice)
        let runs = libraries.store.reanchorCount
        model.reload()
        await eventually(libraries.store.reanchorCount > runs)
        XCTAssertNil(model.reanchorNotice, "„Später“ gilt bis zum nächsten Öffnen")
        XCTAssertTrue(model.orphans.isEmpty)

        // Ein neues Öffnen zeigt ihn wieder, solange Verwaiste da sind.
        libraries.store.reanchorResult.orphans = [page]
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.reanchorNotice != nil)
    }

    /// Der Hinweis bleibt nach einem Neu-Verankern in diesem Öffnen auch ohne Verwaiste stehen;
    /// Setzen zählt eine Markierung zu den wiedergefundenen, Löschen nimmt sie aus der Summe.
    func testReanchorNoticeCountsFollowPlacingAndDeleting() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let first = orphan("o1", quote: "Satz")
        let second = orphan("o2", quote: "Wort")
        libraries.store.reanchorResult = ReanchorSummary(
            total: 3, found: 1, anchored: 1, orphans: [first, second], newVersion: true, pagesNow: 3)
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.reanchorNotice?.orphans.count == 2)
        XCTAssertEqual(model.reanchorNotice?.found, 1)
        libraries.store.reanchorResult.anchored = 0

        model.startPlacing(first)
        await select(model)
        await eventually(libraries.store.calls.contains("place o1 1 2..<6"))
        await eventually(model.reanchorNotice?.found == 2)
        XCTAssertEqual(model.reanchorNotice?.orphans.map(\.id), ["o2"])

        model.showsOrphans = true
        await model.deleteAnnotation("o2")
        XCTAssertEqual(model.reanchorNotice?.total, 2, "die gelöschte zählt nicht mehr mit")
        XCTAssertEqual(model.reanchorNotice?.orphans, [])
        XCTAssertFalse(model.showsOrphans, "ohne Verwaiste schließt die Liste")

        // Ohne Verwaiste bleibt der Hinweis, weil dieses Öffnen neu verankert hat.
        let runs = libraries.store.reanchorCount
        model.reload()
        await eventually(libraries.store.reanchorCount > runs)
        XCTAssertEqual(model.reanchorNotice?.found, 2)
        XCTAssertEqual(model.reanchorNotice?.total, 2)
        XCTAssertNotNil(model.reanchorNotice)
    }

    /// „Als freie Notiz behalten“ nimmt die Verwaiste aus Liste und Hinweis, zählt sie nicht mehr
    /// zu den Markierungen am Text und lässt sich widerrufen; ohne Zitat geht es nicht (#221).
    func testKeepingAnOrphanAsNote() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let first = orphan("o1", quote: "Satz")
        let second = orphan("o2", quote: "Wort")
        let page = orphan("o3", quote: nil)
        libraries.store.reanchorResult = ReanchorSummary(
            total: 3, found: 1, anchored: 1, orphans: [first, second, page], newVersion: true, pagesNow: 3)
        let model = model(libraries)
        let manager = UndoManager()
        manager.groupsByEvent = false
        model.undoManager = manager
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(model.reanchorNotice?.orphans.count == 3)
        libraries.store.reanchorResult.anchored = 0

        // Ohne Zitat gibt es nichts zu behalten.
        await model.keepAsNote(page)
        XCTAssertFalse(libraries.store.calls.contains("keep o3"))

        model.showsOrphans = true
        await model.keepAsNote(first)
        XCTAssertEqual(libraries.store.calls.last, "keep o1")
        XCTAssertEqual(model.orphans.map(\.id), ["o2", "o3"])
        XCTAssertEqual(model.reanchorNotice?.orphans.map(\.id), ["o2", "o3"])
        XCTAssertEqual(model.reanchorNotice?.total, 2, "keine Markierung am Text mehr")
        XCTAssertEqual(model.reanchorNotice?.found, 1)
        XCTAssertTrue(model.showsOrphans, "die Liste bleibt, solange Verwaiste da sind")
        XCTAssertTrue(manager.canUndo)
        XCTAssertEqual(manager.undoActionName, "Als freie Notiz behalten")

        manager.undo()
        await eventually(libraries.store.calls.contains("apply []"))

        // Ein Fehler kommt als Meldung, die Verwaiste bleibt.
        libraries.store.failure = .failed("Platte voll")
        await model.keepAsNote(second)
        XCTAssertEqual(model.orphans.map(\.id), ["o2", "o3"])
        XCTAssertNotNil(model.message)
    }

    /// Escape und ein Werkzeug brechen das Setzen ab; ohne Neues und ohne Verwaiste gibt es
    /// keinen Hinweis; ein Fehler beim Setzen kommt als Meldung.
    func testPlacingIsCancelledAndFailuresAreShown() async {
        let libraries = FakeLibraries()
        libraries.exists = true
        libraries.store.state = .document
        let model = model(libraries)
        model.setDocument(FakeRenderer(pages: 3), url: file)
        await eventually(libraries.store.reanchorCount > 0)
        XCTAssertNil(model.reanchorNotice)
        XCTAssertTrue(model.orphans.isEmpty)

        let lost = orphan("o2", quote: "Satz")
        libraries.store.reanchorResult = ReanchorSummary(
            total: 1, found: 0, anchored: 0, orphans: [lost], newVersion: true, pagesNow: 3)
        model.reload()
        await eventually(model.reanchorNotice != nil)
        XCTAssertNil(model.reanchorNotice?.pagesBefore)
        model.startPlacing(lost)
        model.cancelShapes()
        XCTAssertNil(model.placing, "Escape bricht ab")
        model.startPlacing(lost)
        model.tool = .text(.highlight)
        XCTAssertNil(model.placing, "ein Werkzeug bricht ab")
        model.tool = nil
        model.startPlacing(lost)
        model.cancelPlacing()
        XCTAssertNil(model.placing)

        libraries.store.failure = .readOnly
        model.startPlacing(lost)
        await select(model)
        await eventually(model.message == MarkupFailure.readOnly.message)
        XCTAssertEqual(model.orphans.map(\.id), ["o2"])
    }
}
