// Probelauf der Swift-Anbindung: öffnet ein PDF über den Kern, holt eine Kachel
// und macht daraus ein CGImage, dazu Bibliothek, Lesestellen, Index und Markierungen.
// Aufruf: ffi-smoke <Pfad zu libpdfium.dylib>
import CoreGraphics
import CoreText
import Foundation

/// Temp folder of this run, removed again on every exit.
let dir = FileManager.default.temporaryDirectory
    .appendingPathComponent("amiscara-annotate-ffi-smoke-\(ProcessInfo.processInfo.processIdentifier)")

func fail(_ message: String) -> Never {
    try? FileManager.default.removeItem(at: dir)
    FileHandle.standardError.write(Data("annotate-ffi: \(message)\n".utf8))
    exit(1)
}

let arguments = CommandLine.arguments
guard arguments.count == 2 else { fail("Aufruf: ffi-smoke <libpdfium.dylib>") }
let pdfiumLibrary = arguments[1]

let version = coreVersion()
if version.isEmpty { fail("leere Kern-Version") }

/// One page of 200 x 100 points, the left half filled black (as in the core tests);
/// with `password` protected by it (owner password `besitzer`), with `allowsCopying` false
/// also with copying denied.
func writeSamplePDF(to url: URL, password: String? = nil, allowsCopying: Bool = true) {
    var box = CGRect(x: 0, y: 0, width: 200, height: 100)
    let info: [CFString: Any]? = password.map {
        [kCGPDFContextUserPassword: $0, kCGPDFContextOwnerPassword: "besitzer",
         kCGPDFContextAllowsCopying: allowsCopying]
    }
    guard let context = CGContext(url as CFURL, mediaBox: &box, info as CFDictionary?) else {
        fail("PDF lässt sich nicht anlegen")
    }
    context.beginPDFPage(nil)
    context.setFillColor(CGColor(gray: 0, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: 100, height: 100))
    context.endPDFPage()
    context.closePDF()
}

/// Draws `image` into an RGBA bitmap and returns the pixel at (x, y), y from the top.
func pixel(of image: CGImage, x: Int, y: Int) -> [UInt8] {
    let width = image.width, height = image.height
    var data = [UInt8](repeating: 0, count: width * height * 4)
    let drawn: Bool = data.withUnsafeMutableBytes { buffer in
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(
                  data: buffer.baseAddress, width: width, height: height,
                  bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return false }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return true
    }
    if !drawn { fail("Bitmap lässt sich nicht anlegen") }
    let start = (y * width + x) * 4
    return Array(data[start..<start + 4])
}

do {
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = dir.appendingPathComponent("probe.pdf")
    writeSamplePDF(to: file)

    let session = try AnnotateSession(pdfiumLibrary: pdfiumLibrary)
    let document = try session.open(path: file.path, password: nil)
    guard document.pageCount() == 1 else { fail("Seitenzahl \(document.pageCount()) statt 1") }
    let size = try document.pageSize(page: 0)
    guard abs(size.width - 200) < 0.5, abs(size.height - 100) < 0.5 else {
        fail("Seitengröße \(size.width) x \(size.height) statt 200 x 100")
    }
    guard document.copyAllowed() else { fail("PDF ohne Schutz verbietet das Kopieren") }
    let outline = try document.outline()
    guard outline.isEmpty else { fail("Gliederung mit \(outline.count) Einträgen statt leer") }

    let tile = try document.renderTile(
        request: TileRequest(page: 0, x: 0, y: 0, width: 200, height: 100, scale: 1))
    guard tile.width == 200, tile.height == 100, tile.rgba.count == 200 * 100 * 4 else {
        fail("Kachel \(tile.width) x \(tile.height) mit \(tile.rgba.count) Bytes")
    }
    guard let provider = CGDataProvider(data: tile.rgba as CFData),
          let space = CGColorSpace(name: CGColorSpace.sRGB),
          let image = CGImage(
              width: Int(tile.width), height: Int(tile.height),
              bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: Int(tile.width) * 4,
              space: space,
              bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
              provider: provider, decode: nil, shouldInterpolate: false,
              intent: .defaultIntent)
    else { fail("Kachel ergibt kein CGImage") }

    let dark = pixel(of: image, x: 50, y: 50)
    guard dark[0..<3].allSatisfy({ $0 < 32 }) else { fail("Pixel links nicht dunkel: \(dark)") }
    let white = pixel(of: image, x: 150, y: 50)
    guard white[0..<3].allSatisfy({ $0 > 223 }) else { fail("Pixel rechts nicht weiß: \(white)") }

    // Kachelauftrag des Render-Workers (#113): dieselben Pixel, einmal abholbar, abbrechbar.
    let request = TileRequest(page: 0, x: 0, y: 0, width: 200, height: 100, scale: 1)
    let job = document.requestTile(request: request, style: .normal, priority: .visible)
    guard try job.wait() == tile else { fail("Kachelauftrag ergibt andere Pixel") }
    do {
        _ = try job.wait()
        fail("Kachelauftrag zweimal abgeholt")
    } catch AnnotateError.Cancelled {
        // erwartet
    }
    let cancelled = document.requestTile(request: request, style: .night, priority: .thumbnail)
    cancelled.cancel()
    do {
        _ = try cancelled.wait()
        fail("abgebrochener Kachelauftrag lieferte eine Kachel")
    } catch AnnotateError.Cancelled {
        // erwartet
    }

    // Titelseite für das Raster: längere Kante 320 Pixel, das Seitenverhältnis bleibt.
    let thumbnail = try session.thumbnail(path: file.path, maxEdgePx: 320)
    guard abs(Int(thumbnail.width) - 320) <= 1, abs(Int(thumbnail.height) - 160) <= 1 else {
        fail("Titelseite \(thumbnail.width) x \(thumbnail.height) statt 320 x 160")
    }

    do {
        _ = try session.open(path: dir.appendingPathComponent("fehlt.pdf").path, password: nil)
        fail("fehlende Datei geöffnet")
    } catch AnnotateError.FileNotFound {
        // erwartet
    }

    // Mit Passwort: ohne wirft der Kern Password, mit dem richtigen öffnet er.
    let locked = dir.appendingPathComponent("geschuetzt.pdf")
    writeSamplePDF(to: locked, password: "geheim")
    do {
        _ = try session.open(path: locked.path, password: nil)
        fail("geschütztes PDF ohne Passwort geöffnet")
    } catch AnnotateError.Password {
        // erwartet
    }
    let unlocked = try session.open(path: locked.path, password: "geheim")
    guard unlocked.pageCount() == 1 else {
        fail("geschütztes PDF: Seitenzahl \(unlocked.pageCount()) statt 1")
    }

    // Kopierverbot (#284): mit dem Benutzerpasswort gesperrt, mit dem Besitzerpasswort frei.
    let copyLocked = dir.appendingPathComponent("kopierschutz.pdf")
    writeSamplePDF(to: copyLocked, password: "geheim", allowsCopying: false)
    guard try !session.open(path: copyLocked.path, password: "geheim").copyAllowed() else {
        fail("Kopierverbot mit dem Benutzerpasswort nicht erkannt")
    }
    guard try session.open(path: copyLocked.path, password: "besitzer").copyAllowed() else {
        fail("Besitzerpasswort gibt das Kopieren nicht frei")
    }
} catch {
    fail("\(error)")
}

