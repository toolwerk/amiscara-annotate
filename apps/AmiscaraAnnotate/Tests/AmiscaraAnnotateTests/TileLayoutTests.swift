import CoreGraphics
import XCTest

final class TileLayoutTests: XCTestCase {
    private let letter = CGSize(width: 612, height: 792)

    private func continuous(_ pages: [CGSize]) -> TileLayout {
        TileLayout(
            pageSizes: pages,
            spreads: TileLayout.spreads(pageCount: pages.count, mode: .continuous, coverAlone: true))
    }

    private func horizontal(_ pages: [CGSize]) -> TileLayout {
        TileLayout(
            pageSizes: pages,
            spreads: TileLayout.spreads(pageCount: pages.count, mode: .continuousHorizontal, coverAlone: true),
            axis: .horizontal)
    }

    // MARK: Kacheln

    /// 612 x 792 pt bei 2,8 Pixeln je Punkt: 1714 x 2218 Pixel, 4 x 5 Kacheln, Rahmen in Punkten.
    func testGridAtScale2_8() {
        let tiles = TileLayout.tiles(page: 3, pageSize: letter, renderScale: 2.8)
        XCTAssertEqual(tiles.count, 20)
        XCTAssertEqual(Set(tiles.map(\.key.column)), [0, 1, 2, 3])
        XCTAssertEqual(Set(tiles.map(\.key.row)), [0, 1, 2, 3, 4])
        XCTAssertTrue(tiles.allSatisfy { $0.key.page == 3 })

        let first = tiles.first { $0.key == TileKey(page: 3, column: 0, row: 0) }
        XCTAssertEqual(first?.pixels, TilePixelRect(x: 0, y: 0, width: 512, height: 512))
        XCTAssertEqual(first?.frame.width ?? 0, 512 / 2.8, accuracy: 1e-9)
        XCTAssertEqual(first?.frame.origin, .zero)

        let corner = tiles.first { $0.key == TileKey(page: 3, column: 3, row: 4) }
        XCTAssertEqual(corner?.pixels, TilePixelRect(x: 1536, y: 2048, width: 178, height: 170))
        XCTAssertEqual(corner?.frame.minX ?? 0, 1536 / 2.8, accuracy: 1e-9)
        XCTAssertEqual(corner?.frame.maxY ?? 0, 2218 / 2.8, accuracy: 1e-9)
    }

