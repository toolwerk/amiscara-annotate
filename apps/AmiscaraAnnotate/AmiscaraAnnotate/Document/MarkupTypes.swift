// Eigene Typen der Markierungen, ohne die erzeugten Typen des Kerns, damit Modell und
// Ebenen ohne Kern getestet werden können; die Abbildung steht in CoreBridge.swift
// (docs/app.md, Abschnitt „Markierungen“).
import CoreGraphics
import Foundation

/// Art einer Markierung an Text, einer Notiz, eines Textfelds, einer Form oder der Freihand.
enum MarkupType: Equatable, Hashable, Sendable {
    case highlight
    case underline
    case strikeout
    /// Wellenlinie unter dem Text.
    case squiggly
    /// Pop-up-Notiz an einer Stelle.
    case note
    /// Textfeld auf der Seite, Klartext.
    case textbox
    case rect
    case ellipse
    case line
    /// Linie mit offener Spitze am Ende.
    case arrow
    /// Freihand: ein Strich mit Stift, Marker oder Füller.
    case ink
    /// Eine Art einer neueren Version, gezeichnet wie Hervorheben.
    case other(String)

    /// Die Arten zur Wahl im Menü und in der Werkzeugleiste: Hervorheben, Unterstreichen,
    /// Durchstreichen, Wellenlinie.
    static let choices: [MarkupType] = [.highlight, .underline, .strikeout, .squiggly]

    /// Die Formen zur Wahl in der Werkzeugleiste.
    static let shapes: [MarkupType] = [.rect, .ellipse, .line, .arrow]

    /// Deckkraft, mit der die Art geschrieben wird (wie im Kern).
    var opacity: Double { self == .highlight ? 0.4 : 1 }

    /// Welche Lage die Art hat; nil für Markierungen an Text und unbekannte Arten.
    var shapeClass: ShapeClass? {
        switch self {
        case .note: .point
        case .textbox: .textbox
        case .rect, .ellipse: .area
        case .line, .arrow: .stroke
        case .highlight, .underline, .strikeout, .squiggly, .ink, .other: nil
        }
    }

    /// Ob die Art eine Notiz, ein Textfeld oder eine Form ist.
    var isShape: Bool { shapeClass != nil }

    /// Die Arten, zwischen denen das Menü wechselt: Rechteck und Ellipse, Linie und Pfeil.
    var siblings: [MarkupType] {
        switch shapeClass {
        case .area: [.rect, .ellipse]
        case .stroke: [.line, .arrow]
        case .point, .textbox, nil: []
        }
    }
}

/// Stiftart der Freihand (`aa:style.tool`, docs/datenkonzept.md 5.3).
enum InkTool: Equatable, Hashable, Sendable {
    /// Stift: runde Spitze.
    case pen
    /// Marker: breite, flache Spitze, durchscheinend.
    case marker
    /// Füller: Breite nach Richtung und Neigung.
    case fountainPen
    /// Eine Stiftart einer neueren Version, gezeichnet wie der Stift.
    case other(String)

    /// Die Stiftarten zur Wahl in Werkzeugleiste und Menü.
    static let choices: [InkTool] = [.pen, .marker, .fountainPen]

    /// Sichtbare Breite eines Strichs in Punkten der Seite (mittel); `InkCodec` rechnet sie
    /// für PencilKit in die Größe der Spitze um (#212).
    var width: CGFloat {
        switch self {
        case .pen, .other: 2
        case .marker: 12
        case .fountainPen: 3
        }
    }

    /// Deckkraft, mit der die Stiftart geschrieben wird (wie im Kern); PencilKit zeichnet
    /// den Marker selbst durchscheinend.
    var opacity: Double { self == .marker ? 0.4 : 1 }

    /// Ob der Kern die Neigung speichert (wie `stores_tilt` im Kern).
    var storesTilt: Bool { self == .marker || self == .fountainPen }
}

/// Ein Punkt eines Strichs in Punkten der angezeigten Seite, oben links 0.
struct InkPoint: Equatable, Sendable {
    var location: CGPoint
    /// Anteil der Breite des Strichs an diesem Punkt, 0 bis 1 (docs/datenkonzept.md 5.3).
    var pressure: CGFloat
    /// Millisekunden seit Beginn des Strichs.
    var time: Double
    /// Richtung des Stifts in der Ebene der Seite, 0 bis 2π von der x-Achse zur y-Achse.
    var azimuth: CGFloat = 0
    /// Winkel des Stifts zur Seite, 0 (flach) bis π/2 (senkrecht).
    var altitude: CGFloat = .pi / 2
}

/// Ein Strich der Freihand: Punkte und seine größte sichtbare Breite (und Höhe einer flachen
/// Spitze) in Punkten der Seite (docs/datenkonzept.md 5.3).
struct InkStroke: Equatable, Sendable {
    var points: [InkPoint]
    var width: CGFloat
    var height: CGFloat

    /// Um `delta` verschoben.
    func moved(by delta: CGSize) -> InkStroke {
        var moved = self
        for index in moved.points.indices {
            moved.points[index].location.x += delta.width
            moved.points[index].location.y += delta.height
        }
        return moved
    }

    /// Umgebendes Rechteck der Mittellinie, ohne die Breite.
    var pathBounds: CGRect {
        let xs = points.map(\.location.x)
        let ys = points.map(\.location.y)
        guard let minX = xs.min(), let maxX = xs.max(), let minY = ys.min(), let maxY = ys.max() else { return .null }
        return CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY)
    }
}

/// Lage einer Notiz, eines Textfelds oder einer Form (wie `aa:geometry` im Kern).
enum ShapeClass: Equatable, Sendable {
    /// Notiz an einem Punkt.
    case point
    /// Textfeld im Rechteck.
    case textbox
    /// Rechteck und Ellipse.
    case area
    /// Linie und Pfeil.
    case stroke
}

/// Lage einer Notiz, eines Textfelds oder einer Form in Punkten der angezeigten Seite,
/// oben links 0.
enum ShapeGeometry: Equatable, Sendable {
    /// Stelle einer Notiz: die Mitte ihres Symbols, unabhängig von der Seitendrehung.
    case point(CGPoint)
    /// Textfeld, Rechteck, Ellipse; Breite und Höhe nicht negativ.
    case rect(CGRect)
    /// Von `from` nach `to` (die Spitze eines Pfeils).
    case line(from: CGPoint, to: CGPoint)

    /// Ob die Lage zur Art passt.
    func fits(_ type: MarkupType) -> Bool {
        switch (type.shapeClass, self) {
        case (.point, .point), (.textbox, .rect), (.area, .rect), (.stroke, .line): true
        default: false
        }
    }

