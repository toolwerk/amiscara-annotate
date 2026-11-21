import CoreGraphics
import XCTest

final class TileLayoutTests: XCTestCase {
    private let letter = CGSize(width: 612, height: 792)

    /// 612 x 792 pt bei 2,8 Pixeln je Punkt: 1714 x 2218 Pixel, 4 x 5 Kacheln.
    func testGridAtScale2_8() {
        let tiles = TileLayout.tiles(page: 3, pageSize: letter, renderScale: 2.8, layoutScale: 1.4)
        XCTAssertEqual(tiles.count, 20)
        XCTAssertEqual(Set(tiles.map(\.key.column)), [0, 1, 2, 3])
        XCTAssertEqual(Set(tiles.map(\.key.row)), [0, 1, 2, 3, 4])
        XCTAssertTrue(tiles.allSatisfy { $0.key.page == 3 })

        let first = tiles.first { $0.key == TileKey(page: 3, column: 0, row: 0) }
        XCTAssertEqual(first?.pixels, TilePixelRect(x: 0, y: 0, width: 512, height: 512))
        XCTAssertEqual(first?.frame.width ?? 0, 256, accuracy: 1e-9)
        XCTAssertEqual(first?.frame.origin, .zero)

        let corner = tiles.first { $0.key == TileKey(page: 3, column: 3, row: 4) }
        XCTAssertEqual(corner?.pixels, TilePixelRect(x: 1536, y: 2048, width: 178, height: 170))
        XCTAssertEqual(corner?.frame.minX ?? 0, 768, accuracy: 1e-9)
        XCTAssertEqual(corner?.frame.minY ?? 0, 1024, accuracy: 1e-9)
        XCTAssertEqual(corner?.frame.width ?? 0, 89, accuracy: 1e-9)
        XCTAssertEqual(corner?.frame.height ?? 0, 85, accuracy: 1e-9)
    }

    /// Die Kacheln decken die Seite lückenlos und ohne Überlappung ab.
    func testTilesCoverPageWithoutGaps() {
        for scale in [0.5, 1.0, 2.8, 3.333, 7.1] as [CGFloat] {
            let tiles = TileLayout.tiles(page: 0, pageSize: letter, renderScale: scale, layoutScale: scale / 2)
            let width = Int((letter.width * scale).rounded())
            let height = Int((letter.height * scale).rounded())
            XCTAssertEqual(tiles.reduce(0) { $0 + $1.pixels.width * $1.pixels.height }, width * height)
            for tile in tiles {
                XCTAssertGreaterThan(tile.pixels.width, 0)
                XCTAssertLessThanOrEqual(tile.pixels.width, TileLayout.tilePixels)
                XCTAssertLessThanOrEqual(tile.pixels.x + tile.pixels.width, width)
                XCTAssertLessThanOrEqual(tile.pixels.y + tile.pixels.height, height)
            }
            // Fläche stimmt und keine Kachel ragt hinaus; doppelte Ursprünge schließt das Raster aus.
            XCTAssertEqual(Set(tiles.map { [$0.pixels.x, $0.pixels.y] }).count, tiles.count)
        }
    }

    /// Breite 888,8 bei Bildschirmskala 2: Layout-Skala 1,4, Render-Skala 2,8.
    func testLayoutScalesAndFrames() {
        let layout = TileLayout(pageSizes: [letter, letter], width: 888.8, displayScale: 2)
        XCTAssertEqual(layout.layoutScale, 1.4, accuracy: 1e-9)
        XCTAssertEqual(layout.renderScale, 2.8)
        XCTAssertEqual(layout.pageFrames[0].origin.y, 16)
        XCTAssertEqual(layout.pageFrames[0].minX, 16, accuracy: 1e-9)
        XCTAssertEqual(layout.pageFrames[1].minY, 16 + 792 * 1.4 + 16, accuracy: 1e-9)
        XCTAssertEqual(layout.contentHeight, 16 + 2 * (792 * 1.4 + 16), accuracy: 1e-9)
    }

    /// Schmalere Seiten stehen zentriert, die breiteste füllt die Breite.
    func testNarrowPageIsCentered() {
        let layout = TileLayout(
            pageSizes: [letter, CGSize(width: 306, height: 400)], width: 644, displayScale: 1)
        XCTAssertEqual(layout.layoutScale, 1, accuracy: 1e-9)
        XCTAssertEqual(layout.pageFrames[1].minX, (644 - 306) / 2, accuracy: 1e-9)
    }

