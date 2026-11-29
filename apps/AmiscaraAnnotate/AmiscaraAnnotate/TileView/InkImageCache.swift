// Bilder der Striche der Freihand, je Annotation eins in der Skala der Kacheln (docs/app.md,
// Abschnitt „Freihand“). Ein fehlendes Bild entsteht außerhalb des Main Actors; bis dahin
// zeigt die Ebene ein älteres der Annotation oder ihren Weg.
import CoreGraphics

@MainActor
final class InkImageCache {
    /// Was ein Bild zeigt: Striche, Stiftart und Farbe.
    struct Content: Equatable, Sendable {
        let strokes: [InkStroke]
        let tool: InkTool
        let color: String
    }

    /// Wie ein Bild entsteht; in den Tests eine Attrappe.
    typealias Renderer = @Sendable (Content, CGFloat) -> InkImage?

    private struct Entry {
        let content: Content
        let image: InkImage
        /// Die angefragte Skala; das Bild selbst kann kleiner sein (`InkCodec.maximumPixels`).
        let scale: CGFloat
        var lastUse: Int
    }

    /// Höchstens so viel Speicher für Bilder von Annotationen, die keine Seite gerade zeigt.
    static let byteLimit = 64 << 20

    /// Bild fertig für die Annotation auf der Seite: die Seite zeichnet ihre Markierungen neu.
    var onReady: (_ page: Int) -> Void = { _ in }

    private let renderer: Renderer
    private var entries: [String: Entry] = [:]
    /// Zuletzt gespeicherte Bilder nach Inhalt, für eine Annotation, die ihre Kennung
    /// gewechselt hat (ein neuer Strich bekommt seine aus dem Kern).
    private var recent: [Entry] = []
    private var pending: Set<String> = []
    private var uses = 0

    init(renderer: @escaping Renderer = { content, scale in
        InkCodec.image(of: content.strokes, tool: content.tool, color: content.color, scale: scale)
    }) {
        self.renderer = renderer
    }

    /// Was das Bild der Freihand `markup` zeigt; nil ohne Freihand und für eine aus dem PDF:
    /// Sie ist eine Linie in der Breite und Deckkraft aus dem PDF und bleibt in der Ebene ein
    /// Weg (#205). Seit `width` die sichtbare Breite ist, malte PencilKit sie gleich breit
    /// (#212); der Weg bleibt, weil er die Deckkraft aus dem PDF einmal trägt.
    static func content(of markup: MarkupItem) -> Content? {
        guard let ink = markup.ink, !markup.fromPDF else { return nil }
        return Content(strokes: ink, tool: markup.inkTool ?? .pen, color: markup.color)
    }

    /// Das Bild der Freihand `markup` in `scale`. Fehlt es oder ist es in einer anderen
    /// Skala, entsteht es im Hintergrund (mit `now` sofort, für einen neuen Strich); bis dahin
    /// gibt es ein Bild in anderer Skala oder nil.
    func image(for markup: MarkupItem, scale: CGFloat, now: Bool = false) -> InkImage? {
        guard let content = Self.content(of: markup), scale > 0 else { return nil }
        uses += 1
        if var entry = entries[markup.id], entry.content == content {
            entry.lastUse = uses
            entries[markup.id] = entry
            if entry.scale == scale || pending.contains(markup.id) { return entry.image }
            render(markup, content: content, scale: scale, now: now)
            return entries[markup.id]?.image ?? entry.image
        }
        // Derselbe Strich unter neuer Kennung (ein Entwurf, den der Kern gerundet zurückgibt)
        // oder nur verschoben: dasselbe Bild an seiner Stelle.
        for match in recent.reversed() where match.scale == scale {
            guard let shift = Self.shift(from: match.content, to: content) else { continue }
            let image = InkImage(
                image: match.image.image, frame: match.image.frame.offsetBy(dx: shift.width, dy: shift.height),
                scale: match.image.scale)
            store(image, content: content, id: markup.id, scale: scale)
            return image
        }
        // Nur verschoben (Ziehen, gerundet vom Kern zurück): dasselbe Bild an der neuen Stelle.
        if let entry = entries[markup.id], entry.scale == scale, let shift = Self.shift(from: entry.content, to: content) {
            let image = InkImage(
                image: entry.image.image, frame: entry.image.frame.offsetBy(dx: shift.width, dy: shift.height),
                scale: entry.image.scale)
            store(image, content: content, id: markup.id, scale: scale)
            return image
        }
        render(markup, content: content, scale: scale, now: now)
        return entries[markup.id].flatMap { $0.content == content ? $0.image : nil }
    }

