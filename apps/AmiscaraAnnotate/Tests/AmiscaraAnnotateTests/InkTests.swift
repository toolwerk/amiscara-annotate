import CoreGraphics
import PencilKit
import QuartzCore
import XCTest

/// Synthetische Striche, wie PencilKit sie aufnimmt: wechselnde Größe der Spitze, Kraft und
/// Neigung. Der Azimut dreht die Spitze des Markers; wie stark, hängt an ihrer Form, die
/// Probe nimmt die quadratische, bei der er am meisten wirkt.
private enum Sample {
    static func pkStroke(_ tool: InkTool, color: String = "#1C1C1E") -> PKStroke {
        let base = tool.width
        let points = (0..<48).map { index -> PKStrokePoint in
            let t = CGFloat(index)
            let size = base * (0.5 + 0.5 * abs(sin(t / 7)))
            return PKStrokePoint(
                location: CGPoint(x: 20 + t * 3.7, y: 60 + 25 * sin(t / 6)), timeOffset: Double(index) * 0.008,
                size: CGSize(width: size, height: size), opacity: 1,
                force: 0.3 + t / 20, azimuth: 0.2 + t / 30, altitude: 0.5 + t / 100)
        }
        let path = PKStrokePath(controlPoints: points, creationDate: Date(timeIntervalSince1970: 0))
        return PKStroke(ink: PKInk(InkCodec.inkType(tool), color: InkCodec.inkColor(color)), path: path)
    }

    /// Wie der Kern den Strich speichert: Lage auf 1/100, Druck auf 1/1000 und Zeit auf ganze
    /// Millisekunden, Neigung auf 1/1000 rad nur mit `tilt`, Breite und Höhe auf 1/100, die
    /// Höhe nur, wo sie abweicht (docs/datenkonzept.md 5.3).
    static func stored(_ stroke: InkStroke, tilt: Bool) -> InkStroke {
        func round(_ value: CGFloat, _ step: CGFloat) -> CGFloat { (value / step).rounded() * step }
        let width = round(stroke.width, 0.01)
        let height = abs(stroke.height - stroke.width) > 0.01 ? round(stroke.height, 0.01) : width
        return InkStroke(
            points: stroke.points.map { point in
                InkPoint(
                    location: CGPoint(x: round(point.location.x, 0.01), y: round(point.location.y, 0.01)),
                    pressure: round(point.pressure, 0.001), time: point.time.rounded(),
                    azimuth: tilt ? round(point.azimuth, 0.001) : 0, altitude: tilt ? round(point.altitude, 0.001) : .pi / 2)
            }, width: width, height: height)
    }

    /// Pixel des Bilds von `drawing` im Rahmen 0, 0, 220 x 140 bei Skala 2.
    static func pixels(_ drawing: PKDrawing) -> [UInt8] {
        let rect = CGRect(x: 0, y: 0, width: 220, height: 140)
        let image = drawing.image(from: rect, scale: 2)
        var proposed = rect
        guard let cgImage = image.cgImage(forProposedRect: &proposed, context: nil, hints: nil) else { return [] }
        let width = 440
        let height = 280
        var data = [UInt8](repeating: 0, count: width * height * 4)
        data.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            context?.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        return data
    }

    /// Anteil der Pixel mit Tinte, deren Kanäle um mehr als 48 abweichen.
    static func difference(_ a: [UInt8], _ b: [UInt8]) -> Double {
        var inked = 0
        var differ = 0
        for index in stride(from: 0, to: min(a.count, b.count), by: 4) {
            guard a[index + 3] > 0 || b[index + 3] > 0 else { continue }
            inked += 1
            let largest = (0..<4).map { abs(Int(a[index + $0]) - Int(b[index + $0])) }.max() ?? 0
            if largest > 48 { differ += 1 }
        }
        return inked == 0 ? 0 : Double(differ) / Double(inked)
    }
}

