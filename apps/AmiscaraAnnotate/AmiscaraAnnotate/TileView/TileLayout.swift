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

    let pageSizes: [CGSize]
    let width: CGFloat
    let displayScale: CGFloat
    /// Punkte auf dem Bildschirm je Punkt der Seite.
    let layoutScale: CGFloat
    /// Pixel je Punkt der Seite, auf Tausendstel gerundet; 0 ohne Platz oder Seiten.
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
        renderScale = Self.rounded(scale * displayScale)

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

    /// Auf Tausendstel gerundet, damit kleine Rechenfehler keine neue Generation auslösen.
    static func rounded(_ scale: CGFloat) -> CGFloat {
        (scale * 1000).rounded() / 1000
    }

    /// Raster einer Seite von `pageSize` Punkten bei `renderScale` Pixeln je Punkt:
    /// Kacheln von 512 Pixeln, am rechten und unteren Rand kleiner.
    static func tiles(
        page: Int, pageSize: CGSize, renderScale: CGFloat, displayScale: CGFloat
    ) -> [TileSpec] {
        let pixelWidth = Int((pageSize.width * renderScale).rounded())
        let pixelHeight = Int((pageSize.height * renderScale).rounded())
        guard pixelWidth > 0, pixelHeight > 0, displayScale > 0 else { return [] }
        let edge = tilePixels
        var result: [TileSpec] = []
        var row = 0
        for y in stride(from: 0, to: pixelHeight, by: edge) {
            var column = 0
            for x in stride(from: 0, to: pixelWidth, by: edge) {
                let pixels = TilePixelRect(
                    x: x, y: y, width: min(edge, pixelWidth - x), height: min(edge, pixelHeight - y))
                let frame = CGRect(
                    x: CGFloat(pixels.x) / displayScale, y: CGFloat(pixels.y) / displayScale,
                    width: CGFloat(pixels.width) / displayScale,
                    height: CGFloat(pixels.height) / displayScale)
                result.append(
                    TileSpec(key: TileKey(page: page, column: column, row: row), pixels: pixels, frame: frame))
                column += 1
            }
            row += 1
        }
        return result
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
                displayScale: displayScale)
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
