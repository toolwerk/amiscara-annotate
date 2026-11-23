// Aufteilung eines Dokuments in Zeilen, Seiten und Kacheln, ohne AppKit und UIKit,
// damit die Tests sie ohne App prüfen können (docs/app.md).
import CoreGraphics
import Foundation

/// Ausschnitt einer Seite in Pixeln der skalierten Seite.
struct TilePixelRect: Hashable, Sendable {
    var x: Int
    var y: Int
    var width: Int
    var height: Int
}

/// Eine Kachel: Seite, Spalte und Zeile im Raster der Seite.
struct TileKey: Hashable, Sendable {
    var page: Int
    var column: Int
    var row: Int
}

/// Eine Kachel mit Pixelausschnitt und Rahmen in PDF-Punkten, relativ zur Seite.
struct TileSpec: Hashable, Sendable {
    var key: TileKey
    var pixels: TilePixelRect
    var frame: CGRect
}

/// Zeilen untereinander (fortlaufend horizontal nebeneinander), in einer Zeile eine oder
/// zwei Seiten nebeneinander. Alle Koordinaten sind PDF-Punkte, den Zoom übernimmt die
/// Scroll-Ansicht.
struct TileLayout: Equatable, Sendable {
    /// Rand um das Dokument und Abstand zwischen Zeilen und Seiten in Punkten.
    static let margin: CGFloat = 16
    /// Kantenlänge einer Kachel in Pixeln, wie der Render-Worker des Kerns.
    static let tilePixels = 512
    /// Größte Render-Skala, die der Kern annimmt (MAX_SCALE in annotate-engine).
    static let maxRenderScale: CGFloat = 64
    /// Längere Kante einer Vorschau in Pixeln.
    static let previewPixels: CGFloat = 512

    let pageSizes: [CGSize]
    /// Richtung, in der die Zeilen aufeinander folgen.
    let axis: LayoutAxis
    /// Seiten je Zeile, Zeilen von oben nach unten bzw. von links nach rechts.
    let spreads: [[Int]]
    /// Rahmen jeder Seite des Layouts im Dokument, Ursprung oben links.
    let pageFrames: [Int: CGRect]
    /// Rahmen jeder Zeile (umschließt ihre Seiten), entlang der Achse sortiert.
    let rows: [CGRect]
    /// Größe des Dokuments samt Rand; leer ohne Zeilen.
    let contentSize: CGSize

    /// Seitenpaare einer Ansicht: fortlaufend und Einzelseite je Seite eine Zeile,
    /// Doppelseite mit Deckblatt `[0], [1, 2], …`, ohne `[0, 1], [2, 3], …`, eine
    /// übrige Seite steht allein.
    static func spreads(pageCount: Int, mode: ViewMode, coverAlone: Bool) -> [[Int]] {
        guard pageCount > 0 else { return [] }
        guard mode == .twoPages else { return (0..<pageCount).map { [$0] } }
        var result: [[Int]] = []
        var page = 0
        if coverAlone {
            result.append([0])
            page = 1
        }
        while page < pageCount {
            result.append(page + 1 < pageCount ? [page, page + 1] : [page])
            page += 2
        }
        return result
    }

    /// Ordnet `spreads` (Seitenindizes in `pageSizes`) entlang `axis` an: Seiten einer
    /// Zeile nebeneinander und vertikal zentriert. Vertikal stehen die Zeilen untereinander,
    /// jede zentriert in der Breite der breitesten Zeile plus Rand; horizontal von links
    /// nach rechts, jede zentriert in der Höhe der höchsten Zeile plus Rand.
    init(pageSizes: [CGSize], spreads: [[Int]], axis: LayoutAxis = .vertical) {
        self.pageSizes = pageSizes
        self.axis = axis
        let spreads = spreads.map { $0.filter { pageSizes.indices.contains($0) } }.filter { !$0.isEmpty }
        self.spreads = spreads
        let margin = Self.margin
        let rowSizes = spreads.map { row -> CGSize in
            let sizes = row.map { Self.usable(pageSizes[$0]) }
            let width = sizes.reduce(0) { $0 + $1.width } + CGFloat(max(0, sizes.count - 1)) * margin
            return CGSize(width: width, height: sizes.map(\.height).max() ?? 0)
        }
        let contentWidth = (rowSizes.map(\.width).max() ?? 0) + 2 * margin
        let contentHeight = (rowSizes.map(\.height).max() ?? 0) + 2 * margin
        var frames: [Int: CGRect] = [:]
        var rows: [CGRect] = []
        rows.reserveCapacity(spreads.count)
        // Fortschritt entlang der Achse: y vertikal, x horizontal.
        var along = margin
        for (row, size) in zip(spreads, rowSizes) {
            let origin =
                switch axis {
                case .vertical: CGPoint(x: (contentWidth - size.width) / 2, y: along)
                case .horizontal: CGPoint(x: along, y: (contentHeight - size.height) / 2)
                }
            rows.append(CGRect(origin: origin, size: size))
            var x = origin.x
            for page in row {
                let pageSize = Self.usable(pageSizes[page])
                frames[page] = CGRect(
                    x: x, y: origin.y + (size.height - pageSize.height) / 2,
                    width: pageSize.width, height: pageSize.height)
                x += pageSize.width + margin
            }
            along += (axis == .vertical ? size.height : size.width) + margin
        }
        pageFrames = frames
        self.rows = rows
        contentSize =
            spreads.isEmpty
            ? .zero
            : axis == .vertical
                ? CGSize(width: contentWidth, height: along) : CGSize(width: along, height: contentHeight)
    }

