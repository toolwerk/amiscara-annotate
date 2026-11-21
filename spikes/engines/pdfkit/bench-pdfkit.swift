// Apple PDFKit als Basislinie (nur Apple-Plattformen).
// Gleiche Befehle und JSON-Ausgabe wie die Rust-Benches (crates/common).
// Bauen: swiftc -O -o ../target/release/bench-pdfkit bench-pdfkit.swift

import AppKit
import CoreGraphics
import Foundation
import ImageIO
import PDFKit
import UniformTypeIdentifiers

func now() -> Double { Double(DispatchTime.now().uptimeNanoseconds) / 1e6 }
func median(_ v: [Double]) -> Double {
    let s = v.sorted(); let n = s.count
    return n % 2 == 1 ? s[n / 2] : (s[n / 2 - 1] + s[n / 2]) / 2
}
func emit(_ d: [String: Any]) {
    var d = d; d["engine"] = "pdfkit"
    let data = try! JSONSerialization.data(withJSONObject: d, options: [.sortedKeys])
    print(String(data: data, encoding: .utf8)!)
}
func open(_ path: String) -> PDFDocument {
    guard let doc = PDFDocument(url: URL(fileURLWithPath: path)) else { fatalError("open \(path)") }
    return doc
}
func pageSize(_ p: PDFPage) -> CGSize {
    let b = p.bounds(for: .cropBox)
    return (p.rotation % 180 == 0) ? b.size : CGSize(width: b.height, height: b.width)
}
func targetSize(_ s: CGSize, _ scale: Double) -> (Int, Int) {
    (max(1, Int((s.width * scale).rounded())), max(1, Int((s.height * scale).rounded())))
}
func render(_ p: PDFPage, _ w: Int, _ h: Int) -> CGImage {
    let cs = CGColorSpace(name: CGColorSpace.sRGB)!
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                        space: cs, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
    ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
    let s = pageSize(p)
    ctx.scaleBy(x: CGFloat(w) / s.width, y: CGFloat(h) / s.height)
    ctx.interpolationQuality = .high
    p.draw(with: .cropBox, to: ctx)
    return ctx.makeImage()!
}
func writePNG(_ img: CGImage, _ path: String) {
    let url = URL(fileURLWithPath: path)
    try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, img, nil)
    CGImageDestinationFinalize(dest)
}

let a = CommandLine.arguments
let cmd = a[1], path = a[2], file = (path as NSString).lastPathComponent
func arg(_ i: Int) -> String? { a.count > i ? a[i] : nil }