    /// Umgebendes Rechteck; das Notizsymbol mit seiner Kante `noteSize`.
    func bounds(noteSize: CGFloat = MarkupLayer.noteSymbolSize) -> CGRect {
        switch self {
        case .point(let point): CGRect(x: point.x - noteSize / 2, y: point.y - noteSize / 2, width: noteSize, height: noteSize)
        case .rect(let rect): rect.standardized
        case .line(let from, let to):
            CGRect(x: min(from.x, to.x), y: min(from.y, to.y), width: abs(to.x - from.x), height: abs(to.y - from.y))
        }
    }

    /// Um `delta` verschoben.
    func moved(by delta: CGSize) -> ShapeGeometry {
        switch self {
        case .point(let point): .point(CGPoint(x: point.x + delta.width, y: point.y + delta.height))
        case .rect(let rect): .rect(rect.offsetBy(dx: delta.width, dy: delta.height))
        case .line(let from, let to):
            .line(
                from: CGPoint(x: from.x + delta.width, y: from.y + delta.height),
                to: CGPoint(x: to.x + delta.width, y: to.y + delta.height))
        }
    }

    /// Die Anfasser: Ecken eines Rechtecks (oben links, oben rechts, unten rechts, unten
    /// links), Anfang und Ende einer Strecke; eine Notiz hat keine.
    var handles: [CGPoint] {
        switch self {
        case .point: []
        case .rect(let rect):
            [
                CGPoint(x: rect.minX, y: rect.minY), CGPoint(x: rect.maxX, y: rect.minY),
                CGPoint(x: rect.maxX, y: rect.maxY), CGPoint(x: rect.minX, y: rect.maxY),
            ]
        case .line(let from, let to): [from, to]
        }
    }

    /// Der Anfasser `index` an `point` gezogen: eine Ecke gegen die gegenüberliegende, ein
    /// Ende gegen das andere.
    func dragging(handle index: Int, to point: CGPoint) -> ShapeGeometry {
        switch self {
        case .point: return self
        case .rect:
            let corners = handles
            guard corners.indices.contains(index) else { return self }
            let opposite = corners[(index + 2) % 4]
            return .rect(
                CGRect(
                    x: min(opposite.x, point.x), y: min(opposite.y, point.y), width: abs(point.x - opposite.x),
                    height: abs(point.y - opposite.y)))
        case .line(let from, let to):
            return index == 0 ? .line(from: point, to: to) : .line(from: from, to: point)
        }
    }
}

/// Ein Viereck einer Markierung in Punkten der angezeigten Seite, oben links 0: die Ecken
/// so, wie die Seite sie zeigt.
struct MarkupCorners: Equatable, Sendable {
    var topLeft: CGPoint
    var topRight: CGPoint
    var bottomLeft: CGPoint
    var bottomRight: CGPoint

    /// Umriss im Uhrzeigersinn.
    var outline: [CGPoint] { [topLeft, topRight, bottomRight, bottomLeft] }

    /// Kleinstes Rechteck um alle Ecken.
    var bounds: CGRect {
        let xs = outline.map(\.x)
        let ys = outline.map(\.y)
        guard let minX = xs.min(), let maxX = xs.max(), let minY = ys.min(), let maxY = ys.max() else {
            return .null
        }
        return CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY)
    }

    /// Höhe der Zeile: Abstand der linken Kante, bei gedrehtem Text ebenso.
    var height: CGFloat { hypot(bottomLeft.x - topLeft.x, bottomLeft.y - topLeft.y) }

    /// Ob `point` im Viereck liegt oder höchstens `tolerance` Punkte daneben.
    func contains(_ point: CGPoint, tolerance: CGFloat = 0) -> Bool {
        let path = CGMutablePath()
        path.addLines(between: outline)
        path.closeSubpath()
        if path.contains(point) { return true }
        guard tolerance > 0 else { return false }
        let wide = path.copy(
            strokingWithWidth: tolerance * 2, lineCap: .round, lineJoin: .round, miterLimit: 1)
        return wide.contains(point)
    }
}

/// Eine andere Fassung einer Notiz, die ein anderes Gerät gleichzeitig geschrieben hat.
struct NoteVersion: Equatable, Hashable, Sendable {
    /// Kennung der Fassung, zum Verwerfen an den Kern zurück.
    let version: String
    /// Text der Fassung; nil, wenn das andere Gerät die Notiz entfernt hat.
    let text: String?
}

/// Eine Markierung an Text, wie die App sie zeigt.
struct MarkupItem: Equatable, Identifiable, Sendable {
    /// Kennung der Annotation (`urn:uuid:`).
    let id: String
    var type: MarkupType
    /// Farbe als `#RRGGBB`.
    var color: String
    var opacity: Double
    /// Seite ab 0.
    let page: Int
    let corners: [MarkupCorners]
    /// Zeichen des Seitentexts.
    let chars: Range<Int>
    /// Der markierte Text.
    let quote: String
    /// Notiz in Markdown, nil ohne.
    var note: String?
    /// Andere Fassungen der Notiz, neueste zuerst.
    var otherNotes: [NoteVersion] = []
    /// Zeit der letzten Änderung, sonst des Anlegens.
    var time: Date?
    /// Name des Autors, nil ohne.
    let author: String?
    /// Auf diesem Gerät angelegt.
    let own: Bool
    /// Aus dem PDF übernommen (`aa:pdf.origin` `pdf`): Die Breite der Freihand ist dann die
    /// Breite der Linie im PDF.
    var fromPDF: Bool = false
    /// Lage einer Notiz, eines Textfelds oder einer Form; nil an Text.
    var geometry: ShapeGeometry? = nil
    /// Linienbreite einer Form in PDF-Punkten.
    var lineWidth: CGFloat? = nil
    /// Schriftgröße eines Textfelds in PDF-Punkten.
    var fontSize: CGFloat? = nil
    /// Striche der Freihand; nil für jede andere Markierung.
    var ink: [InkStroke]? = nil
    /// Anfang der Kennung eines Strichs, den das Modell zeigt, bevor der Kern ihn geschrieben hat.
    static let inkDraftPrefix = "draft-ink-"
    /// Stiftart der Freihand.
    var inkTool: InkTool? = nil
    /// Tags, in der Reihenfolge, in der sie zuerst gesetzt wurden.
    var tags: [String] = []

    /// Umgebendes Rechteck der Freihand samt sichtbarer Breite; nil für jede andere Markierung.
    var inkBounds: CGRect? {
        guard let ink else { return nil }
        let rect = ink.reduce(CGRect.null) { rect, stroke in
            let half = max(stroke.width, stroke.height) / 2
            return rect.union(stroke.pathBounds.insetBy(dx: -half, dy: -half))
        }
        return rect.isNull ? nil : rect
    }