final class InkCodecTests: XCTestCase {
    /// Hin- und Rückweg über das gespeicherte Format sieht gleich aus: höchstens 1 % der
    /// Pixel mit Tinte weichen ab, bei jeder Stiftart mit wechselnder Kraft, Größe und Neigung.
    /// Ohne Neigung sieht nur der Stift gleich aus: Marker und Füller speichern sie deshalb.
    func testStoredStrokesLookTheSameAndOnlyThePenNeedsNoTilt() {
        for tool in InkTool.choices {
            let original = Sample.pkStroke(tool)
            let encoded = InkCodec.stroke(from: original)
            XCTAssertEqual(encoded.points.count, 48)
            XCTAssertEqual(encoded.points.map(\.pressure).max(), 1)
            let before = Sample.pixels(PKDrawing(strokes: [original]))
            let stored = Sample.stored(encoded, tilt: true)
            let after = Sample.pixels(PKDrawing(strokes: [InkCodec.pkStroke(stored, tool: tool, color: "#1C1C1E")]))
            XCTAssertLessThanOrEqual(Sample.difference(before, after), 0.01, "\(tool) mit Neigung")

            let flat = Sample.stored(encoded, tilt: false)
            let withoutTilt = Sample.pixels(PKDrawing(strokes: [InkCodec.pkStroke(flat, tool: tool, color: "#1C1C1E")]))
            let difference = Sample.difference(before, withoutTilt)
            if tool.storesTilt {
                XCTAssertGreaterThan(difference, 0.01, "\(tool) braucht die Neigung")
            } else {
                XCTAssertLessThanOrEqual(difference, 0.01, "\(tool) braucht keine Neigung")
            }
        }
    }

    /// Kraft und Zeit ändern das Bild nicht; der Druck trägt die Breite je Punkt.
    func testForceAndTimeDoNotChangeTheImage() {
        let stroke = InkStroke(
            points: (0..<20).map {
                InkPoint(location: CGPoint(x: 20 + CGFloat($0) * 8, y: 70), pressure: 0.3 + CGFloat($0) / 30, time: Double($0) * 8)
            }, width: 3, height: 3)
        var later = stroke
        for index in later.points.indices { later.points[index].time *= 5 }
        let a = Sample.pixels(PKDrawing(strokes: [InkCodec.pkStroke(stroke, tool: .pen, color: "#000000")]))
        let b = Sample.pixels(PKDrawing(strokes: [InkCodec.pkStroke(later, tool: .pen, color: "#000000")]))
        XCTAssertEqual(Sample.difference(a, b), 0)
        var thinner = stroke
        for index in thinner.points.indices { thinner.points[index].pressure /= 2 }
        let c = Sample.pixels(PKDrawing(strokes: [InkCodec.pkStroke(thinner, tool: .pen, color: "#000000")]))
        XCTAssertGreaterThan(Sample.difference(a, c), 0.1)
    }

    /// Über 10.000 Punkte fällt jeder zweite innere weg; Anfang und Ende bleiben.
    func testLongStrokesAreThinnedOut() {
        let points = (0..<25_001).map { InkPoint(location: CGPoint(x: CGFloat($0), y: 0), pressure: 1, time: Double($0)) }
        let thinned = InkCodec.thinned(points)
        XCTAssertLessThanOrEqual(thinned.count, InkCodec.maximumPoints)
        XCTAssertGreaterThan(thinned.count, InkCodec.maximumPoints / 2)
        XCTAssertEqual(thinned.first, points.first)
        XCTAssertEqual(thinned.last, points.last)
        XCTAssertEqual(InkCodec.thinned(Array(points.prefix(100))).count, 100)
    }

    /// Das Bild hat die Pixel seines Rahmens und entsteht auch außerhalb des Main Actors.
    func testImageHasItsFrameAndRendersOffTheMainActor() async throws {
        let stroke = InkCodec.stroke(from: Sample.pkStroke(.pen))
        let rendered = await Task.detached { InkCodec.image(of: [stroke], tool: .pen, color: "#0A84FF", scale: 3) }.value
        let image = try XCTUnwrap(rendered)
        XCTAssertEqual(image.frame, image.frame.integral)
        XCTAssertTrue(image.frame.contains(stroke.pathBounds))
        XCTAssertEqual(CGFloat(image.image.width), image.frame.width * 3, accuracy: 1)
        XCTAssertEqual(image.scale, 3)
        // Ein sehr großes Bild wird weicher statt größer.
        let wide = InkStroke(
            points: [InkPoint(location: .zero, pressure: 1, time: 0), InkPoint(location: CGPoint(x: 2000, y: 2000), pressure: 1, time: 8)],
            width: 3, height: 3)
        let large = try XCTUnwrap(InkCodec.image(of: [wide], tool: .pen, color: "#000000", scale: 8))
        XCTAssertLessThanOrEqual(CGFloat(large.image.width * large.image.height), InkCodec.maximumPixels * 1.01)
        XCTAssertLessThan(large.scale, 8)
        XCTAssertNil(InkCodec.image(of: [], tool: .pen, color: "#000000", scale: 2))
    }