    /// Die Kacheln decken die Seite lückenlos und ohne Überlappung ab.
    func testTilesCoverPageWithoutGaps() {
        for scale in [0.5, 1.0, 2.8, 3.333, 7.1] as [CGFloat] {
            let tiles = TileLayout.tiles(page: 0, pageSize: letter, renderScale: scale)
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

    /// Mit Bereich nur die berührten Kacheln, ohne die ganze Seite aufzuzählen.
    func testTilesWithinArea() {
        let huge = CGSize(width: 14_400, height: 14_400)
        let tiles = TileLayout.tiles(
            page: 0, pageSize: huge, renderScale: 64, within: CGRect(x: 1000, y: 2000, width: 20, height: 20))
        XCTAssertFalse(tiles.isEmpty)
        XCTAssertLessThan(tiles.count, 30)
        XCTAssertTrue(
            TileLayout.tiles(
                page: 0, pageSize: huge, renderScale: 64, within: CGRect(x: -500, y: -500, width: 100, height: 100)
            ).isEmpty)
    }

    func testNoTilesForBrokenSizes() {
        for size in [
            CGSize(width: CGFloat.nan, height: 10), CGSize(width: CGFloat.infinity, height: 10),
            CGSize(width: -5, height: 10),
        ] {
            XCTAssertTrue(TileLayout.tiles(page: 0, pageSize: size, renderScale: 2).isEmpty)
        }
        XCTAssertTrue(TileLayout.tiles(page: 0, pageSize: letter, renderScale: 0).isEmpty)
    }

    // MARK: Skalen

    func testRenderScaleRoundsAndCaps() {
        XCTAssertEqual(TileLayout.renderScale(zoom: 1.4, displayScale: 2), 2.8)
        XCTAssertEqual(TileLayout.renderScale(zoom: 1.0000004, displayScale: 2), 2)
        XCTAssertEqual(TileLayout.renderScale(zoom: 8, displayScale: 9), TileLayout.maxRenderScale)
        XCTAssertEqual(TileLayout.renderScale(zoom: 0, displayScale: 2), 0)
        XCTAssertEqual(TileLayout.renderScale(zoom: .nan, displayScale: 2), 0)
    }

    /// Vorschauen haben an der längeren Kante höchstens 512 Pixel.
    func testPreviewIsAtMost512Pixels() {
        let sizes = [
            letter, CGSize(width: 842, height: 595), CGSize(width: 14_400, height: 200),
            CGSize(width: 300, height: 300), CGSize(width: 2, height: 3),
        ]
        for size in sizes {
            guard let preview = TileLayout.preview(page: 0, pageSize: size) else {
                XCTFail("keine Vorschau für \(size)")
                continue
            }
            XCTAssertLessThanOrEqual(max(preview.spec.pixels.width, preview.spec.pixels.height), 512)
            XCTAssertLessThanOrEqual(preview.scale, TileLayout.maxRenderScale)
            XCTAssertEqual(preview.spec.frame, CGRect(origin: .zero, size: size))
        }
        XCTAssertEqual(TileLayout.previewScale(pageSize: letter), 0.646)
        XCTAssertEqual(TileLayout.previewScale(pageSize: CGSize(width: 2, height: 3)), 64)
        XCTAssertNil(TileLayout.preview(page: 0, pageSize: .zero))
    }

    // MARK: Seitenpaare und Layout

    func testSpreadsWithAndWithoutCover() {
        XCTAssertEqual(
            TileLayout.spreads(pageCount: 5, mode: .twoPages, coverAlone: true), [[0], [1, 2], [3, 4]])
        XCTAssertEqual(
            TileLayout.spreads(pageCount: 6, mode: .twoPages, coverAlone: true), [[0], [1, 2], [3, 4], [5]])
        XCTAssertEqual(
            TileLayout.spreads(pageCount: 5, mode: .twoPages, coverAlone: false), [[0, 1], [2, 3], [4]])
        XCTAssertEqual(TileLayout.spreads(pageCount: 1, mode: .twoPages, coverAlone: true), [[0]])
        XCTAssertEqual(TileLayout.spreads(pageCount: 1, mode: .twoPages, coverAlone: false), [[0]])
        XCTAssertEqual(TileLayout.spreads(pageCount: 3, mode: .singlePage, coverAlone: true), [[0], [1], [2]])
        XCTAssertEqual(TileLayout.spreads(pageCount: 3, mode: .continuous, coverAlone: false), [[0], [1], [2]])
        XCTAssertEqual(
            TileLayout.spreads(pageCount: 3, mode: .continuousHorizontal, coverAlone: true), [[0], [1], [2]])
        XCTAssertEqual(TileLayout.spreads(pageCount: 0, mode: .twoPages, coverAlone: true), [])
    }

    /// Fortlaufend: Rand und Abstand 16, Koordinaten in PDF-Punkten.
    func testContinuousFrames() {
        let layout = continuous([letter, letter])
        XCTAssertEqual(layout.pageFrames[0], CGRect(x: 16, y: 16, width: 612, height: 792))
        XCTAssertEqual(layout.pageFrames[1], CGRect(x: 16, y: 16 + 808, width: 612, height: 792))
        XCTAssertEqual(layout.contentSize, CGSize(width: 644, height: 16 + 2 * 808))
        XCTAssertEqual(layout.rows.count, 2)
    }

    /// Schmalere Seiten stehen zentriert in der Breite der breitesten.
    func testNarrowPageIsCentered() {
        let layout = continuous([letter, CGSize(width: 306, height: 400)])
        XCTAssertEqual(layout.pageFrames[1]?.minX ?? 0, (644 - 306) / 2, accuracy: 1e-9)
    }

    /// Doppelseite: Seiten nebeneinander mit Abstand, vertikal zentriert, die Zeile zentriert.
    func testTwoPageRow() {
        let small = CGSize(width: 400, height: 500)
        let layout = TileLayout(pageSizes: [letter, letter, small], spreads: [[0], [1, 2]])
        let left = layout.pageFrames[1] ?? .zero
        let right = layout.pageFrames[2] ?? .zero
        XCTAssertEqual(layout.contentSize.width, 612 + 16 + 400 + 32)
        XCTAssertEqual(left.minX, 16)
        XCTAssertEqual(right.minX, left.maxX + 16)
        XCTAssertEqual(left.minY, 16 + 808)
        XCTAssertEqual(right.midY, left.midY, accuracy: 1e-9)
        // Das Deckblatt steht allein in der Mitte.
        XCTAssertEqual(layout.pageFrames[0]?.midX ?? 0, layout.contentSize.width / 2, accuracy: 1e-9)
        XCTAssertEqual(layout.row(of: 2), 1)
        XCTAssertNil(layout.row(of: 7))
    }

    /// Die Seite unter einem Punkt und der Punkt in ihr; Rand und Lücken treffen keine.
    func testPageAtPoint() {
        let small = CGSize(width: 400, height: 500)
        // Breite 1060: das Deckblatt ab x 224, darunter 1 ab (16, 824) und 2 ab (644, 970).
        let layout = TileLayout(pageSizes: [letter, letter, small], spreads: [[0], [1, 2]])
        let cover = layout.page(at: CGPoint(x: 234, y: 36))
        XCTAssertEqual(cover?.page, 0)
        XCTAssertEqual(cover?.point, CGPoint(x: 10, y: 20))
        let right = layout.page(at: CGPoint(x: 649, y: 977))
        XCTAssertEqual(right?.page, 2)
        XCTAssertEqual(right?.point, CGPoint(x: 5, y: 7))
        XCTAssertEqual(layout.page(at: CGPoint(x: 20, y: 830))?.page, 1)
        for outside in [
            CGPoint(x: 5, y: 5),  // Rand
            CGPoint(x: 636, y: 900),  // zwischen den Seiten
            CGPoint(x: 700, y: 900),  // über der niedrigeren Seite, in der Zeile
            CGPoint(x: 100, y: 5000),  // unter dem Dokument
            CGPoint(x: CGFloat.nan, y: 36),
        ] {
            XCTAssertNil(layout.page(at: outside), "\(outside)")
        }
    }

    /// Geblättert steht nur die aktuelle Zeile im Layout.
    func testPagedLayoutHasOneRow() {
        let layout = TileLayout(pageSizes: Array(repeating: letter, count: 9), spreads: [[3, 4]])
        XCTAssertEqual(Set(layout.pageFrames.keys), [3, 4])
        XCTAssertEqual(layout.pageFrames[3]?.origin, CGPoint(x: 16, y: 16))
        XCTAssertEqual(layout.contentSize, CGSize(width: 2 * 612 + 16 + 32, height: 792 + 32))
        XCTAssertEqual(layout.pages(in: CGRect(origin: .zero, size: layout.contentSize)), [3, 4])
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 0, width: 100, height: 100)), 3)
    }

    func testFitZooms() {
        let layout = continuous([letter, letter])
        XCTAssertEqual(layout.fitWidthZoom(viewport: CGSize(width: 1288, height: 500)), 2, accuracy: 1e-9)
        // Ganze Seite: die Höhe begrenzt (824 pt mit Rand).
        XCTAssertEqual(layout.fitPageZoom(viewport: CGSize(width: 2000, height: 412)), 0.5, accuracy: 1e-9)
        // Die Breite begrenzt.
        XCTAssertEqual(layout.fitPageZoom(viewport: CGSize(width: 322, height: 5000)), 0.5, accuracy: 1e-9)
        // Gemischte Zeilen: die breiteste und die höchste zählen, für jede Zeile gleich.
        let mixed = TileLayout(
            pageSizes: [CGSize(width: 792, height: 612), letter, letter], spreads: [[0], [1, 2]])
        XCTAssertEqual(
            mixed.fitPageZoom(viewport: CGSize(width: 1272, height: 10_000)), 1, accuracy: 1e-9)
        XCTAssertEqual(mixed.fitPageZoom(viewport: CGSize(width: 10_000, height: 412)), 0.5, accuracy: 1e-9)
        // In den Grenzen des Zooms.
        XCTAssertEqual(layout.fitWidthZoom(viewport: CGSize(width: 10, height: 10)), 0.1)
        XCTAssertEqual(layout.fitWidthZoom(viewport: CGSize(width: 99_999, height: 10)), 8)
        // Ohne Platz oder Zeile: 1.
        XCTAssertEqual(layout.fitWidthZoom(viewport: .zero), 1)
        XCTAssertEqual(continuous([]).fitPageZoom(viewport: CGSize(width: 500, height: 500)), 1)
    }

    // MARK: Ausschnitt

    /// Gewünscht ist das Sichtbare plus eine halbe Höhe oben und unten, die Mitte zuerst.
    func testWantedTilesWithLookaheadAndOrder() {
        let pages = Array(repeating: letter, count: 10)
        let layout = continuous(pages)
        // Seite i beginnt bei 16 + i * 808 und ist 792 hoch.
        let visible = CGRect(x: 0, y: 16 + 3 * 808, width: 644, height: 400)
        let wanted = layout.wantedTiles(visible: visible, renderScale: 1)
        let pagesWanted = Set(wanted.map(\.key.page))
        // Vorlauf 200 nach oben reicht in Seite 2, nach unten endet er vor Seite 4.
        XCTAssertEqual(pagesWanted, [2, 3])
        XCTAssertEqual(wanted.first?.key.page, 3)

        let center = CGPoint(x: visible.midX, y: visible.midY)
        let distances = wanted.map { spec -> CGFloat in
            let origin = layout.pageFrames[spec.key.page]?.origin ?? .zero
            let frame = spec.frame.offsetBy(dx: origin.x, dy: origin.y)
            return hypot(frame.midX - center.x, frame.midY - center.y)
        }
        XCTAssertEqual(distances, distances.sorted())

        let area = visible.insetBy(dx: 0, dy: -200)
        let all = (0..<pages.count).flatMap { page in
            TileLayout.tiles(page: page, pageSize: letter, renderScale: 1)
                .filter {
                    let origin = layout.pageFrames[page]?.origin ?? .zero
                    return $0.frame.offsetBy(dx: origin.x, dy: origin.y).intersects(area)
                }
        }
        XCTAssertEqual(Set(all), Set(wanted))
        // Höhere Skala: mehr, kleinere Kacheln für denselben Ausschnitt.
        XCTAssertGreaterThan(layout.wantedTiles(visible: visible, renderScale: 3).count, wanted.count)
    }

    func testCurrentPage() {
        let layout = continuous(Array(repeating: letter, count: 5))
        // Mitte in Seite 2.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 16 + 2 * 808, width: 644, height: 400)), 2)
        // Mitte im Abstand zwischen Seite 0 und 1, näher an Seite 1.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 820 - 50, width: 644, height: 100)), 1)
        // Über dem Dokument und darunter.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: -500, width: 644, height: 100)), 0)
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 99_999, width: 644, height: 100)), 4)
    }

    /// Doppelseite fortlaufend: die aktuelle Seite ist die erste der Zeile.
    func testCurrentPageOfSpread() {
        let pages = Array(repeating: letter, count: 5)
        let layout = TileLayout(
            pageSizes: pages, spreads: TileLayout.spreads(pageCount: 5, mode: .twoPages, coverAlone: true))
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 16 + 808, width: 500, height: 400)), 1)
        XCTAssertEqual(layout.currentRow(visible: CGRect(x: 0, y: 16 + 2 * 808, width: 500, height: 400)), 2)
    }

    // MARK: Fortlaufend horizontal

    /// Seiten von links nach rechts mit Rand und Abstand 16, jede senkrecht zentriert in der
    /// Höhe der höchsten Seite plus Rand.
    func testHorizontalFrames() {
        let small = CGSize(width: 400, height: 500)
        let layout = horizontal([letter, small, letter])
        XCTAssertEqual(layout.axis, .horizontal)
        XCTAssertEqual(layout.pageFrames[0], CGRect(x: 16, y: 16, width: 612, height: 792))
        XCTAssertEqual(layout.pageFrames[1], CGRect(x: 644, y: 16 + (792 - 500) / 2, width: 400, height: 500))
        XCTAssertEqual(layout.pageFrames[2], CGRect(x: 1060, y: 16, width: 612, height: 792))
        XCTAssertEqual(layout.rows.map(\.minX), [16, 644, 1060])
        XCTAssertEqual(layout.contentSize, CGSize(width: 1060 + 612 + 16, height: 792 + 32))
        XCTAssertEqual(horizontal([]).contentSize, .zero)
        // Vertikal bleibt der Standard.
        XCTAssertEqual(continuous([letter]).axis, .vertical)
    }

    /// Die aktuelle Seite folgt der Mitte in x, die Höhe des Ausschnitts zählt nicht.
    func testHorizontalCurrentPage() {
        let layout = horizontal(Array(repeating: letter, count: 5))
        // Seite i beginnt bei 16 + i * 628 und ist 612 breit.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 16 + 2 * 628, y: 5000, width: 400, height: 300)), 2)
        // Mitte im Abstand zwischen Seite 0 und 1 (628 bis 644), näher an Seite 1.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 640 - 50, y: 0, width: 100, height: 824)), 1)
        // Links vor dem Dokument und rechts dahinter.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: -500, y: 0, width: 100, height: 824)), 0)
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 99_999, y: 0, width: 100, height: 824)), 4)
    }

    /// Horizontal mit mehreren Seiten im Fenster: am Anfang des Scrollbereichs die erste,
    /// am Ende die letzte Seite, dazwischen die unter der Mitte. Vertikal bleibt es bei der
    /// Mitte.
    func testHorizontalCurrentPageAtEnds() {
        let layout = horizontal(Array(repeating: letter, count: 5))
        // Breite 16 + 5 * 628 = 3156; ein Fenster von 2000 zeigt mehr als drei Seiten.
        XCTAssertEqual(layout.contentSize.width, 3156)
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 0, y: 0, width: 2000, height: 824)), 0)
        // Zentriert kleiner als das Fenster (Ursprung links vor dem Dokument): die erste.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: -200, y: 0, width: 3556, height: 824)), 0)
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 1156, y: 0, width: 2000, height: 824)), 4)
        // Knapp vor dem Ende und nach dem Anfang zählt wieder die Mitte.
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 1100, y: 0, width: 2000, height: 824)), 3)
        XCTAssertEqual(layout.currentPage(visible: CGRect(x: 10, y: 0, width: 2000, height: 824)), 1)

        let vertical = continuous(Array(repeating: letter, count: 5))
        XCTAssertEqual(vertical.currentPage(visible: CGRect(x: 0, y: 0, width: 644, height: 2000)), 1)
        XCTAssertEqual(
            vertical.currentPage(visible: CGRect(x: 0, y: vertical.contentSize.height - 2000, width: 644, height: 2000)),
            3)
    }

    /// Seiten im Bereich, Seite unter einem Punkt und erste Seite an einer Kante in x.
    func testHorizontalPagesAndHits() {
        let small = CGSize(width: 400, height: 500)
        let layout = horizontal([letter, small, letter])
        XCTAssertEqual(layout.pages(in: CGRect(x: 650, y: 0, width: 400, height: 824)), [1])
        XCTAssertEqual(layout.pages(in: CGRect(x: 600, y: 0, width: 100, height: 824)), [0, 1])
        XCTAssertEqual(layout.pages(in: CGRect(x: 0, y: 0, width: 2000, height: 10)), [])

        let hit = layout.page(at: CGPoint(x: 650, y: 170))
        XCTAssertEqual(hit?.page, 1)
        XCTAssertEqual(hit?.point, CGPoint(x: 6, y: 8))
        XCTAssertEqual(layout.page(at: CGPoint(x: 20, y: 20))?.page, 0)
        for outside in [
            CGPoint(x: 630, y: 400),  // zwischen den Seiten
            CGPoint(x: 700, y: 100),  // über der niedrigeren Seite
            CGPoint(x: 5000, y: 20),  // rechts hinter dem Dokument
        ] {
            XCTAssertNil(layout.page(at: outside), "\(outside)")
        }

        XCTAssertEqual(layout.firstPage(along: 10), 0)
        XCTAssertEqual(layout.firstPage(along: 300), 0)
        // An der rechten Kante einer Seite und im Abstand danach die nächste.
        XCTAssertEqual(layout.firstPage(along: 628), 1)
        XCTAssertEqual(layout.firstPage(along: 636), 1)
        XCTAssertEqual(layout.firstPage(along: 99_999), 2)
    }

    /// Horizontal reicht der Vorlauf eine halbe Breite links und rechts, nicht in die Höhe.
    func testHorizontalWantedTiles() {
        let pages = Array(repeating: letter, count: 10)
        let layout = horizontal(pages)
        let visible = CGRect(x: 16 + 3 * 628, y: 16, width: 400, height: 300)
        let wanted = layout.wantedTiles(visible: visible, renderScale: 1)
        // Vorlauf 200 nach links reicht in Seite 2, nach rechts endet er vor Seite 4.
        XCTAssertEqual(Set(wanted.map(\.key.page)), [2, 3])
        XCTAssertEqual(wanted.first?.key.page, 3)

        let area = visible.insetBy(dx: -200, dy: 0)
        XCTAssertEqual(layout.ahead(of: visible, by: 0.5), area)
        let all = (0..<pages.count).flatMap { page in
            TileLayout.tiles(page: page, pageSize: letter, renderScale: 1)
                .filter {
                    let origin = layout.pageFrames[page]?.origin ?? .zero
                    return $0.frame.offsetBy(dx: origin.x, dy: origin.y).intersects(area)
                }
        }
        XCTAssertEqual(Set(all), Set(wanted))
        // Unter dem Ausschnitt liegende Kachelzeilen (ab y 16 + 512) fehlen.
        XCTAssertFalse(wanted.contains { $0.key.row > 0 })
    }

    /// Seitenbreite rechnet mit der breitesten Seite, nicht mit der Breite aller; ganze
    /// Seite mit der breitesten und höchsten.
    func testHorizontalFitZooms() {
        let layout = horizontal([letter, letter, letter])
        XCTAssertEqual(layout.fitWidthZoom(viewport: CGSize(width: 1288, height: 500)), 2, accuracy: 1e-9)
        XCTAssertEqual(layout.fitPageZoom(viewport: CGSize(width: 2000, height: 412)), 0.5, accuracy: 1e-9)
        XCTAssertEqual(layout.fitPageZoom(viewport: CGSize(width: 322, height: 5000)), 0.5, accuracy: 1e-9)
    }

    func testDocumentWithoutPages() {
        let layout = continuous([])
        XCTAssertEqual(layout.contentSize, .zero)
        XCTAssertTrue(layout.wantedTiles(visible: CGRect(x: 0, y: 0, width: 800, height: 600), renderScale: 2).isEmpty)
        XCTAssertNil(layout.currentPage(visible: CGRect(x: 0, y: 0, width: 800, height: 600)))
    }

    // MARK: Einstellungen

    func testZoomSteps() {
        XCTAssertEqual(ViewSettings.zoomIn(from: 1), 1.25)
        XCTAssertEqual(ViewSettings.zoomIn(from: 1.1), 1.25)
        XCTAssertEqual(ViewSettings.zoomIn(from: 8), 8)
        XCTAssertEqual(ViewSettings.zoomOut(from: 1), 0.75)
        XCTAssertEqual(ViewSettings.zoomOut(from: 1.1), 1)
        XCTAssertEqual(ViewSettings.zoomOut(from: 0.1), 0.1)
        XCTAssertEqual(ViewSettings.clamp(20), 8)
        XCTAssertEqual(ViewSettings.clamp(.nan), 1)
    }

    /// Neue Ansicht setzt den Zoom auf ihren Standard, das Deckblatt bleibt.
    func testModeChangeResetsZoom() {
        var settings = ViewSettings()
        XCTAssertEqual(settings.zoom, .fitWidth)
        XCTAssertTrue(settings.coverAlone)
        settings.zoom = .free(3)
        settings.coverAlone = false
        settings.setMode(.twoPages)
        XCTAssertEqual(settings.zoom, .fitPage)
        XCTAssertFalse(settings.coverAlone)
        settings.setMode(.continuous)
        XCTAssertEqual(settings.zoom, .fitWidth)
        // Fortlaufend horizontal: ganze Seite, damit nichts senkrecht zu scrollen ist.
        settings.setMode(.continuousHorizontal)
        XCTAssertEqual(settings.zoom, .fitPage)
        XCTAssertEqual(ViewSettings(mode: .continuousHorizontal).zoom, .fitPage)
    }

    /// Nur fortlaufend horizontal stehen die Zeilen nebeneinander; geblättert sind nur
    /// Einzel- und Doppelseite.
    func testModeAxisAndPaging() {
        XCTAssertEqual(ViewMode.continuous.axis, .vertical)
        XCTAssertEqual(ViewMode.continuousHorizontal.axis, .horizontal)
        XCTAssertEqual(ViewMode.singlePage.axis, .vertical)
        XCTAssertEqual(ViewMode.twoPages.axis, .vertical)
        XCTAssertFalse(ViewMode.continuous.isPaged)
        XCTAssertFalse(ViewMode.continuousHorizontal.isPaged)
        XCTAssertTrue(ViewMode.singlePage.isPaged)
        XCTAssertTrue(ViewMode.twoPages.isPaged)
        XCTAssertEqual(ViewMode(rawValue: "continuousHorizontal"), .continuousHorizontal)
    }
}