// --- Dateizugriff der Bibliothek: Foreign Trait aus Swift (docs/spikes/icloud.md) ---

/// Bibliothek im Speicher: erfüllt `LibraryFiles` so, wie es die Versuchs-App und
/// später die echte Hülle tun, nur ohne Dateisystem.
final class MemoryFiles: LibraryFiles, @unchecked Sendable {
    private let guardLock = NSLock()
    private var contents: [String: Data] = [:]
    /// Pfade, die als nicht geladen gemeldet werden, bis sie geladen sind.
    private var evicted: Set<String> = []
    /// Pfade, deren Lesen mit `NotFound` fehlschlägt (Datei zwischen Auflisten und Lesen weg).
    private var vanished: Set<String> = []
    private(set) var downloads: [String] = []
    /// Zählt die Schreibvorgänge je Pfad, gemeldet als `modified`.
    private var writes: [String: UInt64] = [:]

    init(evicted: [String: Data] = [:]) {
        for (path, data) in evicted {
            contents[path] = data
            writes[path] = 1
            self.evicted.insert(path)
        }
    }

    /// Lässt eine angeforderte Datei ankommen, als hätte iCloud sie geliefert.
    func letArrive(_ path: String) {
        guardLock.lock()
        defer { guardLock.unlock() }
        evicted.remove(path)
    }

    /// Lässt das Lesen dieses Pfads mit `NotFound` fehlschlagen, wie eine Datei, die
    /// zwischen Auflisten und Lesen verschwindet.
    func letVanish(_ path: String) {
        guardLock.lock()
        defer { guardLock.unlock() }
        vanished.insert(path)
    }

    func list() throws -> [FileEntry] {
        guardLock.lock()
        defer { guardLock.unlock() }
        return contents.keys.sorted().map { path in
            let away = evicted.contains(path)
            return FileEntry(
                path: path,
                size: away ? 0 : UInt64(contents[path]?.count ?? 0),
                modified: writes[path] ?? 0,
                state: away ? .notDownloaded : .local)
        }
    }

    func listFolder(folder: String) throws -> [FileEntry] {
        try list().filter { $0.path.hasPrefix(folder) }
    }

    /// Da, sobald eine Datei darunter liegt (#238).
    func folderExists(folder: String) throws -> Bool {
        try !listFolder(folder: folder).isEmpty
    }

    func readFrom(path: String, offset: UInt64) throws -> Data {
        guardLock.lock()
        defer { guardLock.unlock() }
        if vanished.contains(path) { throw FileAccessError.NotFound }
        guard let data = contents[path] else { throw FileAccessError.NotFound }
        if evicted.contains(path) { throw FileAccessError.NotDownloaded }
        let from = min(Int(offset), data.count)
        return data.subdata(in: from..<data.count)
    }

    func append(path: String, data: Data) throws {
        guardLock.lock()
        defer { guardLock.unlock() }
        contents[path, default: Data()].append(data)
        writes[path, default: 0] += 1
    }

    func createNew(path: String, data: Data) throws -> Bool {
        guardLock.lock()
        defer { guardLock.unlock() }
        guard contents[path] == nil else { return false }
        contents[path] = data
        writes[path, default: 0] += 1
        return true
    }

    func replace(path: String, data: Data) throws {
        guardLock.lock()
        defer { guardLock.unlock() }
        contents[path] = data
        evicted.remove(path)
        writes[path, default: 0] += 1
    }

    func remove(path: String) throws -> Bool {
        guardLock.lock()
        defer { guardLock.unlock() }
        evicted.remove(path)
        return contents.removeValue(forKey: path) != nil
    }

    func startDownload(path: String) throws {
        guardLock.lock()
        defer { guardLock.unlock() }
        // Die Datei kommt erst mit letArrive an, nicht schon hier: sonst wäre die
        // Zusicherung "genau eine Anforderung" leer, weil der Kern beim nächsten
        // Durchlauf nie wieder in den Anforderungs-Zweig käme.
        downloads.append(path)
    }
}