    /// Gewünscht ist das Sichtbare plus eine halbe Höhe oben und unten, die Mitte zuerst.
    func testWantedTilesWithLookaheadAndOrder() {
        let pages = Array(repeating: letter, count: 10)
        let layout = TileLayout(pageSizes: pages, width: 644, displayScale: 1)
        // Seite i beginnt bei 16 + i * 808 und ist 792 hoch.
        let visible = CGRect(x: 0, y: 16 + 3 * 808, width: 644, height: 400)
        let wanted = layout.wantedTiles(visible: visible)
        let pagesWanted = Set(wanted.map(\.key.page))
        // Vorlauf 200 nach oben reicht in Seite 2, nach unten endet er vor Seite 4.
        XCTAssertEqual(pagesWanted, [2, 3])
        XCTAssertEqual(wanted.first?.key.page, 3)

        let center = CGPoint(x: visible.midX, y: visible.midY)
        let distances = wanted.map { spec -> CGFloat in
            let origin = layout.pageFrames[spec.key.page].origin
            let frame = spec.frame.offsetBy(dx: origin.x, dy: origin.y)
            return hypot(frame.midX - center.x, frame.midY - center.y)
        }
        XCTAssertEqual(distances, distances.sorted())

        let area = visible.insetBy(dx: 0, dy: -200)
        for spec in wanted {
            let origin = layout.pageFrames[spec.key.page].origin
            XCTAssertTrue(spec.frame.offsetBy(dx: origin.x, dy: origin.y).intersects(area))
        }
        // Keine Kachel außerhalb des Vorlaufs fehlt.
        let all = (0..<pages.count).flatMap { page in
            TileLayout.tiles(page: page, pageSize: letter, renderScale: 1, layoutScale: 1)
                .filter {
                    let origin = layout.pageFrames[page].origin
                    return $0.frame.offsetBy(dx: origin.x, dy: origin.y).intersects(area)
                }
        }
        XCTAssertEqual(Set(all), Set(wanted))
    }

    func testCurrentPage() {
        let layout = TileLayout(pageSizes: Array(repeating: letter, count: 5), width: 644, displayScale: 1)
        // Mitte in Seite 2.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 16 + 2 * 808, width: 644, height: 400)), 2)
        // Mitte im Abstand zwischen Seite 0 und 1, näher an Seite 1.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 820 - 50, width: 644, height: 100)), 1)
        // Über dem Dokument und darunter.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: -500, width: 644, height: 100)), 0)
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 99_999, width: 644, height: 100)), 4)
    }

    func testDocumentWithoutPages() {
        let layout = TileLayout(pageSizes: [], width: 800, displayScale: 2)
        XCTAssertEqual(layout.renderScale, 0)
        XCTAssertEqual(layout.contentHeight, 0)
        XCTAssertTrue(layout.wantedTiles(visible: CGRect(x: 0, y: 0, width: 800, height: 600)).isEmpty)
        XCTAssertNil(layout.currentPage(visible: CGRect(x: 0, y: 0, width: 800, height: 600)))
    }

    /// Die Render-Skala bleibt unter dem Limit des Kerns, die Kacheln füllen die Seite trotzdem.
    func testRenderScaleIsCapped() {
        let narrow = CGSize(width: 20, height: 30)
        let layout = TileLayout(pageSizes: [narrow], width: 3032, displayScale: 2)
        XCTAssertEqual(layout.renderScale, TileLayout.maxRenderScale)
        let tiles = TileLayout.tiles(
            page: 0, pageSize: narrow, renderScale: layout.renderScale, layoutScale: layout.layoutScale)
        let right = tiles.map(\.frame.maxX).max() ?? 0
        XCTAssertEqual(right, layout.pageFrames[0].width, accuracy: 1e-6)
    }

    /// Bei begrenzter Render-Skala passen Kacheln einer anderen Breite nicht mehr.
    func testCappedLayoutsDoNotMatchAcrossWidths() {
        let narrow = [CGSize(width: 20, height: 30)]
        let small = TileLayout(pageSizes: narrow, width: 1000, displayScale: 2)
        let large = TileLayout(pageSizes: narrow, width: 1400, displayScale: 2)
        XCTAssertEqual(small.renderScale, large.renderScale)
        XCTAssertFalse(large.tilesMatch(small))
        XCTAssertTrue(small.tilesMatch(small))
        let letter = [CGSize(width: 612, height: 792)]
        XCTAssertTrue(
            TileLayout(pageSizes: letter, width: 888.8, displayScale: 2)
                .tilesMatch(TileLayout(pageSizes: letter, width: 888.8001, displayScale: 2)))
    }

    /// Mit Bereich nur die berührten Kacheln, ohne die ganze Seite aufzuzählen.
    func testTilesWithinArea() {
        let huge = CGSize(width: 14_400, height: 14_400)
        let tiles = TileLayout.tiles(
            page: 0, pageSize: huge, renderScale: 64, layoutScale: 32,
            within: CGRect(x: 1000, y: 2000, width: 800, height: 600))
        XCTAssertFalse(tiles.isEmpty)
        XCTAssertLessThan(tiles.count, 30)
        XCTAssertTrue(
            TileLayout.tiles(
                page: 0, pageSize: huge, renderScale: 64, layoutScale: 32,
                within: CGRect(x: -500, y: -500, width: 100, height: 100)
            ).isEmpty)
    }

    func testNoTilesForBrokenSizes() {
        for size in [CGSize(width: CGFloat.nan, height: 10), CGSize(width: CGFloat.infinity, height: 10), CGSize(width: -5, height: 10)] {
            XCTAssertTrue(TileLayout.tiles(page: 0, pageSize: size, renderScale: 2, layoutScale: 1).isEmpty)
        }
    }

    func testNoTilesWithoutWidth() {
        let layout = TileLayout(pageSizes: [letter], width: 20, displayScale: 2)
        XCTAssertEqual(layout.renderScale, 0)
        XCTAssertTrue(layout.wantedTiles(visible: CGRect(x: 0, y: 0, width: 20, height: 600)).isEmpty)
    }
}
