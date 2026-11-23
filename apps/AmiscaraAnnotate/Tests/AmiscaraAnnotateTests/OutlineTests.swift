import CoreGraphics
import XCTest

final class OutlineTests: XCTestCase {
    private func item(_ id: Int, _ title: String, level: Int, page: Int?) -> OutlineItem {
        OutlineItem(id: id, title: title, level: level, page: page, top: nil)
    }

    /// A (A.1 (A.1.a), A.2), B ohne Ziel, C; A.1.a springt von Ebene 1 auf 3.
    private var sample: Outline {
        Outline([
            item(0, "A", level: 0, page: 0),
            item(1, "A.1", level: 1, page: 1),
            item(2, "A.1.a", level: 3, page: 2),
            item(3, "A.2", level: 1, page: 3),
            item(4, "B", level: 0, page: nil),
            item(5, "C", level: 0, page: 8),
        ])
    }

    /// Kinder hängen am letzten Eintrag mit kleinerer Ebene, auch bei einem Sprung um
    /// mehr als eine Ebene; ohne Kinder ist `children` nil.
    func testTreeFromFlatList() {
        let outline = sample
        XCTAssertEqual(outline.roots.map(\.item.title), ["A", "B", "C"])
        let a = outline.roots[0]
        XCTAssertEqual(a.children?.map(\.item.title), ["A.1", "A.2"])
        XCTAssertEqual(a.children?[0].children?.map(\.item.title), ["A.1.a"])
        XCTAssertNil(a.children?[1].children)
        XCTAssertNil(outline.roots[1].children)
        XCTAssertEqual(outline.ancestors(of: 2), [1, 0])
        XCTAssertEqual(outline.ancestors(of: 5), [])
    }

    /// Aktuell ist der letzte Eintrag, dessen Ziel auf oder vor der Seite liegt; Einträge
    /// ohne Ziel zählen nicht.
    func testCurrentSection() {
        let outline = sample
        XCTAssertEqual(outline.current(page: 0)?.title, "A")
        XCTAssertEqual(outline.current(page: 2)?.title, "A.1.a")
        XCTAssertEqual(outline.current(page: 5)?.title, "A.2")
        XCTAssertEqual(outline.current(page: 100)?.title, "C")

        let late = Outline([item(0, "Kapitel", level: 0, page: 4)])
        XCTAssertNil(late.current(page: 3))
        XCTAssertTrue(Outline([]).isEmpty)
        XCTAssertTrue(Outline([]).roots.isEmpty)
    }
}