switch cmd {
case "open":
    let runs = Int(arg(3) ?? "5")!
    var t: [Double] = []; var pages = 0
    for _ in 0..<runs {
        let t0 = now(); let d = open(path); pages = d.pageCount; _ = pageSize(d.page(at: 0)!)
        t.append(now() - t0)
    }
    emit(["cmd": "open", "file": file, "pages": pages, "median_ms": median(t), "first_ms": t[0]])
case "render":
    let page = Int(arg(3)!)!, scale = Double(arg(4)!)!, runs = Int(arg(5) ?? "5")!
    let d = open(path); let p = d.page(at: page)!
    let (w, h) = targetSize(pageSize(p), scale)
    var t: [Double] = []; var img: CGImage?
    for _ in 0..<runs { let t0 = now(); img = render(p, w, h); t.append(now() - t0) }
    if let out = arg(6) { writePNG(img!, out) }
    emit(["cmd": "render", "file": file, "page": page, "scale": scale, "px": [w, h],
          "median_ms": median(t), "first_ms": t[0]])
case "pngs":
    let scale = Double(arg(3)!)!, outdir = arg(4)!
    let d = open(path)
    let pages = arg(5).map { $0.split(separator: ",").map { Int($0)! } } ?? Array(0..<d.pageCount)
    let stem = ((path as NSString).lastPathComponent as NSString).deletingPathExtension
    for i in pages {
        let p = d.page(at: i)!; let (w, h) = targetSize(pageSize(p), scale)
        let t0 = now(); let img = render(p, w, h); let ms = now() - t0
        writePNG(img, "\(outdir)/\(stem)_p\(i).png")
        emit(["cmd": "pngs", "file": file, "page": i, "ms": ms])
    }
case "thumbs":
    let width = Double(arg(3)!)!, threads = Int(arg(4)!)!
    let n = open(path).pageCount
    let total = min(n, Int(arg(5) ?? "\(n)")!)
    let lock = NSLock(); var next = 0
    let t0 = now()
    DispatchQueue.concurrentPerform(iterations: threads) { _ in
        let d = open(path)
        while true {
            lock.lock(); let i = next; next += 1; lock.unlock()
            if i >= total { break }
            autoreleasepool {
                let p = d.page(at: i)!; let s = pageSize(p)
                let (w, h) = targetSize(s, width / s.width)
                _ = render(p, w, h)
            }
        }
    }
    let ms = now() - t0
    emit(["cmd": "thumbs", "file": file, "pages": total, "width": Int(width), "threads": threads,
          "total_ms": ms, "ms_per_page": ms / Double(total), "errors": 0])
case "text":
    let d = open(path)
    let max = min(d.pageCount, Int(arg(3) ?? "\(d.pageCount)")!)
    let t0 = now(); var chars = 0, nonspace = 0
    for i in 0..<max {
        autoreleasepool {
            let p = d.page(at: i)!
            let s = (p.string ?? "") as NSString
            // Positionen wie bei den anderen Engines je Zeichen abfragen.
            for c in 0..<s.length { _ = p.characterBounds(at: c) }
            chars += s.length
            nonspace += (s as String).filter { !$0.isWhitespace }.count
        }
    }
    let ms = now() - t0
    if let dp = arg(4).flatMap(Int.init) {
        let p = d.page(at: dp)!; let s = (p.string ?? "") as NSString; let h = pageSize(p).height
        var first: [[String: Any]] = []
        var c = 0
        while first.count < 5 && c < s.length {
            let ch = s.substring(with: NSRange(location: c, length: 1))
            if ch.trimmingCharacters(in: .whitespacesAndNewlines) != "" {
                let r = p.characterBounds(at: c)
                first.append(["ch": ch, "x0": r.minX, "x1": r.maxX, "y0": h - r.maxY, "y1": h - r.minY])
            }
            c += 1
        }
        emit(["cmd": "text_dump", "file": file, "page": dp, "text_head": String(s.substring(to: min(300, s.length))), "first_chars": first])
    }
    emit(["cmd": "text", "file": file, "pages": max, "chars": chars, "nonspace_chars": nonspace,
          "total_ms": ms, "ms_per_page": ms / Double(max)])
case "search":
    let needle = arg(3)!, runs = Int(arg(4) ?? "3")!
    let d = open(path)
    var t: [Double] = []; var hits = 0
    for _ in 0..<runs {
        let t0 = now(); hits = d.findString(needle, withOptions: [.caseInsensitive]).count
        t.append(now() - t0)
    }
    emit(["cmd": "search", "file": file, "needle": needle, "hits": hits, "method": "PDFDocument.findString",
          "median_ms": median(t), "first_ms": t[0]])
case "annot_list":
    let t0 = now(); let d = open(path)
    var types: [String: Int] = [:]; var fields = 0
    for i in 0..<d.pageCount {
        for an in d.page(at: i)!.annotations {
            types[an.type ?? "?", default: 0] += 1
            if an.widgetFieldType != PDFAnnotationWidgetSubtype(rawValue: "") && an.fieldName != nil { fields += 1 }
        }
    }
    emit(["cmd": "annot_list", "file": file, "ms": now() - t0, "annot_types": types, "fields": fields])
case "annot":
    // annot <in> <out> <seite0> x0 y0 x1 y1 [feld=wert]
    let out = arg(3)!, pageNo = Int(arg(4)!)!
    let r = (5...8).map { CGFloat(Double(arg($0)!)!) }
    let t0 = now(); let d = open(path); let p = d.page(at: pageNo)!
    let rect = CGRect(x: r[0], y: r[1], width: r[2] - r[0], height: r[3] - r[1])
    let hl = PDFAnnotation(bounds: rect, forType: .highlight, withProperties: nil)
    hl.color = NSColor.yellow.withAlphaComponent(0.6); hl.contents = "Highlight von PDFKit"
    hl.quadrilateralPoints = [NSValue(point: NSPoint(x: 0, y: rect.height)), NSValue(point: NSPoint(x: rect.width, y: rect.height)),
                              NSValue(point: NSPoint(x: 0, y: 0)), NSValue(point: NSPoint(x: rect.width, y: 0))]
    p.addAnnotation(hl)
    let ink = PDFAnnotation(bounds: CGRect(x: r[0] - 2, y: r[3] + 18, width: 165, height: 35), forType: .ink, withProperties: nil)
    let bp = NSBezierPath(); bp.move(to: NSPoint(x: 2, y: 17))
    for k in 1..<20 { bp.line(to: NSPoint(x: 2 + CGFloat(k) * 8, y: 17 + 12 * sin(CGFloat(k) / 2))) }
    ink.add(bp); ink.color = .red; p.addAnnotation(ink)
    let note = PDFAnnotation(bounds: CGRect(x: r[2] + 10, y: r[1], width: 20, height: 20), forType: .text, withProperties: nil)
    note.contents = "Notiz von PDFKit"; note.color = .orange; p.addAnnotation(note)
    var filled: String? = nil
    if let kv = arg(9)?.split(separator: "=", maxSplits: 1), kv.count == 2 {
        outer: for i in 0..<d.pageCount {
            for an in d.page(at: i)!.annotations where an.fieldName?.hasSuffix(String(kv[0])) == true {
                an.widgetStringValue = String(kv[1]); filled = String(kv[0]); break outer
            }
        }
    }
    let ok = d.write(to: URL(fileURLWithPath: out))
    emit(["cmd": "annot_write", "file": file, "ok": ok, "ms": now() - t0, "filled": filled ?? NSNull()])
default:
    fatalError("unbekannter Befehl \(cmd)")
}