/// Pfade der Logdateien, der Ordner kommt aus dem Kern.
let probeLog = "\(libraryLogFolder())probe/a.txt"
let fremdLog = "\(libraryLogFolder())fremd/a.txt"

func tail(_ snapshot: LibrarySnapshot, _ path: String) -> LogTail {
    guard let log = snapshot.logs.first(where: { $0.path == path }) else {
        fail("kein Log \(path) im Abbild")
    }
    return log
}

func state(_ snapshot: LibrarySnapshot, _ path: String) -> FileState {
    guard let file = snapshot.files.first(where: { $0.path == path }) else {
        fail("keine Datei \(path) im Abbild")
    }
    return file.state
}

do {
    let files = MemoryFiles()
    let library = AnnotateLibrary(files: files)
    let appended = try library.appendLine(path: probeLog, text: "erste Zeile")
    guard appended.refreshError == nil, let written = appended.snapshot else {
        fail("Anhängen ohne Abbild: \(appended.refreshError ?? "kein Grund")")
    }
    guard tail(written, probeLog).lines == ["erste Zeile"] else {
        fail("Zeile fehlt: \(tail(written, probeLog).lines)")
    }
    guard state(written, probeLog) == .local else { fail("Log nicht lokal") }

    // Ein ausgelagertes Log wird genau einmal angefordert und steht dabei als geladen werdend da.
    let away = MemoryFiles(evicted: [fremdLog: Data("fremd\n".utf8)])
    let awayLibrary = AnnotateLibrary(files: away)
    let first = try awayLibrary.refresh()
    guard state(first, fremdLog) == .downloading else {
        fail("ausgelagertes Log nicht als geladen werdend: \(state(first, fremdLog))")
    }
    guard away.downloads == [fremdLog] else { fail("Anforderungen \(away.downloads)") }
    // Noch nicht da: der Kern darf kein zweites Mal anfordern.
    let second = try awayLibrary.refresh()
    guard state(second, fremdLog) == .downloading else {
        fail("nicht mehr als geladen werdend: \(state(second, fremdLog))")
    }
    guard away.downloads == [fremdLog] else {
        fail("zweite Anforderung: \(away.downloads)")
    }
    away.letArrive(fremdLog)
    let third = try awayLibrary.refresh()
    guard state(third, fremdLog) == .local else {
        fail("nach dem Laden nicht lokal: \(state(third, fremdLog))")
    }
    guard tail(third, fremdLog).lines == ["fremd"] else {
        fail("Zeile nach dem Laden fehlt: \(tail(third, fremdLog).lines)")
    }

    // Ein in Swift geworfenes NotFound bricht den Durchlauf nicht ab.
    let gone = MemoryFiles()
    let goneLibrary = AnnotateLibrary(files: gone)
    _ = try goneLibrary.appendLine(path: probeLog, text: "eins")
    try gone.append(path: probeLog, data: Data("zwei\n".utf8))
    gone.letVanish(probeLog)
    let after = try goneLibrary.refresh()
    guard after.logs.isEmpty else { fail("verschwundenes Log noch im Abbild") }
} catch {
    fail("Bibliothek: \(error)")
}

// --- Bibliotheksansicht: Katalog und Regal ---

do {
    let listing = [
        FileEntry(path: "Statistik/Blatt 10.pdf", size: 3, modified: 2, state: .local),
        FileEntry(path: "Statistik/Blatt 2.PDF", size: 5, modified: 1, state: .notDownloaded),
        FileEntry(path: "\(libraryDataFolder())assets/bild.pdf", size: 1, modified: 0, state: .local),
        FileEntry(path: "notizen.txt", size: 1, modified: 0, state: .local),
    ]
    // Ohne Begleitordner und ohne Nicht-PDF.
    let documents = catalogDocuments(files: listing)
    guard documents.map(\.path) == ["Statistik/Blatt 10.pdf", "Statistik/Blatt 2.PDF"] else {
        fail("Katalog \(documents.map(\.path))")
    }
    let sorted = catalogSort(documents: documents, key: .name, ascending: true, lastOpened: [:])
    guard sorted.map(\.name) == ["Blatt 2", "Blatt 10"] else {
        fail("Sortierung \(sorted.map(\.name))")
    }
    let folders = catalogFolders(documents: documents)
    guard folders.count == 1, folders[0].path == "Statistik", folders[0].count == 2 else {
        fail("Ordner \(folders)")
    }

    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let shelfFolder = dir.appendingPathComponent("daten")
    let shelf = try AnnotateShelf.open(dataFolder: shelfFolder.path)
    try shelf.addLibrary(id: "a", name: "Studium", path: "/x/Studium", bookmark: Data([1, 2]))
    do {
        try shelf.addLibrary(id: "b", name: "Innen", path: "/x/Studium/Statistik", bookmark: Data([3]))
        fail("verschachtelte Bibliothek angenommen")
    } catch ShelfError.Nested(let name) {
        guard name == "Studium" else { fail("verschachtelt mit \(name)") }
    }
    try shelf.setFavorite(library: "a", path: "Statistik/Blatt 2.PDF", favorite: true)
    try shelf.noteOpened(
        recent: Recent(
            target: .library(library: "a", path: "Statistik/Blatt 10.pdf"),
            size: 3, modifiedMs: 2, openedMs: 100))
    // Favorit und Zuletzt überstehen das Neuöffnen.
    let again = try AnnotateShelf.open(dataFolder: shelfFolder.path)
    guard try again.libraries().map(\.bookmark) == [Data([1, 2])] else { fail("Bookmark verloren") }
    guard try again.favorites() == [Favorite(library: "a", path: "Statistik/Blatt 2.PDF")] else {
        fail("Favoriten \(try again.favorites())")
    }
    guard try again.lastOpened(library: "a") == ["Statistik/Blatt 10.pdf": 100] else {
        fail("Zuletzt \(try again.lastOpened(library: "a"))")
    }
} catch {
    fail("Bibliotheksansicht: \(error)")
}