    /// Ob `point` (Punkte der Seite) auf der Markierung liegt, bis `tolerance` daneben:
    /// Notizsymbol und Textfeld ganz, Formen und Freihand am Strich, ausgewählt (`selected`)
    /// auch innen.
    func contains(_ point: CGPoint, tolerance: CGFloat = 0, selected: Bool = false) -> Bool {
        if let ink {
            if selected, let bounds = inkBounds, bounds.insetBy(dx: -tolerance, dy: -tolerance).contains(point) {
                return true
            }
            return ink.contains { stroke in
                let reach = max(stroke.width, stroke.height, 1) / 2 + tolerance
                if stroke.points.count == 1, let only = stroke.points.first {
                    return hypot(only.location.x - point.x, only.location.y - point.y) <= reach
                }
                let path = CGMutablePath()
                path.addLines(between: stroke.points.map(\.location))
                return path.copy(strokingWithWidth: reach * 2, lineCap: .round, lineJoin: .round, miterLimit: 1)
                    .contains(point)
            }
        }
        guard let geometry else { return corners.contains { $0.contains(point, tolerance: tolerance) } }
        switch type {
        case .note, .textbox:
            return geometry.bounds().insetBy(dx: -tolerance, dy: -tolerance).contains(point)
        default:
            let path = MarkupLayer.shapePath(type: type, geometry: geometry, lineWidth: lineWidth ?? 2)
            if selected, geometry.bounds().insetBy(dx: -tolerance, dy: -tolerance).contains(point) { return true }
            let wide = path.copy(
                strokingWithWidth: (lineWidth ?? 2) + tolerance * 2, lineCap: .round, lineJoin: .round, miterLimit: 1)
            return wide.contains(point)
        }
    }

    /// Wo das Notizsymbol steht: oben rechts am letzten Viereck, an einer Form und an der
    /// Freihand oben rechts.
    var end: CGPoint? {
        if let bounds = inkBounds { return CGPoint(x: bounds.maxX, y: bounds.minY) }
        guard let geometry else { return corners.last?.topRight }
        let bounds = geometry.bounds()
        return CGPoint(x: bounds.maxX, y: bounds.minY)
    }
}

/// Ein Lesezeichen einer ganzen Seite (docs/app.md, Abschnitt „Annotationsliste und
/// Lesezeichen“).
struct BookmarkItem: Equatable, Identifiable, Sendable {
    /// Kennung der Annotation (`urn:uuid:`).
    let id: String
    /// Seite ab 0.
    let page: Int
    /// Name; leer, wenn die Annotation keinen hat (dann zeigt die App die Seite).
    var name: String
    /// Zeit der letzten Änderung, sonst des Anlegens.
    var time: Date?
    let author: String?
    let own: Bool
    var tags: [String] = []
    /// Zeit des Anlegens: ordnet mehrere Lesezeichen einer Seite wie der Kern, auch nach
    /// einem Umbenennen.
    var created: Date? = nil

    /// Der Name, wie die App ihn zeigt: ohne Namen „Seite N“.
    var title: String {
        name.isEmpty ? String(localized: "Seite \(page + 1)") : name
    }
}

/// Ein neues Lesezeichen und was es wieder entfernt.
struct NewBookmark: Sendable {
    let item: BookmarkItem
    let undo: (any MarkupUndoStep)?
}

/// Art einer Annotation, wie die Liste sie zusammenfasst (wie `KindGroup` im Kern).
enum AnnotationKind: CaseIterable, Hashable, Sendable {
    case highlight
    case underline
    case strikeout
    case squiggly
    case note
    case textbox
    /// Rechteck, Ellipse, Linie und Pfeil.
    case shape
    case ink
    case bookmark
    /// Arten einer neueren Version.
    case other

    /// Die Gruppe einer Markierung der Art `type`.
    init(_ type: MarkupType) {
        switch type {
        case .highlight: self = .highlight
        case .underline: self = .underline
        case .strikeout: self = .strikeout
        case .squiggly: self = .squiggly
        case .note: self = .note
        case .textbox: self = .textbox
        case .rect, .ellipse, .line, .arrow: self = .shape
        case .ink: self = .ink
        case .other: self = .other
        }
    }

    /// Name in Filter und Liste.
    var title: String {
        switch self {
        case .highlight: String(localized: "Hervorheben")
        case .underline: String(localized: "Unterstreichen")
        case .strikeout: String(localized: "Durchstreichen")
        case .squiggly: String(localized: "Wellenlinie")
        case .note: String(localized: "Notiz")
        case .textbox: String(localized: "Textfeld")
        case .shape: String(localized: "Form")
        case .ink: String(localized: "Freihand")
        case .bookmark: String(localized: "Lesezeichen")
        case .other: String(localized: "Andere")
        }
    }
}

/// Autor einer Annotation, wie die Liste ihn nennt (wie `AuthorKey` im Kern).
enum AnnotationAuthor: Hashable, Sendable {
    /// Auf diesem Gerät angelegt, welchen Namen sie auch trägt.
    case own
    /// Auf einem anderen Gerät mit diesem Namen angelegt.
    case named(String)
    /// Auf einem anderen Gerät ohne Namen angelegt.
    case unnamed

    init(own: Bool, name: String?) {
        let name = name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if own {
            self = .own
        } else if name.isEmpty {
            self = .unnamed
        } else {
            self = .named(name)
        }
    }

    /// Name in Filter und Liste.
    var title: String {
        switch self {
        case .own: String(localized: "Ich")
        case .named(let name): name
        case .unnamed: String(localized: "Anderes Gerät")
        }
    }
}

/// Eine Annotation, soweit die Filter der Liste sie ansehen.
struct AnnotationEntry: Equatable, Sendable {
    let id: String
    let kind: AnnotationKind
    /// `#RRGGBB`; nil für ein Lesezeichen.
    let color: String?
    let tags: [String]
    let author: AnnotationAuthor
}

/// Die gewählten Werte der Filter der Liste: innerhalb eines Filters „oder“, zwischen den
/// Filtern „und“; ein leerer Filter schränkt nicht ein.
struct AnnotationFilter: Equatable, Sendable {
    var kinds: Set<AnnotationKind> = []
    /// Farben in Großschreibung (`#RRGGBB`).
    var colors: Set<String> = []
    var tags: Set<String> = []
    var authors: Set<AnnotationAuthor> = []

    var isEmpty: Bool { kinds.isEmpty && colors.isEmpty && tags.isEmpty && authors.isEmpty }
}

/// Ein Wert eines Filters und die Zahl der Annotationen damit, über alle gezählt.
struct AnnotationCount<Value: Hashable & Sendable>: Equatable, Sendable {
    let value: Value
    let count: Int
}

