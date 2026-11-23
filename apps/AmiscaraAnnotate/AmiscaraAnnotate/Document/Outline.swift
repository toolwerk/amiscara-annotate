// Inhaltsverzeichnis aus der Gliederung des PDFs (den „Lesezeichen“ des PDFs), ohne Typen
// des Kerns, damit Tests und der Stift-Spike es ohne FFI sehen (docs/app.md, Abschnitt
// „Seitenleiste“).
import CoreGraphics

/// Ein Eintrag der Gliederung, wie der Kern ihn flach in Lesereihenfolge liefert.
struct OutlineItem: Identifiable, Hashable, Sendable {
    /// Stelle in der flachen Liste.
    let id: Int
    /// Titel, leer, wenn das PDF keinen hat.
    let title: String
    /// Tiefe im Baum, 0 für die obersten Einträge.
    let level: Int
    /// Zielseite ab 0, nil, wenn der Eintrag nirgends im Dokument hinführt.
    let page: Int?
    /// Oberkante des Ziels in Punkten der Seite, nil für den Seitenanfang.
    let top: CGFloat?
}

/// Ein Knoten des Baums für die Anzeige; `children` ist nil ohne Kinder.
struct OutlineNode: Identifiable, Hashable, Sendable {
    let item: OutlineItem
    let children: [OutlineNode]?

    var id: Int { item.id }
}

/// Die Gliederung eines Dokuments: flach und als Baum.
struct Outline: Equatable, Sendable {
    /// Alle Einträge in Lesereihenfolge.
    let items: [OutlineItem]
    /// Die obersten Knoten des Baums.
    let roots: [OutlineNode]
    /// Eltern je Eintrag, die obersten fehlen.
    private let parents: [Int: Int]

    var isEmpty: Bool { items.isEmpty }

    /// Baut den Baum aus der flachen Liste: ein Eintrag ist Kind des letzten davor mit
    /// kleinerer Ebene. Springt die Ebene um mehr als eins, hängt er am letzten Eintrag.
    init(_ items: [OutlineItem]) {
        self.items = items
        final class Builder {
            let item: OutlineItem
            var children: [Builder] = []
            init(_ item: OutlineItem) { self.item = item }
            func node() -> OutlineNode {
                OutlineNode(item: item, children: children.isEmpty ? nil : children.map { $0.node() })
            }
        }
        var roots: [Builder] = []
        var stack: [Builder] = []
        var parents: [Int: Int] = [:]
        for item in items {
            while let last = stack.last, last.item.level >= item.level { stack.removeLast() }
            let builder = Builder(item)
            if let parent = stack.last {
                parent.children.append(builder)
                parents[item.id] = parent.item.id
            } else {
                roots.append(builder)
            }
            stack.append(builder)
        }
        self.roots = roots.map { $0.node() }
        self.parents = parents
    }

    /// Der Abschnitt, in dem `page` liegt: der letzte Eintrag in Lesereihenfolge, dessen
    /// Ziel auf oder vor der Seite liegt; nil, wenn keiner davor beginnt.
    func current(page: Int) -> OutlineItem? {
        items.last { item in item.page.map { $0 <= page } ?? false }
    }

    /// Die Vorfahren eines Eintrags, der oberste zuletzt.
    func ancestors(of id: Int) -> [Int] {
        var result: [Int] = []
        var next = parents[id]
        while let parent = next {
            result.append(parent)
            next = parents[parent]
        }
        return result
    }

    static func == (lhs: Outline, rhs: Outline) -> Bool { lhs.items == rhs.items }
}