    /// Die erste Zeile des Bilds ist die obere Kante der Seite, wie bei den Kacheln: ein
    /// Strich oben quer und rechts hinunter hat oben mehr Tinte als unten.
    func testImageRowsStartAtTheTop() throws {
        let points = [CGPoint(x: 0, y: 0), CGPoint(x: 100, y: 0), CGPoint(x: 100, y: 100)].enumerated().map {
            InkPoint(location: $0.element, pressure: 1, time: Double($0.offset) * 50)
        }
        let image = try XCTUnwrap(
            InkCodec.image(of: [InkStroke(points: points, width: 4, height: 4)], tool: .pen, color: "#000000", scale: 1))
        let width = image.image.width
        let height = image.image.height
        var data = [UInt8](repeating: 0, count: width * height * 4)
        data.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            context?.draw(image.image, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        // Im Speicher des Kontexts steht die erste Zeile oben.
        func ink(row: Int) -> Int { (0..<width).filter { data[(row * width + $0) * 4 + 3] > 0 }.count }
        let top = (0..<height / 4).map(ink).reduce(0, +)
        let bottom = (height * 3 / 4..<height).map(ink).reduce(0, +)
        XCTAssertGreaterThan(top, bottom * 3)
    }
}

@MainActor
final class InkLayerTests: XCTestCase {
    private func ink(
        _ id: String, page: Int = 3, tool: InkTool = .pen, from start: CGPoint = CGPoint(x: 100, y: 100)
    ) -> MarkupItem {
        let stroke = InkStroke(
            points: (0..<4).map {
                InkPoint(location: CGPoint(x: start.x + CGFloat($0) * 10, y: start.y), pressure: 1, time: Double($0) * 8)
            }, width: 2, height: 2)
        return MarkupItem(
            id: id, type: .ink, color: "#1C1C1E", opacity: tool.opacity, page: page, corners: [], chars: 0..<0,
            quote: "", note: nil, time: nil, author: nil, own: true, ink: [stroke], inkTool: tool)
    }

    /// Treffer am Strich, ausgewählt auch im umgebenden Rechteck.
    func testHitsOfInk() {
        let item = ink("x")
        XCTAssertTrue(item.contains(CGPoint(x: 115, y: 101)))
        XCTAssertFalse(item.contains(CGPoint(x: 115, y: 102.5)))
        XCTAssertTrue(item.contains(CGPoint(x: 115, y: 102.5), tolerance: 2))
        XCTAssertEqual(item.inkBounds, CGRect(x: 99, y: 99, width: 32, height: 2))
        XCTAssertEqual(item.end, CGPoint(x: 131, y: 99))
    }

    /// Mit Bild zeigt die Ebene es in seinem Rahmen, ohne den Weg; ausgewählt mit Rahmen,
    /// ohne Anfasser.
    func testLayerShowsTheImageOrThePathAndASelectionWithoutHandles() throws {
        let item = ink("x")
        let size = CGSize(width: 612, height: 792)
        let path = try XCTUnwrap(MarkupLayer.layer(markups: [item], selection: [], size: size))
        let shape = try XCTUnwrap(path.sublayers?.first as? CAShapeLayer)
        XCTAssertEqual(shape.path?.boundingBoxOfPath, CGRect(x: 100, y: 100, width: 30, height: 0))
        XCTAssertEqual(shape.lineWidth, 2)

        let image = try XCTUnwrap(InkCodec.image(of: item.ink ?? [], tool: .pen, color: item.color, scale: 2))
        let shown = try XCTUnwrap(
            MarkupLayer.layer(
                markups: [item], selection: [], size: size, selected: ShapeSelectionMark(id: "x", handleSize: 4),
                inkImage: { _ in image }))
        let layers = shown.sublayers ?? []
        XCTAssertEqual(layers.count, 2, "Bild und Rahmen, keine Anfasser")
        XCTAssertFalse(layers[0] is CAShapeLayer)
        XCTAssertEqual(layers[0].frame, image.frame)
        XCTAssertEqual(layers[0].contentsScale, 2)
        XCTAssertEqual((layers[1] as? CAShapeLayer)?.lineDashPattern?.isEmpty, false)
    }