/// Was die Filter ergeben: die sichtbaren Annotationen in ihrer Reihenfolge und die Werte
/// jedes Filters, die vorkommen.
struct AnnotationListResult: Equatable, Sendable {
    var visible: [String] = []
    var kinds: [AnnotationCount<AnnotationKind>] = []
    /// Farben in Großschreibung, die der Bibliothek zuerst in ihrer Reihenfolge.
    var colors: [AnnotationCount<String>] = []
    var tags: [AnnotationCount<String>] = []
    var authors: [AnnotationCount<AnnotationAuthor>] = []
}

/// Eine Farbe der Bibliothek mit ihrer Bedeutung.
struct MarkupColor: Equatable, Hashable, Identifiable, Sendable {
    /// `#RRGGBB`.
    let hex: String
    var meaning: String?

    var id: String { hex.uppercased() }

    /// Die Farbe für die Ebenen; Grau für einen Wert, der kein `#RRGGBB` ist.
    var cgColor: CGColor { Self.cgColor(hex: hex) }

    static func cgColor(hex: String) -> CGColor {
        let digits = hex.hasPrefix("#") ? String(hex.dropFirst()) : hex
        guard digits.count == 6, let value = UInt32(digits, radix: 16) else {
            return CGColor(srgbRed: 0.5, green: 0.5, blue: 0.5, alpha: 1)
        }
        return CGColor(
            srgbRed: CGFloat((value >> 16) & 0xFF) / 255, green: CGFloat((value >> 8) & 0xFF) / 255,
            blue: CGFloat(value & 0xFF) / 255, alpha: 1)
    }

    /// Farben einer neuen Bibliothek: Gelb wichtig, Grün Definition, Blau Frage, Rot
    /// Widerspruch, Violett ohne Bedeutung (docs/datenkonzept.md, Abschnitt 3).
    static var defaults: [MarkupColor] {
        [
            MarkupColor(hex: "#FFD60A", meaning: String(localized: "Wichtig")),
            MarkupColor(hex: "#30D158", meaning: String(localized: "Definition")),
            MarkupColor(hex: "#0A84FF", meaning: String(localized: "Frage")),
            MarkupColor(hex: "#FF453A", meaning: String(localized: "Widerspruch")),
            MarkupColor(hex: "#BF5AF2", meaning: nil),
        ]
    }

    /// Name der Farbe für die Bedienung ohne Sicht.
    var name: String {
        switch id {
        case "#FFD60A": String(localized: "Gelb")
        case "#30D158": String(localized: "Grün")
        case "#0A84FF": String(localized: "Blau")
        case "#FF453A": String(localized: "Rot")
        case "#BF5AF2": String(localized: "Violett")
        default: hex
        }
    }
}

/// Eine Auswahl im Text einer Seite.
struct TextSelection: Equatable, Sendable {
    let page: Int
    /// Wo die Auswahl begann und wo sie gerade endet, als Grenzen zwischen Zeichen.
    var anchor: Int
    var focus: Int
    /// Rechtecke der Auswahl in Punkten der Seite, eins je Zeile; leer die Einfügestelle der
    /// Tastatur, wenn sie zu sehen ist.
    var rects: [CGRect] = []

    var range: Range<Int> { min(anchor, focus)..<max(anchor, focus) }
    var isEmpty: Bool { anchor == focus }
}

/// Was eine offene Datei für die Markierungen ist.
enum MarkupDocumentState: Equatable, Sendable {
    /// Ein Dokument der Bibliothek.
    case document
    /// Noch kein Dokument; es wird eins mit der ersten Markierung.
    case unknown
    /// Kopie eines Dokuments, dessen Original noch an seinem Ort liegt.
    case copy
    /// Passt zu mehreren Dokumenten der Bibliothek; der Nutzer wählt eins (#164).
    case ambiguous
}

/// Ein Dokument, das eine mehrdeutige Datei sein kann (#164).
struct MarkupCandidate: Equatable, Identifiable, Sendable {
    /// Kennung des Dokuments (`urn:uuid:`).
    let id: String
    /// Pfad in der Bibliothek.
    let path: String
    /// Seiten seiner Fassung, wenn bekannt.
    let pages: Int?
    /// Annotationen außerhalb des Papierkorbs.
    let annotations: Int
    /// Eine Datei des Dokuments liegt noch an ihrem Ort: Wählen macht diese Datei zur Kopie.
    let present: Bool
}

/// Wo eine Datei ihre Markierungen hat (#164, docs/app.md, Abschnitt „Bibliothek und Dokument“).
enum MarkupPlace: Equatable, Sendable {
    /// In der Bibliothek `id`, am Pfad `path` darin.
    case library(id: String, path: String)
    /// Außerhalb jeder Bibliothek: in der Ablage für Einzeldateien im Datenordner der App.
    case single(URL)
    /// In einer Bibliothek, die gerade nicht erreichbar ist: kein Markieren, bis sie es wieder
    /// ist, sonst landeten die Markierungen in der Ablage für Einzeldateien.
    case unreachable
}

/// Fehler der Markierungen.
enum MarkupFailure: Error, Equatable, Sendable {
    /// Eine Datei der Bibliothek liegt noch nicht auf dem Gerät; das Laden ist angestoßen.
    case notDownloaded
    /// Die Datei kann noch keine Markierungen bekommen (Kopie, mehrdeutig).
    case notMarkable
    /// Die Markierung gibt es nicht mehr.
    case unknownMarkup
    /// In der Auswahl steht kein gezeichnetes Zeichen.
    case emptySelection
    /// Die Bibliothek stammt aus einer neueren Version des Formats und ist nur zum Lesen offen
    /// (#158); nichts wurde geschrieben.
    case readOnly
    /// Die Bibliothek hat auf diesem Gerät noch keine Kennung (`library.json` nicht angekommen
    /// oder verloren, #193): Ihre Vorgaben wie die Farbbedeutungen warten darauf.
    case noLibraryId
    /// Der Ordner der Bibliothek ist nicht erreichbar (ausgehängt, weggezogen, #238); nichts
    /// wurde geschrieben, die Gerätekennung bleibt.
    case unreachable
    /// Beim Zurückspielen einer Sicherung fehlt `library.json` oder nennt eine andere Kennung
    /// als beim Öffnen (#255): Die Bibliothek muss neu geöffnet werden.
    case libraryChanged
    /// Das PDF ist signiert: nie ins Original, als Kopie nur nach Bestätigung (#48).
    case signed
    /// Ins Original schreibt ein anderes Gerät der Bibliothek (#48); nichts wurde geschrieben.
    case notEmbedDevice
    /// Die Datei hat sich seit dem Öffnen geändert; nichts wurde geschrieben (#47).
    case fileChanged
    /// Jeder andere Fehler, mit dem Text des Kerns.
    case failed(String)

