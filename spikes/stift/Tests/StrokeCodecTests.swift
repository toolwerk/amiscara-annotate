import Foundation
import PencilKit
import XCTest

final class StrokeCodecTests: XCTestCase {
    private let scale: CGFloat = 1.7

    /// Zwei Striche mit wechselndem Druck, Größe und Neigung.
    private func sample() -> PKDrawing {
        let strokes = (0..<2).map { index -> PKStroke in
            let points = (0..<12).map { step -> PKStrokePoint in
                let s = CGFloat(step)
                return PKStrokePoint(
                    location: CGPoint(x: 20 + s * 7.5, y: 40 + CGFloat(index) * 30 + s * 2),
                    timeOffset: Double(step) / 120,
                    size: CGSize(width: 2 + s * 0.25, height: 2 + s * 0.25),
                    opacity: 1, force: 0.2 + s * 0.05,
                    azimuth: 0.3 + s * 0.02, altitude: 0.9)
            }
            return PKStroke(
                ink: PKInk(.pen, color: .black),
                path: PKStrokePath(controlPoints: points, creationDate: Date()))
        }
        return PKDrawing(strokes: strokes)
    }

    func testFullRoundTripKeepsLocationSizeAndForce() {
        let original = sample()
        let encoded = StrokeCodec.encode(original, layoutScale: scale)
        let rebuilt = StrokeCodec.decode(encoded, layoutScale: scale, fidelity: .full)
        XCTAssertEqual(rebuilt.strokes.count, original.strokes.count)
        for (a, b) in zip(original.strokes, rebuilt.strokes) {
            XCTAssertEqual(b.ink.inkType, .pen)
            let pa = Array(a.path)
            let pb = Array(b.path)
            XCTAssertEqual(pa.count, pb.count)
            for (p, q) in zip(pa, pb) {
                XCTAssertEqual(p.location.x, q.location.x, accuracy: 0.01)
                XCTAssertEqual(p.location.y, q.location.y, accuracy: 0.01)
                XCTAssertEqual(p.size.width, q.size.width, accuracy: 0.01)
                XCTAssertEqual(p.size.height, q.size.height, accuracy: 0.01)
                XCTAssertEqual(p.force, q.force, accuracy: 0.01)
            }
        }
    }

    func testFullKeepsSeedAndCreationDate() throws {
        let original = sample()
        let rebuilt = StrokeCodec.decode(
            StrokeCodec.encode(original, layoutScale: scale), layoutScale: scale, fidelity: .full)
        let a = try XCTUnwrap(original.strokes.first)
        let b = try XCTUnwrap(rebuilt.strokes.first)
        XCTAssertEqual(a.randomSeed, b.randomSeed)
        XCTAssertEqual(
            a.path.creationDate.timeIntervalSince1970, b.path.creationDate.timeIntervalSince1970,
            accuracy: 0.001)
    }

    func testPointsAreStoredInPDFPoints() throws {
        let encoded = StrokeCodec.encode(sample(), layoutScale: scale)
        let first = try XCTUnwrap(encoded.first?.points.first)
        XCTAssertEqual(first.x, 20 / Double(scale), accuracy: 0.01)
        XCTAssertEqual(first.y, 40 / Double(scale), accuracy: 0.01)
        XCTAssertEqual(first.width, 2 / Double(scale), accuracy: 0.01)
    }

    func testNoTiltKeepsSizeAndDropsTilt() throws {
        let original = sample()
        let encoded = StrokeCodec.encode(original, layoutScale: scale)
        let rebuilt = StrokeCodec.decode(encoded, layoutScale: scale, fidelity: .noTilt)
        let pa = Array(try XCTUnwrap(original.strokes.first).path)
        let pb = Array(try XCTUnwrap(rebuilt.strokes.first).path)
        XCTAssertEqual(pa.count, pb.count)
        for (p, q) in zip(pa, pb) {
            XCTAssertEqual(p.size.width, q.size.width, accuracy: 0.01)
            XCTAssertEqual(p.force, q.force, accuracy: 0.01)
            XCTAssertEqual(q.azimuth, 0, accuracy: 0.01)
            XCTAssertEqual(q.altitude, .pi / 2, accuracy: 0.01)
        }
    }

    func testMinimalUsesMeanSizeAndNoTilt() throws {
        let encoded = StrokeCodec.encode(sample(), layoutScale: scale)
        let rebuilt = StrokeCodec.decode(encoded, layoutScale: scale, fidelity: .minimal)
        let points = Array(try XCTUnwrap(rebuilt.strokes.first).path)
        let widths = Set(points.map { ($0.size.width * 100).rounded() })
        XCTAssertEqual(widths.count, 1)
        for point in points {
            XCTAssertEqual(point.azimuth, 0, accuracy: 0.01)
            XCTAssertEqual(point.altitude, .pi / 2, accuracy: 0.01)
            XCTAssertEqual(point.opacity, 1, accuracy: 0.01)
        }
    }

    func testJSONIsLossless() throws {
        let pages = [0: StrokeCodec.encode(sample(), layoutScale: scale), 3: []]
        let data = try JSONEncoder().encode(pages)
        let decoded = try JSONDecoder().decode([Int: [SpikeStroke]].self, from: data)
        XCTAssertEqual(decoded, pages)
    }

    func testEmptyDrawingStaysEmpty() {
        let encoded = StrokeCodec.encode(PKDrawing(), layoutScale: scale)
        XCTAssertTrue(encoded.isEmpty)
        XCTAssertTrue(StrokeCodec.decode(encoded, layoutScale: scale, fidelity: .full).strokes.isEmpty)
    }
}
