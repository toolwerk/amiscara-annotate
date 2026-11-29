import AppKit
import CoreGraphics
import PencilKit
import QuartzCore
import XCTest

/// Synthetische Striche, wie PencilKit sie aufnimmt: wechselnde Größe der Spitze, Kraft und
/// Neigung. Der Azimut dreht die Spitze des Markers; wie stark, hängt an ihrer Form, die
/// Probe nimmt die quadratische, bei der er am meisten wirkt.
private enum Sample {
    static func pkStroke(_ tool: InkTool, color: String = "#1C1C1E") -> PKStroke {
        // Spitzen, die PencilKit sichtbar malt: bis zur doppelten Breite des Werkzeugs.
        let base = InkCodec.tipSize(forLine: 2 * tool.width, tool: tool)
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

    /// Ein gerader Strich mit der Maus durch die Mitte von 0, 0, 200 x 200, waagerecht oder
    /// senkrecht, wie `DocumentCanvas` ihn aufnimmt: voller Druck, die Richtung der Maus.
    static func mouseStroke(_ tool: InkTool, width: CGFloat, vertical: Bool) -> InkStroke {
        InkStroke(
            points: (0..<41).map { index in
                let t = 20 + CGFloat(index) * 4
                return InkPoint(
                    location: vertical ? CGPoint(x: 100, y: t) : CGPoint(x: t, y: 100), pressure: 1,
                    time: Double(index) * 8, azimuth: InkCodec.mouseAzimuth(tool))
            }, width: width, height: width)
    }

    /// Sichtbare Breite eines geraden Strichs durch die Mitte von 0, 0, 200 x 200 in Punkten,
    /// aus dem Bild bei 8 Pixeln je Punkt: die Deckung der Pixel im mittleren Stück, geteilt
    /// durch die größte Deckung (der Marker scheint durch) und durch seine Länge.
    static func lineWidth(_ drawing: PKDrawing, vertical: Bool) -> CGFloat {
        let scale: CGFloat = 8
        let rect = CGRect(x: 0, y: 0, width: 200, height: 200)
        var cgImage: CGImage?
        NSAppearance(named: .aqua)?.performAsCurrentDrawingAppearance {
            let image = drawing.image(from: rect, scale: scale)
            var proposed = CGRect(origin: .zero, size: image.size)
            cgImage = image.cgImage(forProposedRect: &proposed, context: nil, hints: nil)
        }
        guard let cgImage else { return -1 }
        let side = Int(rect.width * scale)
        var data = [UInt8](repeating: 0, count: side * side * 4)
        data.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            context?.draw(cgImage, in: CGRect(x: 0, y: 0, width: side, height: side))
        }
        // Das mittlere Stück von 60 bis 140 Punkten entlang des Strichs.
        let along = Int(60 * scale)..<Int(140 * scale)
        var sum = 0
        var largest = 0
        for a in along {
            for across in 0..<side {
                let alpha = Int(data[((vertical ? a : across) * side + (vertical ? across : a)) * 4 + 3])
                sum += alpha
                largest = max(largest, alpha)
            }
        }
        guard largest > 0 else { return 0 }
        return CGFloat(sum) / CGFloat(largest) / CGFloat(along.count) / scale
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

    /// Ein Mausstrich ist in jeder Breite der Werkzeugleiste (fein, mittel, kräftig) so breit
    /// wie gewählt, gemessen im Bild von PencilKit (#212): der Stift in jeder Richtung, der
    /// Marker waagerecht über einer Zeile, der Füller an der breiten Seite (senkrecht);
    /// quer dazu malt der Füller ein Viertel, der Marker gut ein Drittel. Gespeichert und
    /// wieder geladen sieht er aus wie der laufende Strich. Vorher war die Breite die Größe
    /// der Spitze: Der Stift fein (1 Punkt) und mittel (2 Punkte) malte nichts.
    func testMouseStrokesAreAsWideAsChosen() {
        for tool in InkTool.choices {
            for factor in [0.5, 1, 2] as [CGFloat] {
                let width = tool.width * factor
                let broad = tool == .fountainPen
                let stroke = Sample.mouseStroke(tool, width: width, vertical: broad)
                let drawing = PKDrawing(strokes: [InkCodec.pkStroke(stroke, tool: tool, color: "#000000")])
                let measured = Sample.lineWidth(drawing, vertical: broad)
                XCTAssertEqual(measured, width, accuracy: max(0.1, width * 0.05), "\(tool) \(width)")

                let across = Sample.mouseStroke(tool, width: width, vertical: !broad)
                let narrow = Sample.lineWidth(
                    PKDrawing(strokes: [InkCodec.pkStroke(across, tool: tool, color: "#000000")]), vertical: !broad)
                switch tool {
                case .pen: XCTAssertEqual(narrow, width, accuracy: max(0.1, width * 0.05), "Stift quer \(width)")
                case .fountainPen: XCTAssertEqual(narrow, width / 4, accuracy: max(0.1, width * 0.02), "Füller quer")
                default: XCTAssertEqual(narrow, width * 0.38, accuracy: width * 0.03, "Marker quer \(width)")
                }

                // Laufend (so malt `DocumentCanvas` ihn) und gespeichert gleich.
                let before = Sample.pixels(drawing)
                let stored = Sample.stored(stroke, tilt: tool.storesTilt)
                let after = Sample.pixels(PKDrawing(strokes: [InkCodec.pkStroke(stored, tool: tool, color: "#000000")]))
                XCTAssertLessThanOrEqual(Sample.difference(before, after), 0.01, "\(tool) \(width) gespeichert")
            }
        }
        // Die Ursache: die Breite des Werkzeugs als Größe der Spitze.
        for width in [1, 2] as [CGFloat] {
            let stroke = Sample.mouseStroke(.pen, width: width, vertical: false)
            let points = stroke.points.map {
                PKStrokePoint(
                    location: $0.location, timeOffset: $0.time / 1000, size: CGSize(width: width, height: width),
                    opacity: 1, force: 1, azimuth: 0, altitude: .pi / 2)
            }
            let old = PKStroke(
                ink: PKInk(.pen, color: .black),
                path: PKStrokePath(controlPoints: points, creationDate: Date(timeIntervalSince1970: 0)))
            XCTAssertLessThan(Sample.lineWidth(PKDrawing(strokes: [old]), vertical: false), width / 4, "vorher \(width)")
        }
    }

    /// Sichtbare Breite und Größe der Spitze sind zueinander umkehrbar; ein Strich von
    /// PencilKit kommt mit seiner sichtbaren Breite an und malt danach dieselben Spitzen.
    func testTipsOfPencilKitBecomeLineWidthsAndBack() {
        for tool in InkTool.choices {
            for width in stride(from: 0.1, through: 100, by: 0.7) as StrideThrough<CGFloat> {
                let tip = InkCodec.tipSize(forLine: width, tool: tool)
                XCTAssertEqual(InkCodec.lineWidth(ofTip: tip, tool: tool), width, accuracy: 0.0001, "\(tool) \(width)")
            }
            let original = Sample.pkStroke(tool)
            let encoded = InkCodec.stroke(from: original)
            let largest = Array(original.path).map(\.size.width).max() ?? 0
            XCTAssertEqual(encoded.width, InkCodec.lineWidth(ofTip: largest, tool: tool), accuracy: 0.0001)
            let back = Array(InkCodec.pkStroke(encoded, tool: tool, color: "#000000").path)
            for (a, b) in zip(Array(original.path), back) {
                XCTAssertEqual(a.size.width, b.size.width, accuracy: 0.0001, "\(tool)")
            }
        }
        // Spitzen, die PencilKit für sich nicht malt, stehen für Breiten unter 0,1 Punkt.
        XCTAssertEqual(InkCodec.lineWidth(ofTip: 1.5, tool: .pen), 1.5 * InkCodec.thinLine / InkCodec.thinTip, accuracy: 1e-9)
        XCTAssertLessThan(InkCodec.lineWidth(ofTip: 2, tool: .pen), InkCodec.thinLine)
        XCTAssertEqual(InkCodec.tipSize(forLine: 0, tool: .pen), 0)
        XCTAssertEqual(InkCodec.tipSize(forLine: 0, tool: .marker), 0)
    }

    /// Ein Pencil-Strich mit auslaufenden Enden (Spitzen von 0,3 Punkten bis zur größten und
    /// zurück) sieht nach dem Speichern aus wie vorher, auch beim Stift fein: Spitzen unter 2
    /// Punkten malt PencilKit nur im Übergang zu den Nachbarn, sie bleiben trotzdem erhalten.
    func testTaperedEndsSurviveTheRoundTrip() {
        for tool in InkTool.choices {
            for largest in [2.5, 3, 4, InkCodec.tipSize(forLine: tool.width, tool: tool)] as [CGFloat] {
                let points = (0..<40).map { index -> PKStrokePoint in
                    let t = CGFloat(index) / 39
                    let size = 0.3 + (largest - 0.3) * sin(t * .pi)
                    return PKStrokePoint(
                        location: CGPoint(x: 20 + CGFloat(index) * 4.5, y: 70), timeOffset: Double(index) * 0.008,
                        size: CGSize(width: size, height: size), opacity: 1, force: 1, azimuth: 0.3,
                        altitude: .pi / 2)
                }
                let original = PKStroke(
                    ink: PKInk(InkCodec.inkType(tool), color: .black),
                    path: PKStrokePath(controlPoints: points, creationDate: Date(timeIntervalSince1970: 0)))
                let stored = Sample.stored(InkCodec.stroke(from: original), tilt: true)
                let before = Sample.pixels(PKDrawing(strokes: [original]))
                let after = Sample.pixels(PKDrawing(strokes: [InkCodec.pkStroke(stored, tool: tool, color: "#000000")]))
                XCTAssertLessThanOrEqual(Sample.difference(before, after), 0.01, "\(tool) bis \(largest)")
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
    /// aus dem PDF, voller Druck, keine Zeit) ist auf der Seite zu sehen: Der Bild-Cache
    /// liefert für sie kein Bild, und die Ebene zeichnet sie als Weg in der Breite und
    /// Deckkraft aus dem PDF, auch nach einem Wechsel der Stiftart. Seit `width` die sichtbare
    /// Breite ist (#212), malt PencilKit dieselbe Welle als eigene Freihand ebenso breit.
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
        // Als eigene Freihand malt PencilKit die Welle 1 Punkt breit (vor #212 gar nicht).
        let pencilKit = try XCTUnwrap(render(item))
        let painted = Self.inkPixels(in: pencilKit.image)

        item.fromPDF = true
        XCTAssertNil(InkImageCache.content(of: item))
        let layer = try XCTUnwrap(MarkupLayer.layer(markups: [item], selection: [], size: size, inkImage: render))
        let shape = try XCTUnwrap(layer.sublayers?.first as? CAShapeLayer)
        XCTAssertEqual(shape.lineWidth, 1)
        XCTAssertEqual(shape.opacity, 1)
        let image = try XCTUnwrap(Self.image(of: layer, size: size, scale: 2))
        // Ein Strich von etwa 1 Punkt Breite und gut 340 Punkten Länge, bei Skala 2, etwa so
        // viel Tinte wie im Bild von PencilKit (dessen Kanten sind etwas weicher).
        let drawn = Self.inkPixels(in: image)
        XCTAssertGreaterThan(drawn, 600)
        XCTAssertEqual(Double(painted), Double(drawn), accuracy: Double(drawn) * 0.2)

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
    /// Rahmen der Pixel mit sichtbarer Tinte (Deckung über 10 %) in Punkten der Seite.
    private static func inkBounds(of image: InkImage) -> CGRect? {
        let width = image.image.width
        let height = image.image.height
        var data = [UInt8](repeating: 0, count: width * height * 4)
        data.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            context?.draw(image.image, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        var rect = CGRect.null
        for row in 0..<height {
            for column in 0..<width where data[(row * width + column) * 4 + 3] > 25 {
                // Die erste Zeile im Speicher ist die obere Kante (`testImageRowsStartAtTheTop`).
                rect = rect.union(CGRect(x: column, y: row, width: 1, height: 1))
            }
        }
        guard !rect.isNull else { return nil }
        return CGRect(
            x: image.frame.minX + rect.minX / image.scale, y: image.frame.minY + rect.minY / image.scale,
            width: rect.width / image.scale, height: rect.height / image.scale)
    }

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
        // Die gemalte Tinte liegt im Rahmen der Freihand aus der sichtbaren Breite (Treffer,
        // Radierer, Auswahl), bis auf einen Punkt Kantenglättung, und füllt ihn quer zum
        // Strich (#212).
        let bounds = try? XCTUnwrap(item.inkBounds)
        let ink = now.flatMap { Self.inkBounds(of: $0) }
        XCTAssertNotNil(ink)
        if let bounds, let ink {
            XCTAssertTrue(bounds.insetBy(dx: -1, dy: -1).contains(ink), "\(ink) in \(bounds)")
            XCTAssertGreaterThanOrEqual(ink.height, bounds.height - 1)
        }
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