    /// Meldung für den Nutzer.
    var message: String {
        switch self {
        case .notDownloaded: String(localized: "Eine Datei der Bibliothek wird noch geladen. Versuche es gleich noch einmal.")
        case .notMarkable: String(localized: "Diese Datei kann noch keine Markierungen bekommen.")
        case .unknownMarkup: String(localized: "Die Markierung gibt es nicht mehr.")
        case .emptySelection: String(localized: "In der Auswahl steht kein Text.")
        case .readOnly:
            String(
                localized:
                    "Diese Bibliothek stammt aus einer neueren Version von Amiscara Annotate. Markierungen lassen sich ansehen, aber erst nach einem Update ändern."
            )
        case .noLibraryId:
            String(
                localized:
                    "Die Kennung dieser Bibliothek ist auf diesem Gerät noch nicht angekommen. Farbbedeutungen ändern und Geräte entfernen geht erst danach; in der Ansicht „Sync“ lässt sie sich neu anlegen."
            )
        case .unreachable: String(localized: "Die Bibliothek dieser Datei ist nicht erreichbar.")
        case .libraryChanged:
            String(
                localized:
                    "Die Kennung der Bibliothek hat sich seit dem Öffnen geändert. Starte die App neu und versuche es dann noch einmal."
            )
        case .signed:
            String(localized: "Das PDF ist signiert: Ins Original schreibt die App nicht, eine Kopie bricht die Signatur.")
        case .notEmbedDevice:
            String(localized: "Ins Original schreibt ein anderes Gerät dieser Bibliothek. Exportiere eine Kopie.")
        case .fileChanged:
            String(localized: "Die Datei hat sich seit dem Öffnen geändert. Öffne sie neu und versuche es noch einmal.")
        case .failed(let detail): String(localized: "Die Markierung ließ sich nicht speichern: \(detail)")
        }
    }
}

/// Was eine Änderung zurücknimmt; in der App `CoreUndoStep`, in den Tests eine Attrappe. Der
/// Kern rechnet den Schritt, der Verlauf ist der des Fensters (docs/app.md, Abschnitt
/// „Werkzeugleiste, Palette und Rückgängig“).
protocol MarkupUndoStep: AnyObject, Sendable {}

/// Eine neue Annotation und was sie wieder löscht.
struct NewMarkup: Sendable {
    let item: MarkupItem
    let undo: (any MarkupUndoStep)?
}

/// Was das Anwenden eines Schritts bewirkt hat.
enum MarkupUndoResult: Sendable {
    /// Geschrieben; `redo` nimmt ihn wieder zurück.
    case done(redo: (any MarkupUndoStep)?)
    /// Die Annotation hat sich inzwischen geändert oder ist gelöscht: nichts geschrieben. `here`,
    /// wenn das nur auf diesem Gerät geschah (ein anderes Fenster, ein Textfeld, das mit seinem
    /// Text wuchs, wo Widerrufen das Wachsen nicht heraushalten kann), sonst hat ein anderes
    /// Gerät sie geändert.
    case outdated(here: Bool)
}

/// Eine offene Datei, wie die Markierungen sie kennen; in der App `CoreMarkupDocument`.
protocol MarkupDocumentRef: AnyObject, Sendable {
    var state: MarkupDocumentState { get }
}

