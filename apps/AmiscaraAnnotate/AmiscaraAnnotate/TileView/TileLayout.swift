// Aufteilung eines Dokuments in Seiten und Kacheln, ohne AppKit und UIKit,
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

/// Eine Kachel mit Pixelausschnitt und Rahmen in Punkten, relativ zur Seite.
struct TileSpec: Hashable, Sendable {
    var key: TileKey
    var pixels: TilePixelRect
    var frame: CGRect
}

/// Seiten fortlaufend untereinander, so breit wie das Fenster, zentriert.
struct TileLayout: Equatable, Sendable {
    /// Rand um das Dokument und Abstand zwischen den Seiten in Punkten.
    static let margin: CGFloat = 16
    /// Kantenlänge einer Kachel in Pixeln, wie der Render-Worker des Kerns.
    static let tilePixels = 512
    /// Größte Render-Skala, die der Kern annimmt (MAX_SCALE in annotate-engine).
    static let maxRenderScale: CGFloat = 64

    let pageSizes: [CGSize]
    let width: CGFloat
    let displayScale: CGFloat
    /// Punkte auf dem Bildschirm je Punkt der Seite.
    let layoutScale: CGFloat
    /// Pixel je Punkt der Seite, auf Tausendstel gerundet und höchstens 64; 0 ohne
    /// Platz oder Seiten.
    let renderScale: CGFloat
    /// Rahmen jeder Seite im Dokument, Ursprung oben links.
    let pageFrames: [CGRect]
    let contentHeight: CGFloat

    init(pageSizes: [CGSize], width: CGFloat, displayScale: CGFloat) {
        self.pageSizes = pageSizes
        self.width = width
        self.displayScale = displayScale
        let margin = Self.margin
        let widest = pageSizes.map(\.width).max() ?? 0
        let available = width - 2 * margin
        let scale: CGFloat = widest > 0 && available > 0 ? available / widest : 0
        layoutScale = scale
        renderScale = min(Self.rounded(scale * displayScale), Self.maxRenderScale)

        var frames: [CGRect] = []
        frames.reserveCapacity(pageSizes.count)
        var y = margin
        for size in pageSizes {
            let pageWidth = size.width * scale
            let pageHeight = size.height * scale
            frames.append(CGRect(x: (width - pageWidth) / 2, y: y, width: pageWidth, height: pageHeight))
            y += pageHeight + margin
        }
        pageFrames = frames
        contentHeight = pageSizes.isEmpty ? 0 : y
    }

    /// Ob Kacheln aus `other` in diesem Layout passen: gleiche Render-Skala und, ist
    /// sie begrenzt, auch gleiche Layout-Skala (sonst ändern sich die Rahmen).
    func tilesMatch(_ other: TileLayout) -> Bool {
        renderScale == other.renderScale
            && (renderScale < Self.maxRenderScale || layoutScale == other.layoutScale)
    }

    /// Auf Tausendstel gerundet, damit kleine Rechenfehler keine neue Generation auslösen.
    static func rounded(_ scale: CGFloat) -> CGFloat {
        (scale * 1000).rounded() / 1000
    }

    /// Raster einer Seite von `pageSize` Punkten bei `renderScale` Pixeln je Punkt:
    /// Kacheln von 512 Pixeln, am rechten und unteren Rand kleiner. Der Rahmen in
    /// Punkten auf dem Bildschirm ist der Pixelausschnitt mal `layoutScale / renderScale`
    /// (ohne Begrenzung der Render-Skala also Pixel durch Bildschirmskala). Mit `area`
    /// (Punkte relativ zur Seite) nur die Zeilen und Spalten, die sie berühren können.
    static func tiles(
        page: Int, pageSize: CGSize, renderScale: CGFloat, layoutScale: CGFloat,
        within area: CGRect? = nil
    ) -> [TileSpec] {
        let width = (pageSize.width * renderScale).rounded()
        let height = (pageSize.height * renderScale).rounded()
        guard width.isFinite, height.isFinite, width >= 1, height >= 1, layoutScale > 0,
            renderScale > 0, width <= CGFloat(Int32.max), height <= CGFloat(Int32.max)
        else { return [] }
        let pixelWidth = Int(width)
        let pixelHeight = Int(height)
        let edge = tilePixels
        let columns = (pixelWidth + edge - 1) / edge
        let rows = (pixelHeight + edge - 1) / edge
        let pointsPerPixel = layoutScale / renderScale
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

    /// Kacheln, die für `visible` gebraucht werden: alles im sichtbaren Rechteck und eine
    /// halbe Höhe davor und danach, die nächsten zur Mitte zuerst.
    func wantedTiles(visible: CGRect) -> [TileSpec] {
        guard renderScale > 0, !visible.isEmpty else { return [] }
        let area = visible.insetBy(dx: 0, dy: -visible.height / 2)
        let center = CGPoint(x: visible.midX, y: visible.midY)
        var wanted: [(distance: CGFloat, spec: TileSpec)] = []
        for page in pages(in: area) {
            let origin = pageFrames[page].origin
            for spec in Self.tiles(
                page: page, pageSize: pageSizes[page], renderScale: renderScale,
                layoutScale: layoutScale, within: area.offsetBy(dx: -origin.x, dy: -origin.y))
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

    /// Seiten, deren Rahmen `area` schneidet, in Reihenfolge.
    func pages(in area: CGRect) -> [Int] {
        let first = firstPage(endingBelow: area.minY)
        var result: [Int] = []
        var page = first
        while page < pageFrames.count, pageFrames[page].minY < area.maxY {
            if pageFrames[page].intersects(area) { result.append(page) }
            page += 1
        }
        return result
    }

    /// Seite unter der Mitte von `visible`, sonst die nächste; nil ohne Seiten.
    func currentPage(visible: CGRect) -> Int? {
        guard !pageFrames.isEmpty else { return nil }
        let y = visible.midY
        var best = 0
        var bestDistance = CGFloat.greatestFiniteMagnitude
        let start = max(0, firstPage(endingBelow: y) - 1)
        for page in start..<min(pageFrames.count, start + 3) {
            let frame = pageFrames[page]
            if frame.minY <= y, y <= frame.maxY { return page }
            let distance = min(abs(frame.minY - y), abs(frame.maxY - y))
            if distance < bestDistance {
                bestDistance = distance
                best = page
            }
        }
        return best
    }

    /// Erste Seite, deren Unterkante unter `y` liegt (binäre Suche, die Seiten stehen
    /// nach y sortiert); `pageFrames.count`, wenn es keine gibt.
    private func firstPage(endingBelow y: CGFloat) -> Int {
        var low = 0
        var high = pageFrames.count
        while low < high {
            let mid = (low + high) / 2
            if pageFrames[mid].maxY <= y { low = mid + 1 } else { high = mid }
        }
        return low
    }
}