    /// Seitenmaß für das Layout: nicht endliche oder negative Werte zählen als 0.
    private static func usable(_ size: CGSize) -> CGSize {
        CGSize(
            width: size.width.isFinite ? max(0, size.width) : 0,
            height: size.height.isFinite ? max(0, size.height) : 0)
    }

    // MARK: Skalen

    /// Auf Tausendstel gerundet, damit kleine Rechenfehler keine neue Generation auslösen.
    static func rounded(_ scale: CGFloat) -> CGFloat {
        (scale * 1000).rounded() / 1000
    }

    /// Pixel je PDF-Punkt bei `zoom` und `displayScale`, auf Tausendstel gerundet und
    /// höchstens 64; 0 bei unbrauchbaren Werten.
    static func renderScale(zoom: CGFloat, displayScale: CGFloat) -> CGFloat {
        let scale = zoom * displayScale
        guard scale.isFinite, scale > 0 else { return 0 }
        return min(rounded(scale), maxRenderScale)
    }

    /// Skala einer Vorschau: die längere Kante hat höchstens `longEdge` Pixel (512,
    /// abgerundet auf Tausendstel, höchstens 64); 0 bei unbrauchbarem Maß.
    static func previewScale(pageSize: CGSize, longEdge: CGFloat = previewPixels) -> CGFloat {
        let longer = max(pageSize.width, pageSize.height)
        guard longer.isFinite, longer > 0, longEdge > 0 else { return 0 }
        return min((longEdge / longer * 1000).rounded(.down) / 1000, maxRenderScale)
    }

    /// Zoom, bei dem die breiteste Zeile samt Rand die Breite von `viewport` füllt.
    func fitWidthZoom(viewport: CGSize) -> CGFloat {
        let width = (rows.map(\.width).max() ?? 0) + 2 * Self.margin
        guard !rows.isEmpty, width > 0, viewport.width > 0 else { return 1 }
        return ViewSettings.clamp(viewport.width / width)
    }

    /// Zoom, bei dem jede Zeile des Layouts samt Rand ganz in `viewport` passt (breiteste
    /// und höchste Zeile); im Blättern enthält das Layout nur die aktuelle Zeile.
    func fitPageZoom(viewport: CGSize) -> CGFloat {
        guard !rows.isEmpty, viewport.width > 0, viewport.height > 0 else { return 1 }
        let width = (rows.map(\.width).max() ?? 0) + 2 * Self.margin
        let height = (rows.map(\.height).max() ?? 0) + 2 * Self.margin
        guard width > 0, height > 0 else { return 1 }
        return ViewSettings.clamp(min(viewport.width / width, viewport.height / height))
    }

    // MARK: Kacheln