// --- Lesestellen im Datenordner der App ---

do {
    let folder = FileManager.default.temporaryDirectory
        .appendingPathComponent("amiscara-annotate-ffi-smoke-reading-\(ProcessInfo.processInfo.processIdentifier)")
    try? FileManager.default.removeItem(at: folder)
    defer { try? FileManager.default.removeItem(at: folder) }
    let store = AnnotateReadingStore(dataFolder: folder.path)
    guard store.position(path: "/probe.pdf") == nil else { fail("Lesestelle ohne Datei") }
    let saved = ReadingPosition(
        page: 39, offset: 0.5, view: .twoPages, coverAlone: false, zoom: .free(zoom: 1.5))
    try store.setPosition(path: "/probe.pdf", position: saved)
    let again = AnnotateReadingStore(dataFolder: folder.path)
    guard again.position(path: "/probe.pdf") == saved else {
        fail("Lesestelle \(String(describing: again.position(path: "/probe.pdf"))) statt \(saved)")
    }
    let sideways = ReadingPosition(
        page: 7, offset: 0.25, view: .continuousHorizontal, coverAlone: true, zoom: .fitPage)
    try store.setPosition(path: "/quer.pdf", position: sideways)
    guard AnnotateReadingStore(dataFolder: folder.path).position(path: "/quer.pdf") == sideways else {
        fail("Lesestelle horizontal nicht zurückgelesen")
    }
    // Die App rechnet mit derselben Schwelle wie der Kern (ReadingPlace.offsetStep, #40).
    guard readingOffsetStep() == 0.01 else { fail("Schwelle der Lesestelle \(readingOffsetStep()) statt 0.01") }
} catch {
    fail("Lesestelle: \(error)")
}

// --- Volltextindex: ein Text-PDF indizieren und finden (docs/index.md) ---

/// Ein PDF mit einer Zeile Text auf einer Seite, als Daten.
func textPDF(_ text: String) -> Data {
    let data = NSMutableData()
    var box = CGRect(x: 0, y: 0, width: 400, height: 100)
    guard let consumer = CGDataConsumer(data: data as CFMutableData),
          let context = CGContext(consumer: consumer, mediaBox: &box, nil)
    else { fail("Text-PDF lässt sich nicht anlegen") }
    context.beginPDFPage(nil)
    let font = CTFontCreateWithName("Helvetica" as CFString, 12, nil)
    let line = CTLineCreateWithAttributedString(
        NSAttributedString(string: text, attributes: [NSAttributedString.Key(kCTFontAttributeName as String): font]))
    context.textPosition = CGPoint(x: 20, y: 50)
    CTLineDraw(line, context)
    context.endPDFPage()
    context.closePDF()
    return data as Data
}

do {
    let indexDir = dir.appendingPathComponent("index")
    defer { try? FileManager.default.removeItem(at: dir) }
    let files = MemoryFiles()
    let pdfPath = "Bibliothek/probe.pdf"
    try files.append(path: pdfPath, data: textPDF("Ein Probewort für den Index"))
    let session = try AnnotateSession(pdfiumLibrary: pdfiumLibrary)
    let index = try session.openIndex(files: files, dir: indexDir.path)
    index.update(files: try files.list())
    let deadline = Date().addingTimeInterval(30)
    while index.status().busy {
        if Date() > deadline { fail("Index wird nicht fertig: \(index.status())") }
        Thread.sleep(forTimeInterval: 0.02)
    }
    let status = index.status()
    guard status.indexed == 1, status.pending == 0, status.failed == 0 else {
        fail("Indexstand \(status)")
    }
    let result = try index.search(query: "probe", maxDocuments: 10)
    guard result.documentCount == 1, result.notSearched == 0,
          let document = result.documents.first, document.path == pdfPath,
          let hit = document.pages.first
    else { fail("Suche ohne Treffer: \(result)") }
    guard hit.page == 0, hit.charStart == 4, hit.charCount == 9 else {
        fail("Treffer an Seite \(hit.page), Stelle \(hit.charStart), Länge \(hit.charCount)")
    }
    // Bereiche zählen Unicode-Skalarwerte, nicht Grapheme.
    let snippet = Array(hit.snippet.unicodeScalars)
    guard let mark = hit.highlights.first,
          String(String.UnicodeScalarView(snippet[Int(mark.start)..<Int(mark.start + mark.count)]))
              == "Probewort"
    else { fail("Ausschnitt \(hit.snippet) mit \(hit.highlights)") }
    let pages = try index.searchDocument(query: "INDEX", path: pdfPath)
    guard pages.map(\.page) == [0] else { fail("Suche im Dokument: \(pages)") }
    // Vorschau der Trefferseite mit dem Rechteck des Treffers, und dasselbe Rechteck über
    // das offene Dokument.
    let previewFile = dir.appendingPathComponent("vorschau.pdf")
    try files.readFrom(path: pdfPath, offset: 0).write(to: previewFile)
    let range = CharRange(start: hit.charStart, count: hit.charCount)
    let preview = try session.pagePreview(path: previewFile.path, page: hit.page, maxEdgePx: 400, hit: range)
    guard abs(Int(preview.tile.width) - 400) <= 1, preview.tile.rgba.count > 0,
          abs(preview.width - 400) < 0.5, preview.rects.count == 1,
          let box = preview.rects.first, box.right > box.left, box.bottom > box.top
    else { fail("Vorschau \(preview.tile.width) x \(preview.tile.height) mit \(preview.rects)") }
    let opened = try session.open(path: previewFile.path, password: nil)
    let rects = try opened.textRects(page: hit.page, start: hit.charStart, count: hit.charCount)
    guard rects == preview.rects else { fail("Rechtecke \(rects) statt \(preview.rects)") }
    guard try index.search(query: "fehltganz", maxDocuments: 10).documents.isEmpty else {
        fail("Treffer für ein fehlendes Wort")
    }
} catch {
    fail("Index: \(error)")
}