    /// Um wie viel `new` gegenüber `old` nur verschoben ist, bis 1/50 Punkt genau; nil, wenn
    /// sich mehr geändert hat.
    static func shift(from old: Content, to new: Content) -> CGSize? {
        guard old.tool == new.tool, old.color == new.color, old.strokes.count == new.strokes.count,
            let a = old.strokes.first?.points.first, let b = new.strokes.first?.points.first
        else { return nil }
        let dx = b.location.x - a.location.x
        let dy = b.location.y - a.location.y
        for (before, after) in zip(old.strokes, new.strokes) {
            guard before.points.count == after.points.count, abs(before.width - after.width) <= 0.02,
                abs(before.height - after.height) <= 0.02
            else { return nil }
            for (p, q) in zip(before.points, after.points) {
                guard abs(q.location.x - p.location.x - dx) <= 0.02, abs(q.location.y - p.location.y - dy) <= 0.02,
                    abs(q.pressure - p.pressure) <= 0.002, abs(q.azimuth - p.azimuth) <= 0.002,
                    abs(q.altitude - p.altitude) <= 0.002
                else { return nil }
            }
        }
        return CGSize(width: dx, height: dy)
    }

    private func render(_ markup: MarkupItem, content: Content, scale: CGFloat, now: Bool) {
        let id = markup.id
        let page = markup.page
        if now {
            if let image = renderer(content, scale) { store(image, content: content, id: id, scale: scale) }
            return
        }
        guard !pending.contains(id) else { return }
        pending.insert(id)
        let renderer = renderer
        Task {
            let image = await Task.detached(priority: .userInitiated) { renderer(content, scale) }.value
            self.pending.remove(id)
            guard let image else { return }
            self.store(image, content: content, id: id, scale: scale)
            self.onReady(page)
        }
    }

    private func store(_ image: InkImage, content: Content, id: String, scale: CGFloat) {
        uses += 1
        let entry = Entry(content: content, image: image, scale: scale, lastUse: uses)
        entries[id] = entry
        recent.append(entry)
        if recent.count > 8 { recent.removeFirst() }
    }

    /// Gibt Bilder frei, bis die übrigen unter `byteLimit` liegen; Bilder der Annotationen
    /// `shown` (auf Seiten mit Ebene) bleiben, die zuletzt gebrauchten zuletzt.
    func trim(keeping shown: Set<String>) {
        var total = entries.filter { !shown.contains($0.key) }.values.reduce(0) { $0 + $1.image.bytes }
        guard total > Self.byteLimit else { return }
        let oldest = entries.filter { !shown.contains($0.key) }.sorted { $0.value.lastUse < $1.value.lastUse }
        for (id, entry) in oldest where total > Self.byteLimit {
            entries[id] = nil
            total -= entry.image.bytes
        }
        recent.removeAll { entry in !entries.values.contains { $0.image.image === entry.image.image } }
    }

    /// Alles weg, etwa beim Wechsel des Dokuments.
    func removeAll() {
        entries = [:]
        recent = []
    }

    // MARK: Stand für Tests

    /// Kennungen mit Bild.
    var cachedIDs: Set<String> { Set(entries.keys) }
    /// Speicher aller Bilder in Byte.
    var totalBytes: Int { entries.values.reduce(0) { $0 + $1.image.bytes } }
    /// Ob gerade ein Bild entsteht.
    var isRendering: Bool { !pending.isEmpty }
}