    /// Freihand aus dem PDF (#205, wie die rote Welle in `annots_many.pdf`: Breite 1 Punkt
    /// aus dem PDF, voller Druck, keine Zeit) ist auf der Seite zu sehen. PencilKit malt die
    /// Spitze eines Stifts von 1 Punkt gar nicht: Der Bild-Cache liefert für sie deshalb kein
    /// Bild, und die Ebene zeichnet sie als Weg in der Breite und Deckkraft aus dem PDF, auch
    /// nach einem Wechsel der Stiftart.
    func testInkFromThePDFIsDrawnInTheWidthOfThePDF() throws {
        let points = (0..<29).map { index -> InkPoint in
            let x = 10 + CGFloat(index) * 10
            return InkPoint(location: CGPoint(x: x, y: 80 - 60 * sin(x / 40)), pressure: 1, time: 0)
        }
        let stroke = InkStroke(points: points, width: 1, height: 1)
        var item = MarkupItem(
            id: "pdf", type: .ink, color: "#FF0000", opacity: 1, page: 0, corners: [], chars: 0..<0, quote: "",
            note: nil, time: nil, author: "Anna", own: true, ink: [stroke], inkTool: .pen)
        let size = CGSize(width: 320, height: 160)
        let render: (MarkupItem) -> InkImage? = { markup in
            InkImageCache.content(of: markup).flatMap {
                InkCodec.image(of: $0.strokes, tool: $0.tool, color: $0.color, scale: 2)
            }
        }
        // Die Ursache: Das Bild von PencilKit hat keine Tinte.
        let pencilKit = try XCTUnwrap(render(item))
        XCTAssertEqual(Self.inkPixels(in: pencilKit.image), 0)

        item.fromPDF = true
        XCTAssertNil(InkImageCache.content(of: item))
        let layer = try XCTUnwrap(MarkupLayer.layer(markups: [item], selection: [], size: size, inkImage: render))
        let shape = try XCTUnwrap(layer.sublayers?.first as? CAShapeLayer)
        XCTAssertEqual(shape.lineWidth, 1)
        XCTAssertEqual(shape.opacity, 1)
        let image = try XCTUnwrap(Self.image(of: layer, size: size, scale: 2))
        // Ein Strich von etwa 1 Punkt Breite und gut 340 Punkten Länge, bei Skala 2.
        XCTAssertGreaterThan(Self.inkPixels(in: image), 600)

        // Mit der Deckkraft aus dem PDF.
        item.opacity = 0.5
        let faint = try XCTUnwrap(MarkupLayer.layer(markups: [item], selection: [], size: size, inkImage: render))
        XCTAssertEqual((faint.sublayers?.first as? CAShapeLayer)?.opacity, 0.5)

        // Als Marker (der Kern setzt dessen Deckkraft): ein Weg in der Breite aus dem PDF, die
        // Deckkraft nur einmal.
        item.inkTool = .marker
        item.opacity = InkTool.marker.opacity
        XCTAssertNil(InkImageCache.content(of: item))
        let marker = try XCTUnwrap(MarkupLayer.layer(markups: [item], selection: [], size: size, inkImage: render))
        let markerShape = try XCTUnwrap(marker.sublayers?.first as? CAShapeLayer)
        XCTAssertEqual(markerShape.lineWidth, 1)
        XCTAssertEqual(markerShape.opacity, Float(InkTool.marker.opacity), accuracy: 0.0001)
    }