    /// Raster einer Seite von `pageSize` Punkten bei `renderScale` Pixeln je Punkt:
    /// Kacheln von 512 Pixeln, am rechten und unteren Rand kleiner, Rahmen in Punkten
    /// der Seite (Pixel durch `renderScale`). Mit `area` (Punkte relativ zur Seite) nur
    /// die Zeilen und Spalten, die sie berühren können.
    static func tiles(
        page: Int, pageSize: CGSize, renderScale: CGFloat, within area: CGRect? = nil
    ) -> [TileSpec] {
        let width = (pageSize.width * renderScale).rounded()
        let height = (pageSize.height * renderScale).rounded()
        guard width.isFinite, height.isFinite, width >= 1, height >= 1, renderScale > 0,
            width <= CGFloat(Int32.max), height <= CGFloat(Int32.max)
        else { return [] }
        let pixelWidth = Int(width)
        let pixelHeight = Int(height)
        let edge = tilePixels
        let columns = (pixelWidth + edge - 1) / edge
        let rows = (pixelHeight + edge - 1) / edge
        let pointsPerPixel = 1 / renderScale
        var columnRange = 0..<columns
        var rowRange = 0..<rows
        if let area {
            guard let c = Self.range(area.minX, area.maxX, pointsPerPixel, columns),
                let r = Self.range(area.minY, area.maxY, pointsPerPixel, rows)
            else { return [] }
            columnRange = c
            rowRange = r
        }
        var result: [TileSpec] = []
        for row in rowRange {
            for column in columnRange {
                let x = column * edge
                let y = row * edge
                let pixels = TilePixelRect(
                    x: x, y: y, width: min(edge, pixelWidth - x), height: min(edge, pixelHeight - y))
                let frame = CGRect(
                    x: CGFloat(pixels.x) * pointsPerPixel, y: CGFloat(pixels.y) * pointsPerPixel,
                    width: CGFloat(pixels.width) * pointsPerPixel,
                    height: CGFloat(pixels.height) * pointsPerPixel)
                result.append(
                    TileSpec(key: TileKey(page: page, column: column, row: row), pixels: pixels, frame: frame))
            }
        }
        return result
    }

    /// Die ganze Seite in einem Bild bei `previewScale(pageSize:longEdge:)`; nil bei
    /// unbrauchbarem Maß. Die Miniaturen der Seitenleiste nehmen `longEdge` 256.
    static func preview(page: Int, pageSize: CGSize, longEdge: CGFloat = previewPixels)
        -> (spec: TileSpec, scale: CGFloat)?
    {
        let scale = previewScale(pageSize: pageSize, longEdge: longEdge)
        guard scale > 0 else { return nil }
        let width = (pageSize.width * scale).rounded()
        let height = (pageSize.height * scale).rounded()
        guard width >= 1, height >= 1 else { return nil }
        let spec = TileSpec(
            key: TileKey(page: page, column: -1, row: -1),
            pixels: TilePixelRect(x: 0, y: 0, width: Int(width), height: Int(height)),
            frame: CGRect(origin: .zero, size: pageSize))
        return (spec, scale)
    }

    /// Kachelindizes zwischen `low` und `high` (Punkte), begrenzt auf `0..<count`.
    private static func range(
        _ low: CGFloat, _ high: CGFloat, _ pointsPerPixel: CGFloat, _ count: Int
    ) -> Range<Int>? {
        let edge = CGFloat(tilePixels) * pointsPerPixel
        guard low.isFinite, high.isFinite, edge > 0, count > 0 else { return nil }
        let first = max(0, min(CGFloat(count), (low / edge).rounded(.down)))
        let last = max(0, min(CGFloat(count), (high / edge).rounded(.down) + 1))
        return first < last ? Int(first)..<Int(last) : nil
    }

    /// Kacheln bei `renderScale`, die für `visible` gebraucht werden: alles im sichtbaren
    /// Rechteck und eine halbe Höhe davor und danach (horizontal eine halbe Breite links
    /// und rechts), die nächsten zur Mitte zuerst.
    func wantedTiles(visible: CGRect, renderScale: CGFloat) -> [TileSpec] {
        guard renderScale > 0, !visible.isEmpty else { return [] }
        let area = ahead(of: visible, by: 0.5)
        let center = CGPoint(x: visible.midX, y: visible.midY)
        var wanted: [(distance: CGFloat, spec: TileSpec)] = []
        for page in pages(in: area) {
            guard let origin = pageFrames[page]?.origin else { continue }
            for spec in Self.tiles(
                page: page, pageSize: pageSizes[page], renderScale: renderScale,
                within: area.offsetBy(dx: -origin.x, dy: -origin.y))
            {
                let frame = spec.frame.offsetBy(dx: origin.x, dy: origin.y)
                guard frame.intersects(area) else { continue }
                let dx = frame.midX - center.x
                let dy = frame.midY - center.y
                wanted.append((dx * dx + dy * dy, spec))
            }
        }
        // Stabil bei gleichem Abstand: erst Seite, dann Zeile, dann Spalte.
        return wanted.sorted { a, b in
            if a.distance != b.distance { return a.distance < b.distance }
            let ka = a.spec.key, kb = b.spec.key
            return (ka.page, ka.row, ka.column) < (kb.page, kb.row, kb.column)
        }.map(\.spec)
    }

    // MARK: Seiten und Zeilen

    /// `visible` entlang der Achse um `fraction` seiner Länge davor und danach vergrößert.
    func ahead(of visible: CGRect, by fraction: CGFloat) -> CGRect {
        switch axis {
        case .vertical: visible.insetBy(dx: 0, dy: -visible.height * fraction)
        case .horizontal: visible.insetBy(dx: -visible.width * fraction, dy: 0)
        }
    }