// --- Markierungen: über einen Dateizugriff mit LibraryFileWriter (docs/app.md) ---

/// Bibliothek auf der Platte wie in der App: anhängen mit `LibraryFileWriter`
/// (Dateikoordination, F_FULLFSYNC), lesen mit `LibraryFileReader`, auflisten direkt.
final class DiskFiles: LibraryFiles, @unchecked Sendable {
    let root: URL

    init(root: URL) { self.root = root }

    private func url(_ path: String) -> URL {
        path.split(separator: "/").reduce(root) { $0.appendingPathComponent(String($1)) }
    }

    func list() throws -> [FileEntry] {
        lists += 1
        return try entries()
    }

    private func entries() throws -> [FileEntry] {
        guard let walker = FileManager.default.enumerator(
            at: root, includingPropertiesForKeys: [.fileSizeKey, .isRegularFileKey])
        else { return [] }
        var entries: [FileEntry] = []
        let base = root.standardizedFileURL.resolvingSymlinksInPath().path + "/"
        for case let file as URL in walker {
            let values = try file.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
            guard values.isRegularFile == true else { continue }
            let path = file.standardizedFileURL.resolvingSymlinksInPath().path
            guard path.hasPrefix(base) else { continue }
            entries.append(
                FileEntry(
                    path: String(path.dropFirst(base.count)), size: UInt64(values.fileSize ?? 0),
                    modified: 0, state: .local))
        }
        return entries
    }

    /// Gezählt, damit der Probelauf sieht, dass der Abgleich nur die Logs auflistet.
    private(set) var lists = 0

    func listFolder(folder: String) throws -> [FileEntry] {
        try entries().filter { $0.path.hasPrefix(folder) }
    }

    /// Da, sobald eine Datei darunter liegt (#238).
    func folderExists(folder: String) throws -> Bool {
        try !listFolder(folder: folder).isEmpty
    }

    func readFrom(path: String, offset: UInt64) throws -> Data {
        do throws(LibraryReadError) {
            return try LibraryFileReader.read(url: url(path), from: offset)
        } catch {
            switch error {
            case .notFound: throw FileAccessError.NotFound
            case .notDownloaded: throw FileAccessError.NotDownloaded
            case .failed(let detail): throw FileAccessError.Io(detail: detail)
            }
        }
    }