    /// `layer` in `size` Punkten bei `scale` Pixeln je Punkt, erste Zeile oben.
    private static func image(of layer: CALayer, size: CGSize, scale: CGFloat) -> CGImage? {
        let width = Int(size.width * scale)
        let height = Int(size.height * scale)
        guard let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: scale, y: -scale)
        layer.render(in: context)
        return context.makeImage()
    }

    /// Pixel von `image` mit sichtbarer Tinte (Deckung über 10 %).
    private static func inkPixels(in image: CGImage) -> Int {
        let width = image.width
        let height = image.height
        var data = [UInt8](repeating: 0, count: width * height * 4)
        data.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            context?.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        return stride(from: 3, to: data.count, by: 4).filter { data[$0] > 25 }.count
    }

    /// Ein Bild entsteht im Hintergrund und meldet seine Seite; gleicher Inhalt wird nicht neu
    /// gerendert, auch nicht unter neuer Kennung, anderer schon; Bilder gezeigter Seiten bleiben.
    func testCacheRendersInTheBackgroundOnceAndTrims() async {
        let counter = Counter()
        let cache = InkImageCache { content, scale in
            counter.add()
            return InkCodec.image(of: content.strokes, tool: content.tool, color: content.color, scale: scale)
        }
        var ready: [Int] = []
        cache.onReady = { ready.append($0) }
        let item = ink("x", page: 5)
        XCTAssertNil(cache.image(for: item, scale: 2))
        await eventually(!ready.isEmpty)
        XCTAssertEqual(ready, [5])
        XCTAssertNotNil(cache.image(for: item, scale: 2))
        XCTAssertEqual(counter.value, 1)

        // Neue Kennung, gleicher Inhalt: aus dem Speicher.
        var renamed = item
        renamed = MarkupItem(
            id: "y", type: .ink, color: item.color, opacity: 1, page: 5, corners: [], chars: 0..<0, quote: "",
            note: nil, time: nil, author: nil, own: true, ink: item.ink, inkTool: .pen)
        XCTAssertNotNil(cache.image(for: renamed, scale: 2))
        XCTAssertEqual(counter.value, 1)

        // Anderer Inhalt sofort; andere Skala zeigt bis dahin das alte Bild.
        var moved = item
        moved.color = "#FF453A"
        let now = cache.image(for: moved, scale: 2, now: true)
        XCTAssertEqual(now?.frame.minX, item.inkBounds.map { floor($0.minX) })
        XCTAssertEqual(counter.value, 2)
        XCTAssertEqual(cache.image(for: moved, scale: 4)?.scale, 2)
        await eventually(cache.image(for: moved, scale: 4)?.scale == 4)

        cache.trim(keeping: ["x", "y"])
        XCTAssertEqual(cache.cachedIDs, ["x", "y"], "unter der Grenze bleibt alles")

        // Nur verschoben: dasselbe Bild an der neuen Stelle, ohne neues Rendern.
        let before = counter.value
        var shifted = moved
        shifted.ink = moved.ink?.map { $0.moved(by: CGSize(width: 0, height: 40)) }
        let image = cache.image(for: shifted, scale: 4)
        XCTAssertEqual(image?.frame.minY, (cache.image(for: moved, scale: 4)?.frame.minY ?? 0) + 40)
        XCTAssertEqual(counter.value, before)
    }

    /// Ein Bild, dessen Skala die Grenze der Pixel senkt, gilt trotzdem als fertig: kein
    /// neues Rendern bei jedem Zeichnen der Seite.
    func testCappedImageIsNotRenderedAgainAndAgain() async {
        let counter = Counter()
        let cache = InkImageCache { content, scale in
            counter.add()
            return InkCodec.image(of: content.strokes, tool: content.tool, color: content.color, scale: scale)
        }
        var ready = 0
        cache.onReady = { _ in ready += 1 }
        var item = ink("big")
        item.ink = [
            InkStroke(
                points: [
                    InkPoint(location: .zero, pressure: 1, time: 0),
                    InkPoint(location: CGPoint(x: 600, y: 800), pressure: 1, time: 8),
                ], width: 3, height: 3)
        ]
        _ = cache.image(for: item, scale: 16)
        await eventually(ready == 1)
        for _ in 0..<5 { XCTAssertNotNil(cache.image(for: item, scale: 16)) }
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(counter.value, 1)
        XCTAssertFalse(cache.isRendering)
    }