    /// Koordinate von `point` entlang der Achse.
    private func along(_ point: CGPoint) -> CGFloat {
        axis == .vertical ? point.y : point.x
    }

    /// Vordere Kante von `rect` entlang der Achse (oben bzw. links).
    func leading(_ rect: CGRect) -> CGFloat {
        axis == .vertical ? rect.minY : rect.minX
    }

    /// Hintere Kante von `rect` entlang der Achse (unten bzw. rechts).
    func trailing(_ rect: CGRect) -> CGFloat {
        axis == .vertical ? rect.maxY : rect.maxX
    }

    /// Länge von `rect` entlang der Achse (Höhe bzw. Breite).
    func length(_ rect: CGRect) -> CGFloat {
        axis == .vertical ? rect.height : rect.width
    }

    /// Seiten, deren Rahmen `area` schneidet, in Reihenfolge.
    func pages(in area: CGRect) -> [Int] {
        var result: [Int] = []
        var row = firstRow(endingAfter: leading(area))
        while row < rows.count, leading(rows[row]) < trailing(area) {
            for page in spreads[row] where pageFrames[page]?.intersects(area) == true {
                result.append(page)
            }
            row += 1
        }
        return result
    }

    /// Zeile unter der Mitte von `visible` (entlang der Achse), sonst die nächste; nil
    /// ohne Zeilen. Horizontal am Anfang des Scrollbereichs die erste und am Ende die
    /// letzte Zeile: Bei mehreren Seiten im Fenster erreichte die Mitte sie sonst nie.
    func currentRow(visible: CGRect) -> Int? {
        guard !rows.isEmpty else { return nil }
        if axis == .horizontal {
            if visible.minX <= 0.5 { return 0 }
            if visible.maxX >= contentSize.width - 0.5 { return rows.count - 1 }
        }
        let middle = along(CGPoint(x: visible.midX, y: visible.midY))
        var best = 0
        var bestDistance = CGFloat.greatestFiniteMagnitude
        let start = max(0, firstRow(endingAfter: middle) - 1)
        for row in start..<min(rows.count, start + 3) {
            let low = leading(rows[row])
            let high = trailing(rows[row])
            if low <= middle, middle <= high { return row }
            let distance = min(abs(low - middle), abs(high - middle))
            if distance < bestDistance {
                bestDistance = distance
                best = row
            }
        }
        return best
    }

    /// Erste Seite der Zeile unter der Mitte von `visible`; nil ohne Seiten.
    func currentPage(visible: CGRect) -> Int? {
        currentRow(visible: visible).flatMap { spreads[$0].first }
    }

    /// Seite unter `point` (Punkte des Dokuments) und der Punkt relativ zu ihr, oben links
    /// 0; nil im Rand und zwischen den Seiten.
    func page(at point: CGPoint) -> (page: Int, point: CGPoint)? {
        guard point.x.isFinite, point.y.isFinite else { return nil }
        let coordinate = along(point)
        let row = firstRow(endingAfter: coordinate)
        guard row < rows.count, leading(rows[row]) <= coordinate else { return nil }
        for page in spreads[row] {
            guard let frame = pageFrames[page], frame.contains(point) else { continue }
            return (page, CGPoint(x: point.x - frame.minX, y: point.y - frame.minY))
        }
        return nil
    }

    /// Zeile, die `page` enthält; nil, wenn die Seite nicht im Layout steht.
    func row(of page: Int) -> Int? {
        spreads.firstIndex { $0.contains(page) }
    }

    /// Erste Seite der Zeile an `coordinate` entlang der Achse (y vertikal, x horizontal):
    /// die Zeile, in der sie liegt, in einem Abstand und an der hinteren Kante einer Zeile
    /// die nächste, hinter der letzten die letzte.
    func firstPage(along coordinate: CGFloat) -> Int? {
        guard !rows.isEmpty else { return nil }
        return spreads[min(firstRow(endingAfter: coordinate), rows.count - 1)].first
    }

    /// Erste Zeile, deren hintere Kante hinter `coordinate` liegt (binäre Suche, die
    /// Zeilen stehen entlang der Achse sortiert); `rows.count`, wenn es keine gibt.
    private func firstRow(endingAfter coordinate: CGFloat) -> Int {
        var low = 0
        var high = rows.count
        while low < high {
            let mid = (low + high) / 2
            if trailing(rows[mid]) <= coordinate { low = mid + 1 } else { high = mid }
        }
        return low
    }
}
