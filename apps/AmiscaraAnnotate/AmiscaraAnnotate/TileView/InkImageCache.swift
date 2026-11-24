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

    static func content(of markup: MarkupItem) -> Content? {
        guard let ink = markup.ink else { return nil }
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
            if entry.image.scale == scale || pending.contains(markup.id) { return entry.image }
            render(markup, content: content, scale: scale, now: now)
            return entries[markup.id]?.image ?? entry.image
        }
        if let match = recent.last(where: { $0.content == content && $0.image.scale == scale }) {
            store(match.image, content: content, id: markup.id)
            return match.image
        }
        render(markup, content: content, scale: scale, now: now)
        return entries[markup.id].flatMap { $0.content == content ? $0.image : nil }
    }

    private func render(_ markup: MarkupItem, content: Content, scale: CGFloat, now: Bool) {
        let id = markup.id
        let page = markup.page
        if now {
            if let image = renderer(content, scale) { store(image, content: content, id: id) }
            return
        }
        guard !pending.contains(id) else { return }
        pending.insert(id)
        let renderer = renderer
        Task {
            let image = await Task.detached(priority: .userInitiated) { renderer(content, scale) }.value
            self.pending.remove(id)
            guard let image else { return }
            self.store(image, content: content, id: id)
            self.onReady(page)
        }
    }

    private func store(_ image: InkImage, content: Content, id: String) {
        uses += 1
        let entry = Entry(content: content, image: image, lastUse: uses)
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