    func append(path: String, data: Data) throws {
        do throws(LibraryWriteError) {
            try LibraryFileWriter.append(url: url(path), data: data)
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    func createNew(path: String, data: Data) throws -> Bool {
        do throws(LibraryWriteError) {
            return try LibraryFileWriter.createNew(url: url(path), data: data)
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    func replace(path: String, data: Data) throws {
        do throws(LibraryWriteError) {
            try LibraryFileWriter.replace(url: url(path), data: data)
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    func remove(path: String) throws -> Bool {
        do throws(LibraryWriteError) {
            return try LibraryFileWriter.remove(url: url(path))
        } catch {
            throw FileAccessError.Io(detail: error.description)
        }
    }

    func startDownload(path: String) throws {}
}

do {
    let base = FileManager.default.temporaryDirectory
        .appendingPathComponent("amiscara-annotate-ffi-smoke-markups-\(ProcessInfo.processInfo.processIdentifier)")
    try? FileManager.default.removeItem(at: base)
    defer { try? FileManager.default.removeItem(at: base) }
    let root = base.appendingPathComponent("Bibliothek")
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    let pdf = root.appendingPathComponent("Skript.pdf")
    try textPDF("Die Varianz misst die Streuung der Werte um den Mittelwert").write(to: pdf)
    let files = DiskFiles(root: root)
    let session = try AnnotateSession(pdfiumLibrary: pdfiumLibrary)
    let annotator = try AnnotateAnnotator(dataFolder: base.appendingPathComponent("daten").path)
    guard FileManager.default.fileExists(atPath: annotator.deviceFile()) else { fail("keine Gerätekennung") }
    let colors = [ColorMeaning(color: "#FFD60A", meaning: "Wichtig"), ColorMeaning(color: "#BF5AF2", meaning: nil)]
    let cache = base.appendingPathComponent("state").path
    // Ohne Begleitordner nichts, mit `create` entsteht er samt Farben.
    guard try annotator.openLibrary(files: files, cacheDir: cache, create: false, colors: colors) == nil else {
        fail("Bibliothek ohne Begleitordner geöffnet")
    }
    guard let library = try annotator.openLibrary(files: files, cacheDir: cache, create: true, colors: colors)
    else { fail("Bibliothek nicht angelegt") }
    // Exklusiv angelegt (#157): genau eine Zeile in library.json, auch nach erneutem Öffnen.
    _ = try annotator.openLibrary(files: files, cacheDir: cache + "-2", create: true, colors: colors)
    let kennung = try String(
        contentsOf: root.appendingPathComponent("Amiscara Annotate/library.json"), encoding: .utf8)
    guard kennung.split(separator: "\n").count == 1, kennung.hasSuffix("\n") else {
        fail("library.json: \(kennung)")
    }
    guard try library.colors() == colors else { fail("Farben \(try library.colors())") }
    let handle = try library.identify(session: session, path: "Skript.pdf")
    guard handle.status() == .unknown else { fail("Zustand \(handle.status())") }
    let document = try session.open(path: pdf.path, password: nil)
    // Ziehen über „Varianz“: Anfang und Ende aus Punkten der Seite.
    let word = try document.textRects(page: 0, start: 4, count: 7)
    guard let box = word.first else { fail("kein Wort") }
    let middle = (box.top + box.bottom) / 2
    guard let start = try document.textPosition(page: 0, x: box.left + 0.5, y: middle, tolerance: 0),
          let end = try document.textPosition(page: 0, x: box.right - 0.5, y: middle, tolerance: 0)
    else { fail("keine Stelle im Text") }
    guard try document.selectionText(page: 0, start: start, end: end) == "Varianz" else {
        fail("Auswahl \(try document.selectionText(page: 0, start: start, end: end))")
    }
    // Zeilen und Wortgrenzen für VoiceOver und Tastatur (#51): dieselbe Stelle in ihrer Zeile.
    let lines = try document.pageLines(page: 0)
    guard let line = lines.first(where: { $0.start <= start && end <= $0.end }),
          line.text.unicodeScalars.count == Int(line.end - line.start), line.edges.count == 2 * Int(line.end - line.start),
          String(String.UnicodeScalarView(line.text.unicodeScalars.dropFirst(Int(start - line.start)).prefix(7))) == "Varianz",
          try document.wordBoundary(page: 0, index: start, forward: true) >= end
    else { fail("Zeilen \(lines.first.map { $0.text } ?? "keine")") }

    var times: [Double] = []
    for index in 0..<50 {
        let begin = DispatchTime.now().uptimeNanoseconds
        let created = try library.create(
            handle: handle, document: document, page: 0, start: start, end: end,
            kind: index % 2 == 0 ? .highlight : .underline, color: "#FFD60A")
        times.append(Double(DispatchTime.now().uptimeNanoseconds - begin) / 1_000_000)
        guard created.markup.quote == "Varianz" else { fail("Zitat \(created.markup.quote)") }
    }
    guard case .document = handle.status() else { fail("kein Dokument nach der ersten Markierung") }
    let shown = try library.markups(handle: handle, document: document)
    guard shown.count == 50 else { fail("\(shown.count) Markierungen statt 50") }
    // Abgleich: nichts Neues, nichts ausgelagert, und nur der Ordner der Logs wird
    // aufgelistet, nie die ganze Bibliothek (#35).
    let listsBefore = files.lists
    let refreshed = try library.refresh()
    guard refreshed == MarkupRefresh(changed: 0, evicted: 0, waiting: 0, quarantined: 0) else {
        fail("Abgleich \(refreshed)")
    }
    guard files.lists == listsBefore else { fail("Abgleich listet die ganze Bibliothek auf") }

    // Eigene Konfliktkopie (#186): Ihre Zeilen stehen alle im Log, der Abgleich löscht sie
    // über UniFFI und LibraryFileWriter.remove, ohne neue Datei.
    let ownFolder = root.appendingPathComponent("Amiscara Annotate/log/\(annotator.deviceId())")
    guard let month = try FileManager.default.contentsOfDirectory(atPath: ownFolder.path)
        .first(where: { $0.hasSuffix(".jsonl") })
    else { fail("kein eigenes Log") }
    let conflictCopy = ownFolder.appendingPathComponent("Kopie (Konflikt).jsonl")
    try FileManager.default.copyItem(at: ownFolder.appendingPathComponent(month), to: conflictCopy)
    _ = try library.refresh()
    guard !FileManager.default.fileExists(atPath: conflictCopy.path),
        try FileManager.default.contentsOfDirectory(atPath: ownFolder.path) == [month]
    else { fail("Konfliktkopie nicht übernommen: \(try FileManager.default.contentsOfDirectory(atPath: ownFolder.path))") }

    // Sync-Prüfung (#36): Der Geräteeintrag steht über LibraryFileWriter.replace da, ein
    // anderes Gerät seit zehn Tagen still gibt einen Hinweis und lässt sich entfernen.
    let ownID = annotator.deviceId()
    let entry = try String(
        contentsOf: root.appendingPathComponent("Amiscara Annotate/devices/\(ownID).json"), encoding: .utf8)
    guard entry.hasPrefix("{\"v\":1,\"platform\":\"macos\""), entry.hasSuffix("\n") else { fail("Eintrag \(entry)") }
    let tenDaysAgo = Date(timeIntervalSinceNow: -10 * 86_400)
    let day = tenDaysAgo.formatted(Date.ISO8601FormatStyle(timeZone: .gmt).year().month().day())
    let other = "01937b00-0000-7000-8000-0000000000aa"
    try LibraryFileWriter.replace(
        url: root.appendingPathComponent("Amiscara Annotate/devices/\(other).json"),
        data: Data("{\"v\":1,\"platform\":\"ios\",\"format\":1,\"active\":\"\(day)\"}\n".utf8))
    let status = try library.syncStatus()
    guard status.devices.first?.isThisDevice == true, status.devices.first?.device == ownID,
        status.devices.first?.entry == .ok,
        let silent = status.devices.first(where: { $0.device == other }), silent.silent,
        silent.inactiveDays == 10, silent.platform == "ios", status.quarantine.isEmpty
    else { fail("Sync-Stand \(status)") }
    do {
        try library.removeDevice(device: ownID)
        fail("eigenes Gerät entfernt")
    } catch MarkupError.Failed {}
    try library.removeDevice(device: other)
    guard try library.syncStatus().devices.map(\.device) == [ownID] else { fail("Gerät nicht entfernt") }
    guard annotator.errorLog().hasSuffix("/daten/errors.jsonl") else { fail("Fehlerprotokoll \(annotator.errorLog())") }
    let first = shown[0]
    _ = try library.setNote(id: first.id, text: "Gilt **nur** hier", dropped: [])
    guard try library.markups(handle: handle, document: document).first(where: { $0.id == first.id })?.note
        == "Gilt **nur** hier"
    else { fail("Notiz fehlt") }
    _ = try library.delete(id: first.id)
    guard try library.markups(handle: handle, document: document).count == 49 else { fail("Löschen wirkt nicht") }

    // Form anlegen, verschieben, lesen; Textfeld ohne Text wird abgelehnt.
    let rect = MarkupGeometry.rect(left: 20, top: 10, right: 92, bottom: 58)
    let shape = try library.createShape(
        handle: handle, document: document, page: 0, kind: .rect, geometry: rect, color: "#FF453A", text: nil,
        width: nil)
    guard shape.markup.geometry == rect, shape.markup.lineWidth == 2 else { fail("Form \(shape.markup)") }
    let moved = MarkupGeometry.rect(left: 30, top: 20, right: 102, bottom: 68)
    _ = try library.setGeometry(id: shape.markup.id, document: document, geometry: moved)
    guard try library.markups(handle: handle, document: document).first(where: { $0.id == shape.markup.id })?
        .geometry == moved
    else { fail("Form nicht verschoben") }
    do {
        _ = try library.createShape(
            handle: handle, document: document, page: 0, kind: .textbox, geometry: rect, color: "#FF453A", text: "",
            width: nil)
        fail("leeres Textfeld angelegt")
    } catch MarkupError.Failed {}

    // Freihand anlegen, lesen, verschieben, Stiftart wechseln.
    let points = (0..<5).map { index in
        MarkupInkPoint(
            x: 40 + Float(index) * 2, y: 30, pressure: 0.5, timeMs: Double(index) * 8,
            azimuth: 0.4, altitude: 1.1)
    }
    let ink = try library.createInk(
        handle: handle, document: document, page: 0, tool: .fountain, color: "#0A84FF",
        strokes: [MarkupInkStroke(points: points, width: 3, height: 3)])
    guard ink.markup.kind == .ink, ink.markup.inkTool == .fountain,
          ink.markup.ink?.first?.points.count == 5
    else { fail("Freihand \(ink.markup)") }
    let shifted = try library.moveInk(id: ink.markup.id, document: document, dx: 10, dy: 5)
    _ = try library.setInkTool(id: ink.markup.id, tool: .marker)
    // Rückgängig und wieder vor: ein Schritt als neue Zeile im Log.
    guard let back = shifted.undo else { fail("Verschieben ohne Rückgängig") }
    let undone = try library.applyUndo(step: back)
    guard !undone.outdated, let redo = undone.redo,
        try library.markups(handle: handle, document: document).first(where: { $0.id == ink.markup.id })?
            .ink?.first?.points.first?.x == 40
    else { fail("Rückgängig wirkt nicht") }
    _ = try library.applyUndo(step: redo)
    guard let inkAfter = try library.markups(handle: handle, document: document)
        .first(where: { $0.id == ink.markup.id }),
        inkAfter.ink?.first?.points.first?.x == 50, inkAfter.inkTool == .marker,
        abs(inkAfter.opacity - 0.4) < 0.001
    else { fail("Freihand nicht verschoben oder Stiftart nicht gewechselt") }
    do {
        _ = try library.createInk(
            handle: handle, document: document, page: 0, tool: .pen, color: "#0A84FF", strokes: [])
        fail("leere Freihand angelegt")
    } catch MarkupError.Failed {}

    // Tags mit Rückgängig, ein Lesezeichen, die Liste mit Filter.
    guard normalizeTag(input: " #Klausur", known: ["klausur"]) == "klausur" else { fail("Tag nicht normalisiert") }
    let tagged = try library.addTag(id: shape.markup.id, tag: "klausur")
    guard try library.markups(handle: handle, document: document).first(where: { $0.id == shape.markup.id })?
        .tags == ["klausur"], let untag = tagged.undo
    else { fail("Tag fehlt") }
    let untagged = try library.applyUndo(step: untag)
    guard !untagged.outdated,
        try library.markups(handle: handle, document: document).first(where: { $0.id == shape.markup.id })?
            .tags == []
    else { fail("Tag nicht zurückgenommen") }
    let bookmark = try library.createBookmark(handle: handle, page: 0, name: "Seite 1")
    _ = try library.renameBookmark(id: bookmark.bookmark.id, name: "Anfang")
    guard try library.bookmarks(handle: handle).map(\.name) == ["Anfang"] else { fail("Lesezeichen fehlt") }
    let items = try library.markups(handle: handle, document: document).map { markup in
        MarkupListItem(
            id: markup.id, kind: markupListKind(kind: markup.kind), color: markup.color, tags: markup.tags,
            author: markupListAuthor(own: markup.own, name: markup.author))
    } + [MarkupListItem(id: bookmark.bookmark.id, kind: .bookmark, color: nil, tags: [], author: .own)]
    let listed = try filterMarkupList(
        items: items, filter: MarkupListFilter(kinds: [.shape, .bookmark], colors: [], tags: [], authors: []),
        palette: ["#FFD60A"])
    guard listed.visible == [shape.markup.id, bookmark.bookmark.id],
        listed.colors.first?.value == "#FFD60A", listed.colors.first?.count == 49
    else { fail("Liste \(listed)") }

    // Einbetten (#48): Einbett-Gerät, Anzahl je Art, Prüfung der Datei und eine Kopie.
    guard try library.embedDevice().thisDevice else { fail("Anleger ist nicht Einbett-Gerät") }
    let summary = try library.embedSummary(handle: handle, document: document)
    guard summary.markups > 0, summary.drawings > 0 else { fail("Einbetten: \(summary)") }
    let check = try library.embedCheck(handle: handle, source: pdf.path)
    guard check.writable, !check.signed, !check.undoable else { fail("Prüfung \(check)") }
    let copy = base.appendingPathComponent("Skript (annotiert).pdf")
    let embedded = try library.embedCopy(
        handle: handle, document: document, source: pdf.path, target: copy.path, allowSigned: false)
    guard embedded.written > 0, FileManager.default.fileExists(atPath: copy.path) else {
        fail("Kopie \(embedded)")
    }
    // Beim Schließen einbetten (#49): Standard aus, ein, wieder aus.
    guard try !library.autoEmbed(), library.autoEmbedOriginal(handle: handle, document: document) == .off else {
        fail("Automatisch einbetten ist nicht aus")
    }
    _ = try library.setAutoEmbed(on: true)
    guard try library.autoEmbed() else { fail("Automatisch einbetten ging nicht ein") }
    _ = try library.setAutoEmbed(on: false)
    guard try !library.autoEmbed() else { fail("Automatisch einbetten ging nicht aus") }

    // Links aus dem Export (#45): lesen, Bibliothek und Pfad des Dokuments.
    guard case .document(let docID) = handle.status(), let libID = library.libraryUuid() else {
        fail("Kennung von Bibliothek oder Dokument fehlt")
    }
    let link = try parseOpenLink(text: "amiscara-annotate://open?lib=\(libID.uppercased())&doc=\(docID)&page=2")
    guard link.lib == libID, docID.hasSuffix(link.doc), link.page == 2, link.annot == nil else { fail("Link \(link)") }
    guard try library.documentPath(doc: link.doc) == "Skript.pdf", try library.documentPath(doc: libID) == nil else {
        fail("Pfad des Dokuments")
    }
    do {
        _ = try parseOpenLink(text: "amiscara-annotate://open?page=1")
        fail("Link ohne Dokument angenommen")
    } catch LinkFailure.MissingDocument {}
    // Export (#42, #44): Quelle, Standardvorlage, JSON, Fehler mit Zeile, eigene Vorlagen.
    let source = try library.markdownSource(
        handle: handle, document: document, file: "Skript.pdf", today: "2026-12-07", now: "2026-12-07T10:41:00Z")
    let markdown = try source.render(template: standardTemplate())
    guard source.count() > 0, markdown.hasPrefix("---\ntitle: "), markdown.contains("amiscara-annotate://open?"),
        source.fileName().hasSuffix(".md")
    else { fail("Markdown \(markdown)") }
    guard let json = source.json(), json.hasPrefix("{"), json.contains("\"AnnotationCollection\""),
        !source.quotesWithheld()
    else { fail("JSON \(source.json() ?? "fehlt")") }
    do {
        try checkTemplate(template: "a\n{{titel}}")
        fail("Vorlage mit Fehler angenommen")
    } catch TemplateFailure.Template(let line, let problem, let name) {
        guard line == 2, problem == .unknownName, name == "titel" else { fail("Fehler \(line) \(problem) \(name)") }
    }
    let templateFolder = FileManager.default.temporaryDirectory.appending(path: "ffi-smoke-templates-\(UUID())")
    defer { try? FileManager.default.removeItem(at: templateFolder) }
    let templates = AnnotateExportTemplates(dataFolder: templateFolder.path)
    try templates.save(name: "Zettel", text: "# {{title}}")
    guard try templates.list() == ["Zettel"], try templates.text(name: "Zettel") == "# {{title}}" else {
        fail("Vorlagen \(try templates.list())")
    }
    try templates.delete(name: "Zettel")

    let sorted = times.sorted()
    let median = (sorted[24] + sorted[25]) / 2
    let maximum = sorted.last ?? 0
    FileHandle.standardError.write(
        Data(String(format: "Markierung bis Eintrag im Log: Median %.1f ms, Maximum %.1f ms (50 Markierungen)\n", median, maximum).utf8))
    if median >= 50 { fail(String(format: "Median %.1f ms, erlaubt unter 50 ms", median)) }
} catch {
    fail("Markierungen: \(error)")
}

// Werkzeuge in settings.toml: Breite und Favoriten bleiben über einen neuen Store.
do {
    let folder = FileManager.default.temporaryDirectory.appending(path: "amiscara-ffi-tools-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: folder) }
    let tools = AnnotateToolStore(dataFolder: folder.path)
    guard tools.settings().favorites.count == 2 else { fail("Favoriten ab Werk \(tools.settings())") }
    try tools.setWidth(tool: .pen, width: .thick)
    try tools.setFavorites(favorites: [ToolFavorite(tool: .rect, color: "#0A84FF", width: .thin)])
    let again = AnnotateToolStore(dataFolder: folder.path).settings()
    guard again.widths.contains(ToolWidthEntry(tool: .pen, width: .thick)),
        again.favorites == [ToolFavorite(tool: .rect, color: "#0A84FF", width: .thin)]
    else { fail("Werkzeuge nicht gespeichert: \(again)") }
    // Autorname und Erscheinungsbild teilen sich die Datei mit den Werkzeugen.
    let settings = AnnotateSettings(dataFolder: folder.path)
    guard settings.author() == nil, settings.pageTheme() == nil else { fail("Einstellungen nicht leer") }
    try settings.setAuthor(name: " Frank ")
    try settings.setPageTheme(theme: "sepia")
    try tools.setWidth(tool: .line, width: .thin)
    guard settings.author() == "Frank", settings.pageTheme() == "sepia",
        AnnotateToolStore(dataFolder: folder.path).settings().widths.count == 2
    else { fail("Einstellungen nicht gespeichert") }
} catch {
    fail("Werkzeuge: \(error)")
}

print("annotate-ffi ok: \(version)")
