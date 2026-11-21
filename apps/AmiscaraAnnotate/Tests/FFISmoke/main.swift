// Probelauf der Swift-Anbindung: öffnet ein PDF über den Kern, holt eine Kachel
// und macht daraus ein CGImage. Aufruf: ffi-smoke <Pfad zu libpdfium.dylib>
import CoreGraphics
import Foundation

/// Temp folder of this run, removed again on every exit.
let dir = FileManager.default.temporaryDirectory
    .appendingPathComponent("amiscara-annotate-ffi-smoke-\(ProcessInfo.processInfo.processIdentifier)")

func fail(_ message: String) -> Never {
    try? FileManager.default.removeItem(at: dir)
    FileHandle.standardError.write(Data("annotate-ffi: \(message)\n".utf8))
    exit(1)
}

let arguments = CommandLine.arguments
guard arguments.count == 2 else { fail("Aufruf: ffi-smoke <libpdfium.dylib>") }
let pdfiumLibrary = arguments[1]

let version = coreVersion()
if version.isEmpty { fail("leere Kern-Version") }

/// One page of 200 x 100 points, the left half filled black (as in the core tests).
func writeSamplePDF(to url: URL) {
    var box = CGRect(x: 0, y: 0, width: 200, height: 100)
    guard let context = CGContext(url as CFURL, mediaBox: &box, nil) else {
        fail("PDF lässt sich nicht anlegen")
    }
    context.beginPDFPage(nil)
    context.setFillColor(CGColor(gray: 0, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: 100, height: 100))
    context.endPDFPage()
    context.closePDF()
}

/// Draws `image` into an RGBA bitmap and returns the pixel at (x, y), y from the top.
func pixel(of image: CGImage, x: Int, y: Int) -> [UInt8] {
    let width = image.width, height = image.height
    var data = [UInt8](repeating: 0, count: width * height * 4)
    let drawn: Bool = data.withUnsafeMutableBytes { buffer in
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(
                  data: buffer.baseAddress, width: width, height: height,
                  bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return false }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return true
    }
    if !drawn { fail("Bitmap lässt sich nicht anlegen") }
    let start = (y * width + x) * 4
    return Array(data[start..<start + 4])
}

do {
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = dir.appendingPathComponent("probe.pdf")
    writeSamplePDF(to: file)

    let session = try AnnotateSession(pdfiumLibrary: pdfiumLibrary)
    let document = try session.open(path: file.path, password: nil)
    guard document.pageCount() == 1 else { fail("Seitenzahl \(document.pageCount()) statt 1") }
    let size = try document.pageSize(page: 0)
    guard abs(size.width - 200) < 0.5, abs(size.height - 100) < 0.5 else {
        fail("Seitengröße \(size.width) x \(size.height) statt 200 x 100")
    }

    let tile = try document.renderTile(
        request: TileRequest(page: 0, x: 0, y: 0, width: 200, height: 100, scale: 1))
    guard tile.width == 200, tile.height == 100, tile.rgba.count == 200 * 100 * 4 else {
        fail("Kachel \(tile.width) x \(tile.height) mit \(tile.rgba.count) Bytes")
    }
    guard let provider = CGDataProvider(data: tile.rgba as CFData),
          let space = CGColorSpace(name: CGColorSpace.sRGB),
          let image = CGImage(
              width: Int(tile.width), height: Int(tile.height),
              bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: Int(tile.width) * 4,
              space: space,
              bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
              provider: provider, decode: nil, shouldInterpolate: false,
              intent: .defaultIntent)
    else { fail("Kachel ergibt kein CGImage") }

    let dark = pixel(of: image, x: 50, y: 50)
    guard dark[0..<3].allSatisfy({ $0 < 32 }) else { fail("Pixel links nicht dunkel: \(dark)") }
    let white = pixel(of: image, x: 150, y: 50)
    guard white[0..<3].allSatisfy({ $0 > 223 }) else { fail("Pixel rechts nicht weiß: \(white)") }

    do {
        _ = try session.open(path: dir.appendingPathComponent("fehlt.pdf").path, password: nil)
        fail("fehlende Datei geöffnet")
    } catch AnnotateError.FileNotFound {
        // erwartet
    }
} catch {
    fail("\(error)")
}

print("annotate-ffi ok: \(version)")