    /// Ein neuer Strich (Entwurf des Modells) steht sofort als Bild in der Ebene, gespeicherte
    /// entstehen im Hintergrund; der laufende Strich verschwindet, sobald die Markierungen
    /// seiner Seite sich ändern.
    func testNewInkIsDrawnAtOnceAndTheLiveStrokeWaitsForIt() async {
        let renderer = FakeRenderer(pages: 10)
        let layer = TiledDocumentLayer()
        layer.setDocument(renderer)
        let visible = CGRect(x: 0, y: 16 + 3 * 808, width: 644, height: 400)
        let layout = TileLayout(
            pageSizes: renderer.pageSizes,
            spreads: TileLayout.spreads(pageCount: renderer.pageSizes.count, mode: .continuous, coverAlone: true))
        layer.update(layout: layout, displayScale: 2, zoom: 1, visible: visible)
        let live = InkCodec.image(of: ink("x").ink ?? [], tool: .pen, color: "#1C1C1E", scale: 2)
        layer.setLiveInk(live, page: 3)
        XCTAssertTrue(layer.showsLiveInk(page: 3))
        var done = false
        layer.awaitInk(page: 3) { done = true }
        layer.setMarkups([], selection: nil)
        XCTAssertFalse(done, "nichts geändert")
        let draft = MarkupItem.inkDraftPrefix + "1"
        layer.setMarkups([ink(draft)], selection: nil)
        XCTAssertTrue(done)
        XCTAssertTrue(layer.inkImages.cachedIDs.contains(draft), "sofort gerendert")
        let images = (layer.markupLayer(page: 3)?.sublayers ?? []).filter { !($0 is CAShapeLayer) }
        XCTAssertEqual(images.count, 1)
        // Der Kern gibt den Entwurf gerundet unter seiner Kennung zurück: dasselbe Bild, sofort.
        layer.setMarkups([ink("i1", from: CGPoint(x: 100.004, y: 99.996))], selection: nil)
        XCTAssertTrue(layer.inkImages.cachedIDs.contains("i1"))
        XCTAssertFalse(layer.inkImages.isRendering)
        layer.setMarkups([ink(draft), ink("x", tool: .marker, from: CGPoint(x: 100, y: 300))], selection: nil)
        XCTAssertFalse(layer.inkImages.cachedIDs.contains("x"), "gespeicherte im Hintergrund")
        await eventually(layer.inkImages.cachedIDs.contains("x"))
        await eventually(
            (layer.markupLayer(page: 3)?.sublayers ?? []).filter { !($0 is CAShapeLayer) }.count == 2)
        layer.setLiveInk(nil, page: 3)
        XCTAssertFalse(layer.showsLiveInk(page: 3))

        // Viele Bilder im selben Durchlauf fertig: die Seiten zeichnen einmal neu, nicht je Bild.
        let before = layer.inkRedraws
        for page in [3, 3, 3, 4, 3] { layer.inkImages.onReady(page) }
        await eventually(layer.inkRedraws == before + 1)
        try? await Task.sleep(for: .milliseconds(20))
        XCTAssertEqual(layer.inkRedraws, before + 1)
        layer.setDocument(FakeRenderer(pages: 2))
        XCTAssertTrue(layer.inkImages.cachedIDs.isEmpty)
    }

    private func eventually(_ condition: @autoclosure () -> Bool, file: StaticString = #filePath, line: UInt = #line)
        async
    {
        let deadline = ContinuousClock.now + .seconds(5)
        while ContinuousClock.now < deadline {
            if condition() { return }
            try? await Task.sleep(for: .milliseconds(2))
        }
        XCTFail("Bedingung nicht erfüllt", file: file, line: line)
    }
}

/// Zählt Aufrufe aus mehreren Threads.
private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    func add() { lock.withLock { count += 1 } }

    var value: Int { lock.withLock { count } }
}
