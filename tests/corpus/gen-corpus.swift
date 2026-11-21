// Erzeugt zwei Testdateien fuer <corpus-dir>/generated:
//  - cjk.pdf: Japanisch, Chinesisch, Koreanisch (horizontal und vertikal) mit
//    eingebetteten System-Schriften (CoreText -> PDF-Kontext)
//  - annots_many.pdf: drei Seiten aus iso32000.pdf mit vielen Annotationstypen (PDFKit)
// Aufruf: swift gen-corpus.swift <corpus-dir>

import AppKit
import CoreText
import Foundation
import PDFKit

let dir = CommandLine.arguments[1]
let outDir = dir + "/generated"
try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)

// --- CJK ---
do {
    var box = CGRect(x: 0, y: 0, width: 595, height: 842)
    let ctx = CGContext(URL(fileURLWithPath: outDir + "/cjk.pdf") as CFURL, mediaBox: &box, nil)!
    let samples: [(String, String)] = [
        ("Hiragino Sans", "日本語のテキスト抽出テスト。注釈とハイライトの確認。東京都千代田区"),
        ("PingFang SC", "中文文本提取测试。注释和高亮显示的检查。北京市朝阳区"),
        ("Apple SD Gothic Neo", "한국어 텍스트 추출 테스트. 주석과 강조 표시 확인."),
        ("Helvetica", "Latin mixed: Übergrößenträger, naïve façade, ﬁ ligature"),
    ]
    ctx.beginPDFPage(nil)
    var y: CGFloat = 780
    for (font, text) in samples {
        let f = CTFontCreateWithName(font as CFString, 18, nil)
        let attr = NSAttributedString(string: text, attributes: [.font: f])
        let line = CTLineCreateWithAttributedString(attr)
        ctx.textPosition = CGPoint(x: 40, y: y)
        CTLineDraw(line, ctx)
        y -= 40
    }
    // Vertikaler Satz
    let vf = CTFontCreateWithName("Hiragino Mincho ProN" as CFString, 20, nil)
    let vattr = NSAttributedString(string: "縦書きの日本語テキストです。", attributes: [
        .font: vf, .verticalGlyphForm: true,
    ])
    let path = CGPath(rect: CGRect(x: 400, y: 200, width: 60, height: 400), transform: nil)
    let fs = CTFramesetterCreateWithAttributedString(vattr)
    let frame = CTFramesetterCreateFrame(fs, CFRange(location: 0, length: 0), path,
                                         [kCTFrameProgressionAttributeName: CTFrameProgression.rightToLeft.rawValue] as CFDictionary)
    CTFrameDraw(frame, ctx)
    ctx.endPDFPage()
    ctx.closePDF()
}

// --- Viele Annotationstypen ---
do {
    let src = PDFDocument(url: URL(fileURLWithPath: dir + "/iso32000.pdf"))!
    let doc = PDFDocument()
    for i in 0..<3 { doc.insert(src.page(at: 20 + i)!.copy() as! PDFPage, at: i) }
    let p = doc.page(at: 0)!
    func add(_ type: PDFAnnotationSubtype, _ r: CGRect, _ color: NSColor, _ contents: String) -> PDFAnnotation {
        let a = PDFAnnotation(bounds: r, forType: type, withProperties: nil)
        a.color = color; a.contents = contents
        p.addAnnotation(a); return a
    }
    for (i, t) in [PDFAnnotationSubtype.highlight, .underline, .strikeOut].enumerated() {
        let r = CGRect(x: 70, y: 700 - CGFloat(i) * 30, width: 300, height: 14)
        let a = add(t, r, [NSColor.yellow, .blue, .red][i], "\(t.rawValue) test")
        a.quadrilateralPoints = [NSValue(point: NSPoint(x: 0, y: 14)), NSValue(point: NSPoint(x: 300, y: 14)),
                                 NSValue(point: NSPoint(x: 0, y: 0)), NSValue(point: NSPoint(x: 300, y: 0))]
    }
    let note = add(.text, CGRect(x: 500, y: 700, width: 20, height: 20), .orange, "Notiz mit Umlauten: äöü ß")
    note.iconType = .comment
    let ft = add(.freeText, CGRect(x: 380, y: 600, width: 180, height: 40), .clear, "FreeText Kommentar")
    ft.font = NSFont(name: "Helvetica", size: 12); ft.fontColor = .red
    _ = add(.square, CGRect(x: 80, y: 450, width: 120, height: 80), .green, "Rechteck")
    _ = add(.circle, CGRect(x: 230, y: 450, width: 120, height: 80), .purple, "Kreis")
    let line = add(.line, CGRect(x: 380, y: 450, width: 150, height: 80), .blue, "Linie")
    line.startPoint = NSPoint(x: 0, y: 0); line.endPoint = NSPoint(x: 150, y: 80)
    line.endLineStyle = .openArrow
    let ink = add(.ink, CGRect(x: 80, y: 250, width: 300, height: 150), .red, "Freihand")
    let bp = NSBezierPath(); bp.move(to: NSPoint(x: 10, y: 10))
    for k in 1..<30 { bp.line(to: NSPoint(x: CGFloat(k) * 10, y: 75 + 60 * sin(CGFloat(k) / 3))) }
    ink.add(bp)
    let stamp = add(.stamp, CGRect(x: 400, y: 250, width: 150, height: 50), .red, "Approved")
    stamp.stampName = "Approved"
    let link = add(.link, CGRect(x: 70, y: 150, width: 200, height: 20), .clear, "")
    link.url = URL(string: "https://example.org")
    doc.write(to: URL(fileURLWithPath: outDir + "/annots_many.pdf"))
}
print("ok")