/// Die Markierungen einer Bibliothek; in der App `CoreMarkupStore`, in den Tests eine
/// Attrappe. Jeder Aufruf läuft außerhalb des Main Actors, jede Änderung steht danach im Log.
protocol MarkupStore: AnyObject, Sendable {
    /// Welche Datei der Bibliothek am Pfad `path` (relativ zur Bibliothek) liegt; liest sie.
    func identify(path: String) async throws(MarkupFailure) -> any MarkupDocumentRef
    /// Welches Dokument die Datei `file` außerhalb jeder Bibliothek ist; nur für die Ablage
    /// für Einzeldateien (#164). Liest nur die Datei.
    func identify(file: URL) async throws(MarkupFailure) -> any MarkupDocumentRef
    /// Die Dokumente, die eine mehrdeutige Datei sein kann; leer für jede andere (#164).
    func candidates(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> [MarkupCandidate]
    /// Macht die mehrdeutige Datei `ref` zum Dokument `candidate` (Kennung), mit nil zu einem
    /// neuen; danach ist `ref` ein Dokument oder eine Kopie (#164).
    func choose(_ candidate: String?, in ref: any MarkupDocumentRef) async throws(MarkupFailure)
    /// Die Markierungen der Datei `ref`, offen als `document`.
    func markups(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> [MarkupItem]
    /// Markiert die Zeichen `range` der Seite `page`.
    func create(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, range: Range<Int>,
        type: MarkupType, color: String
    ) async throws(MarkupFailure) -> NewMarkup
    /// Ändert Art und Farbe; der Schritt nimmt es zurück, wie bei jedem Schreiben unten.
    @discardableResult
    func setStyle(_ id: String, type: MarkupType, color: String) async throws(MarkupFailure)
        -> (any MarkupUndoStep)?
    /// Setzt die Notiz (leer entfernt sie) und verwirft die anderen Fassungen `dropping`.
    func setNote(_ id: String, text: String?, dropping: [String]) async throws(MarkupFailure)
    /// Wie `setNote`, aber im Thread des Aufrufers und erst zurück, wenn die Notiz im Log
    /// steht: beim Beenden der App, wenn nichts mehr warten kann. Ein Fehler steht im Log.
    func setNoteNow(_ id: String, text: String?)
    /// Legt eine Notiz, ein Textfeld oder eine Form an `geometry` der Seite `page` an; Notiz
    /// und Textfeld brauchen einen Text (docs/app.md, Abschnitt „Notizen, Textfelder und Formen“).
    /// `width` ist die Linienbreite einer Form in PDF-Punkten, ohne 2.
    func createShape(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, type: MarkupType,
        geometry: ShapeGeometry, color: String, text: String?, width: CGFloat?
    ) async throws(MarkupFailure) -> NewMarkup
    /// Verschiebt eine Notiz, ein Textfeld oder eine Form oder ändert ihre Größe.
    @discardableResult
    func setGeometry(_ id: String, document: any OpenedDocument, geometry: ShapeGeometry) async throws(MarkupFailure)
        -> (any MarkupUndoStep)?
    /// Gibt einer Form mit Linie die Breite `width` in PDF-Punkten.
    @discardableResult
    func setWidth(_ id: String, width: CGFloat) async throws(MarkupFailure) -> (any MarkupUndoStep)?
    /// Setzt den Text eines Textfelds (nicht leer) und, wenn angegeben, seine Lage.
    func setText(_ id: String, document: any OpenedDocument, text: String, geometry: ShapeGeometry?)
        async throws(MarkupFailure)
    /// Wie `setText` im Thread des Aufrufers, beim Beenden der App; ein Fehler steht im Log.
    func setTextNow(_ id: String, document: any OpenedDocument, text: String, geometry: ShapeGeometry?)
    /// Legt einen Strich der Freihand auf der Seite `page` an (docs/app.md, Abschnitt „Freihand“).
    func createInk(
        in ref: any MarkupDocumentRef, document: any OpenedDocument, page: Int, tool: InkTool, color: String,
        strokes: [InkStroke]
    ) async throws(MarkupFailure) -> NewMarkup
    /// Verschiebt die Freihand `id` um `delta` Punkte der Seite; der Kern hält sie auf der Seite.
    @discardableResult
    func moveInk(_ id: String, document: any OpenedDocument, by delta: CGSize) async throws(MarkupFailure)
        -> (any MarkupUndoStep)?
    /// Zeichnet die Freihand `id` mit einer anderen Stiftart.
    @discardableResult
    func setInkTool(_ id: String, tool: InkTool) async throws(MarkupFailure) -> (any MarkupUndoStep)?
    @discardableResult
    func delete(_ id: String) async throws(MarkupFailure) -> (any MarkupUndoStep)?
    /// Löscht alle lebenden unter `ids` als einen Schritt (ein Zug des Radierers); nil, wenn
    /// keine mehr lebte.
    @discardableResult
    func deleteAll(_ ids: [String]) async throws(MarkupFailure) -> (any MarkupUndoStep)?
    /// Wendet einen Schritt als neue Änderung im eigenen Log an.
    func apply(_ step: any MarkupUndoStep) async throws(MarkupFailure) -> MarkupUndoResult
    /// Kennung der Bibliothek aus `library.json` (UUID), wie Links sie nennen; nil, solange
    /// sie keine hat (#45).
    func libraryUUID() async -> String?
    /// Pfad des Dokuments `doc` (UUID) in der Bibliothek, auch über eine zusammengelegte
    /// Kennung; nil für ein unbekanntes oder gelöschtes (#45).
    func documentPath(_ doc: String) async throws(MarkupFailure) -> String?
    /// Farben der Bibliothek mit Bedeutung; ab Werk, wenn sie sich nicht lesen lassen.
    func colors() async -> [MarkupColor]
    /// Wie `colors()`, mit dem Fehler beim Lesen: für das Ändern.
    func storedColors() async throws(MarkupFailure) -> [MarkupColor]
    func setColors(_ colors: [MarkupColor]) async throws(MarkupFailure)
    /// Übernimmt eine Kopie als eigenes Dokument; danach ist `ref` ein Dokument.
    func adoptCopy(_ ref: any MarkupDocumentRef) async throws(MarkupFailure)
    /// Schreibt die Lesestelle `place` dieses Geräts in der Datei `ref` als Lesestelle über
    /// alle Geräte (#40, docs/app.md, Abschnitt „Lesestelle“), wenn der Kern es verlangt:
    /// erst jenseits der ersten Seite, dann bei neuer Seite, mit `final` (Verlassen des
    /// Dokuments) auch bei verschobener Stelle oder anderer Ansicht. true, wenn geschrieben.
    /// Ohne `moved` ist es die Stelle beim Öffnen; der Kern schreibt sie dann nur beim
    /// Verlassen und nur, solange kein Gerät eine Lesestelle des Dokuments hat.
    func setReading(in ref: any MarkupDocumentRef, place: ReadingPlace, final: Bool, moved: Bool)
        async throws(MarkupFailure) -> Bool
    /// Wie `setReading` mit `final`, im Thread des Aufrufers und erst zurück, wenn die Zeile im
    /// Log steht: wenn die App in den Hintergrund geht oder endet. Ein Fehler steht im Log.
    func setReadingNow(in ref: any MarkupDocumentRef, place: ReadingPlace, moved: Bool)
    /// Die jüngste Lesestelle der Datei `ref` über alle Geräte; nil ohne. Schreibt nichts.
    func readingNews(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> SyncedReadingPlace?
    /// Verankert die Markierungen von `ref` in `document` neu (#37): schreibt gefundene Stellen
    /// als Anker dieser Fassung und nennt die verwaisten (docs/app.md, Abschnitt „Neue Fassung“).
    func reanchor(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> ReanchorSummary
    /// Setzt die verwaiste Markierung `id` auf die Zeichen `range` der Seite `page`: Zitat und
    /// Seite werden die neue Stelle, ohne Schritt zum Zurücknehmen.
    func placeOrphan(
        _ id: String, of ref: any MarkupDocumentRef, in document: any OpenedDocument, page: Int, range: Range<Int>
    ) async throws(MarkupFailure)
    /// Behält die verwaiste Markierung `id` als freie Notiz auf der Seite, auf der sie lag, mit
    /// Zitat und bisheriger Notiz als Text (#221); der Schritt nimmt das zurück, danach ist sie
    /// wieder verwaist.
    @discardableResult
    func keepOrphanAsNote(_ id: String, of ref: any MarkupDocumentRef, in document: any OpenedDocument)
        async throws(MarkupFailure) -> (any MarkupUndoStep)?
    /// Übernimmt die Annotationen, die schon im PDF stehen, und blendet ihre Originale in
    /// `document` aus, nur im Speicher (Datenkonzept 5.4, docs/app.md, Abschnitt „Annotationen
    /// aus dem PDF“). Eine unbekannte Datei wird nur angemeldet, wenn etwas übernommen wird; die
    /// Datei selbst bleibt unverändert. Gibt zurück, wie viele Originale jetzt ausgeblendet sind.
    func importPDF(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> Int
    /// Die Lesezeichen der Datei `ref`, nach Seite.
    func bookmarks(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> [BookmarkItem]
    /// Setzt ein Lesezeichen namens `name` (nicht leer) auf die Seite `page`.
    func createBookmark(in ref: any MarkupDocumentRef, page: Int, name: String) async throws(MarkupFailure)
        -> NewBookmark
    /// Benennt das Lesezeichen `id` um; nil, wenn der Name gleich bleibt.
    @discardableResult
    func renameBookmark(_ id: String, name: String) async throws(MarkupFailure) -> (any MarkupUndoStep)?
    /// Gibt der Annotation `id` den Tag `tag` (wie `normalizeTag` ihn lässt); nil, wenn sie ihn
    /// schon hat (docs/app.md, Abschnitt „Annotationsliste und Lesezeichen“).
    @discardableResult
    func addTag(_ id: String, tag: String) async throws(MarkupFailure) -> (any MarkupUndoStep)?
    /// Nimmt der Annotation `id` den Tag `tag`; nil, wenn sie ihn nicht hat.
    @discardableResult
    func removeTag(_ id: String, tag: String) async throws(MarkupFailure) -> (any MarkupUndoStep)?
    /// `input` als Tag: ohne Leerraum am Rand und führendes #, in der Schreibung eines Tags
    /// aus `known`, der nur in Groß- und Kleinschreibung abweicht; nil, wenn nichts bleibt.
    func normalizeTag(_ input: String, known: [String]) -> String?
    /// Filtert `entries` nach `filter` und zählt die Werte jedes Filters über alle;
    /// `palette` ordnet die Farben.
    func filterList(_ entries: [AnnotationEntry], filter: AnnotationFilter, palette: [String])
        -> AnnotationListResult
    /// Liest neue Zeilen aller Geräte ein; nil bei einem Fehler, der nur im Log steht.
    func refresh() async -> MarkupRefreshResult?
    /// Geräte, Hinweise und Zeilen in Quarantäne für die Ansicht „Sync“ (#36); schreibt nichts.
    func syncStatus() async throws(MarkupFailure) -> SyncSnapshot
    /// Blendet das Gerät `device` (Kennung) in der Ansicht „Sync“ auf diesem Gerät aus, bis
    /// es wieder etwas liefert.
    func removeDevice(_ device: String) async throws(MarkupFailure)
    /// Legt `library.json` mit einer neuen Kennung an, solange die Bibliothek keine hat, auf
    /// Wunsch des Nutzers (#193); true, wenn dieser Aufruf sie angelegt hat.
    func createLibrary() async throws(MarkupFailure) -> Bool
    /// Die täglichen Sicherungen dieser Bibliothek, neuester Tag zuerst (#255): die ihrer
    /// Kennung und die der Kennung vor einem verlorenen Begleitordner.
    func backups() async throws(MarkupFailure) -> [LibraryBackup]
    /// Spielt die Sicherung unter `path` (aus `backups()`) in diese Bibliothek zurück (#255).
    func restoreBackup(path: String) async throws(MarkupFailure) -> RestoredBackup
    /// Der Ordner der Bibliothek liegt jetzt an `root` (umbenannt oder verschoben).
    func setRoot(_ root: URL)
}

/// Eine tägliche Sicherung einer Bibliothek im Datenordner der App (#255).
struct LibraryBackup: Equatable, Identifiable, Sendable {
    /// Tag der Sicherung, `jjjj-mm-tt` in UTC.
    var date: String
    /// Kennung der Bibliothek aus `library.json`, zu der die Sicherung gehört.
    var library: String
    /// Voller Pfad der Datei.
    var path: String
    var size: UInt64
    /// Die Sicherung gehört zur Kennung vor einem verlorenen Begleitordner.
    var earlier: Bool

    var id: String { path }
}

/// Was das Lesen der Kennung einer Bibliothek ohne Öffnen ergab (#255).
enum LibraryKeyRead: Equatable, Sendable {
    /// Die Kennung aus `library.json`.
    case key(String)
    /// Kein Begleitordner: Die Bibliothek hat keine Kennung und keine Sicherung.
    case none
    /// Begleitordner da, aber `library.json` fehlt, ist nicht geladen oder nicht lesbar.
    case unknown

    /// Ergebnis für die Bibliothek unter `root`: `key` ist die vom Kern gelesene Kennung
    /// (`nil`, wenn `library.json` fehlt oder nicht lesbar ist), `dataFolder` der
    /// Begleitordner relativ zur Wurzel. Ohne Kennung zählt nur eine Bibliothek mit
    /// Begleitordner als ungeprüft.
    static func of(root: URL, key: String?, dataFolder: String) -> LibraryKeyRead {
        if let key { return .key(key) }
        let companion = root.appendingPathComponent(dataFolder, isDirectory: true)
        return FileManager.default.fileExists(atPath: companion.path) ? .unknown : .none
    }
}

/// Andere Bibliotheken der Liste, die eine Sicherung betreffen könnten (#255).
struct BackupSharing: Equatable, Sendable {
    /// Bibliotheken mit derselben Kennung.
    var shared: [String] = []
    /// Bibliotheken, deren Kennung sich nicht lesen ließ.
    var unchecked: [String] = []
}

/// Was das Zurückspielen einer Sicherung getan hat (#255).
struct RestoredBackup: Equatable, Sendable {
    /// Zurückgeschriebene Objekte.
    var written: Int
    /// Übergangene Objekte: noch bekannt, endgültig gelöscht oder nicht zurückspielbar.
    var skipped: Int
    /// Logs, die noch nicht gelesen sind; dann ist nichts geschrieben.
    var waiting: Int
    /// Die Farbbedeutungen der Sicherung gelten jetzt für die Bibliothek.
    var colors: Bool
    /// Eigene Logzeilen, die aus der Sicherung der Protokolle desselben Tags unverändert
    /// zurückkamen (#58).
    var lines: Int = 0
}

/// Was ein Abgleich der Markierungen gefunden hat (#35).
struct MarkupRefreshResult: Equatable, Sendable {
    /// Zeilen, die etwas geändert haben; nur dann zeichnen offene Dokumente neu.
    var changed: Int
    /// Logs, die noch nicht auf dem Gerät liegen; ihr Laden ist angestoßen, die App sieht
    /// kurz danach noch einmal nach.
    var evicted: Int
    /// Logs anderer Geräte, die auf eine Zeile in Übertragung warten (#36).
    var waiting: Int = 0
    /// Zeilen, die in diesem Durchlauf in Quarantäne kamen (#36).
    var quarantined: Int = 0
}

/// Eine Markierung ohne Platz in dieser Fassung der Datei (#37): ihr Text steht nicht mehr
/// darin, oder ihre Seite fehlt.
struct OrphanItem: Equatable, Identifiable, Sendable {
    enum Reason: Equatable, Sendable {
        /// Der Text steht nicht in dieser Fassung; vielleicht gibt es eine ähnliche Stelle.
        case notFound
        /// Eine Notiz, Form, Freihand oder ein Lesezeichen auf einer Seite, die fehlt.
        case pageMissing
    }

    /// Eine ähnliche Stelle zum Bestätigen.
    struct Suggestion: Equatable, Sendable {
        /// Seite ab 0.
        let page: Int
        /// Zeichen des Seitentexts.
        let chars: Range<Int>
        let corners: [MarkupCorners]
        /// Der Text dort.
        let text: String
        /// Übereinstimmung von 0,8 bis 1.
        let similarity: Double
    }

    /// Kennung der Annotation (`urn:uuid:`).
    let id: String
    let type: MarkupType
    /// Farbe als `#RRGGBB`.
    let color: String
    /// Der markierte Text; nil ohne Text.
    let quote: String?
    /// Seite ab 0, auf der sie vorher lag.
    let page: Int
    /// Ob sie eine Notiz hat.
    let note: Bool
    let reason: Reason
    let suggestion: Suggestion?
}

/// Die jüngste Lesestelle eines Dokuments über alle Geräte (#40); eigener Typ, weil der
/// erzeugte `ReadingNews` heißt.
struct SyncedReadingPlace: Equatable, Sendable {
    /// Seite, Index ab 0.
    var page: Int
    /// Vordere Kante in der Seite, 0 bis 1, entlang der Achse von `mode`.
    var offset: CGFloat
    /// Ansicht dort; nil für eine Ansicht einer neueren Version.
    var mode: ViewMode?
    /// Kennung des Geräts, das sie geschrieben hat.
    var device: String
    /// Ob das dieses Gerät ist.
    var own: Bool
    /// Name des Geräts nach seinem System („Mac“, „iPad“).
    var deviceName: String
    /// Wann sie geschrieben wurde, Millisekunden seit 1970.
    var timeMs: UInt64
}

/// Was das Neu-Verankern gefunden hat (#37).
struct ReanchorSummary: Equatable, Sendable {
    /// Markierungen an Text des Dokuments.
    var total: Int
    /// Davon mit Platz in dieser Fassung.
    var found: Int
    /// Davon in diesem Durchlauf neu verankert.
    var anchored: Int
    var orphans: [OrphanItem]
    /// Die Datei ist eine neue Fassung ihres Dokuments.
    var newVersion: Bool
    /// Seiten der Fassung davor, wenn das Dokument diese noch nicht kannte.
    var pagesBefore: Int?
    var pagesNow: Int
}

/// Die Bibliotheken der App für die Markierungen; in der App `LibraryModel`.
@MainActor
protocol MarkupLibraries: AnyObject {
    /// Wo `url` seine Markierungen hat (#164).
    func markupPlace(of url: URL) -> MarkupPlace
    /// Die Markierungen des Orts `place`, ein Store je Bibliothek und einer für alle
    /// Einzeldateien. Ohne Begleitordner nil, außer mit `create`: dann legt die erste
    /// Markierung ihn an. Für `.unreachable` ein Fehler.
    func markupStore(for place: MarkupPlace, create: Bool) async throws(MarkupFailure) -> (any MarkupStore)?
    /// Ein Rückgängig hat Markierungen geändert: alle offenen Dokumente zeigen sie neu.
    func markupsChanged()
    /// Wohin ein Link aus dem Export führt (#45).
    func resolve(_ link: AnnotationLink) async -> AnnotationLinkTarget
}

extension MarkupLibraries {
    /// Ohne Bibliotheken kennt das Gerät keine.
    func resolve(_ link: AnnotationLink) async -> AnnotationLinkTarget { .unknownLibrary }
}

/// Ein Link `amiscara-annotate://open?lib=…&doc=…&page=…&annot=…` aus dem Export (#45,
/// Datenkonzept 12); Kennungen als UUID in Kleinbuchstaben.
struct AnnotationLink: Equatable, Sendable {
    static let scheme = "amiscara-annotate"

    let lib: String?
    let doc: String
    /// Seite ab 1.
    let page: Int?
    let annot: String?
}

/// Wohin ein Link führt.
enum AnnotationLinkTarget: Equatable, Sendable {
    /// Die Datei des Dokuments, dazu Annotation und Seite (ab 1) aus dem Link.
    case document(URL, annot: String?, page: Int?)
    /// Die Bibliothek ist auf diesem Gerät nicht eingerichtet.
    case unknownLibrary
    /// Die Bibliothek `name` kennt das Dokument nicht mehr, oder seine Datei fehlt.
    case missingDocument(String)
    /// Die Bibliothek `name` ist gerade nicht erreichbar.
    case unreachable(String)
    /// Das Dokument liegt in keiner Bibliothek, sondern war eine Einzeldatei.
    case single
    /// Seine Datei wird aus iCloud geladen und ist noch nicht da (Bibliothek `name`).
    case downloading(String)
    /// Lesen oder Laden scheiterte, mit Meldung.
    case failed(String)
}

/// Eine Zeile des Seitentexts, zum Vorlesen und für die Auswahl mit der Tastatur
/// (docs/barrierefreiheit.md).
struct PageTextLine: Equatable, Sendable {
    /// Zeichen des Seitentexts; Leerraum am Zeilenende gehört zur Zeile.
    let range: Range<Int>
    /// Rechteck in Punkten der Seite, oben links 0.
    let rect: CGRect
    /// Genau ein Unicode-Skalarwert je Zeichen, Leerraum als Leerzeichen.
    let text: String
    /// Linke und rechte Kante je Zeichen, also zwei Werte je Zeichen.
    let edges: [CGFloat]

    /// Ob nur Leerraum darin steht.
    var isBlank: Bool { text.allSatisfy(\.isWhitespace) }

    /// Ende ohne den Leerraum am Zeilenende.
    var writtenEnd: Int {
        range.upperBound - text.unicodeScalars.reversed().prefix { $0.properties.isWhitespace }.count
    }
}

/// Ein Dokument, in dessen Text sich auswählen lässt; in der App `CoreDocument`.
protocol TextSelecting: AnyObject, Sendable {
    /// Grenze zwischen zwei Zeichen an `point` der Seite `page` (Punkte der Seite) oder am
    /// nächsten Zeichen höchstens `tolerance` daneben; nil ohne Text dort.
    func textPosition(page: Int, at point: CGPoint, tolerance: CGFloat) async -> Int?
    /// Der Text der Zeichen `range` mit vereinheitlichtem Leerraum, zum Kopieren.
    func selectionText(page: Int, range: Range<Int>) async -> String
    /// Die Zeilen der Seite `page` in Lesereihenfolge; sie decken den ganzen Text ab. Leer
    /// ohne Text und bei einem Fehler.
    func pageLines(page: Int) async -> [PageTextLine]
    /// Das nächste Zeichen nach oder vor `index`; Leerraum am Stück ist ein Schritt.
    func charBoundary(page: Int, index: Int, forward: Bool) async -> Int
    /// Das Ende des nächsten oder der Anfang des vorigen Worts.
    func wordBoundary(page: Int, index: Int, forward: Bool) async -> Int
    /// Die Stelle eine Zeile darunter oder darüber, nahe `x` (vom Schritt davor), und das
    /// `x` für den nächsten Schritt; nil am Rand der Seite.
    func lineNeighbor(page: Int, index: Int, down: Bool, x: CGFloat?) async -> (index: Int, x: CGFloat)?
    /// Ob das PDF das Kopieren seines Texts erlaubt; false, wenn sich das Recht nicht lesen
    /// lässt (#284).
    func copyAllowed() async -> Bool
}
