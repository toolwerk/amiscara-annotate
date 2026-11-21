// Die Kachelansicht in SwiftUI: auf dem Mac ein NSScrollView, auf dem iPad ein
// UIScrollView, beide mit TiledDocumentLayer als Inhalt.
import SwiftUI

/// Verbindet Scroll-Ansicht und Ebenen, unabhängig von der Plattform.
@MainActor
final class CanvasController {
    let tiled = TiledDocumentLayer()
    var onPageChange: (Int) -> Void = { _ in }
    private var document: CoreDocument?
    private var lastPage: Int?

    func setDocument(_ document: CoreDocument) {
        guard document !== self.document else { return }
        self.document = document
        lastPage = nil
        tiled.setDocument(document)
    }

    /// Höhe des Dokuments bei `width`, ohne die Ebenen anzufassen.
    func contentHeight(width: CGFloat, displayScale: CGFloat) -> CGFloat {
        if let layout = tiled.layout, layout.width == width, layout.displayScale == displayScale {
            return layout.contentHeight
        }
        guard let document else { return 0 }
        return TileLayout(pageSizes: document.pageSizes, width: width, displayScale: displayScale)
            .contentHeight
    }

    /// Neuer Ausschnitt in Koordinaten des Dokuments.
    func viewportChanged(width: CGFloat, displayScale: CGFloat, visible: CGRect) {
        guard let layout = tiled.update(width: width, displayScale: displayScale, visible: visible)
        else { return }
        if let page = layout.currentPage(visible: visible), page != lastPage {
            lastPage = page
            // Nicht mitten im Update von SwiftUI den Zustand ändern.
            let onPageChange = onPageChange
            Task { onPageChange(page) }
        }
    }
}

#if os(macOS)
import AppKit

struct DocumentCanvas: NSViewRepresentable {
    let document: CoreDocument
    let onPageChange: (Int) -> Void

    func makeCoordinator() -> CanvasController { CanvasController() }

    func makeNSView(context: Context) -> CanvasScrollView {
        let view = CanvasScrollView(controller: context.coordinator)
        context.coordinator.onPageChange = onPageChange
        context.coordinator.setDocument(document)
        view.document = document
        return view
    }

    func updateNSView(_ view: CanvasScrollView, context: Context) {
        context.coordinator.onPageChange = onPageChange
        if view.document !== document {
            view.document = document
            context.coordinator.setDocument(document)
            view.scrollToTop()
        }
        view.refresh()
    }
}

final class CanvasScrollView: NSScrollView {
    private let controller: CanvasController
    private let canvas: CanvasDocumentView
    var document: CoreDocument?
    private var refreshing = false

    init(controller: CanvasController) {
        self.controller = controller
        canvas = CanvasDocumentView(root: controller.tiled.root)
        super.init(frame: .zero)
        hasVerticalScroller = true
        hasHorizontalScroller = false
        autohidesScrollers = true
        drawsBackground = true
        backgroundColor = .underPageBackgroundColor
        documentView = canvas
        contentView.postsBoundsChangedNotifications = true
        contentView.postsFrameChangedNotifications = true
        let center = NotificationCenter.default
        for name in [NSView.boundsDidChangeNotification, NSView.frameDidChangeNotification] {
            center.addObserver(
                self, selector: #selector(viewportDidChange), name: name, object: contentView)
        }
        canvas.onBackingChange = { [weak self] in self?.refresh() }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    @objc private func viewportDidChange(_ note: Notification) {
        refresh()
    }

    func scrollToTop() {
        contentView.scroll(to: .zero)
        reflectScrolledClipView(contentView)
    }

    /// Breite, Skala und Ausschnitt an die Ebenen geben, Größe des Dokuments nachziehen.
    func refresh() {
        guard !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        let width = contentView.bounds.width
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
        let size = NSSize(width: width, height: controller.contentHeight(width: width, displayScale: scale))
        if canvas.frame.size != size {
            // Bei neuer Breite die relative Lage im Dokument halten.
            let oldHeight = canvas.frame.height
            let top = oldHeight > 0 ? contentView.bounds.minY / oldHeight * size.height : 0
            canvas.setFrameSize(size)
            contentView.scroll(to: NSPoint(x: 0, y: top))
            reflectScrolledClipView(contentView)
        }
        controller.viewportChanged(width: width, displayScale: scale, visible: contentView.bounds)
    }
}

/// Gekippte Fläche des Dokuments: y wächst nach unten wie in TileLayout.
final class CanvasDocumentView: NSView {
    private let root: CALayer
    var onBackingChange: () -> Void = {}

    init(root: CALayer) {
        self.root = root
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(root)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        // AppKit kippt die Ebene einer gekippten Ansicht selbst; nur wenn nicht,
        // kippt die Wurzel, damit ihre Seiten oben links beginnen.
        if let layer {
            root.isGeometryFlipped = !layer.contentsAreFlipped()
        }
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        onBackingChange()
    }
}

#else
import UIKit

struct DocumentCanvas: UIViewRepresentable {
    let document: CoreDocument
    let onPageChange: (Int) -> Void

    func makeCoordinator() -> CanvasController { CanvasController() }

    func makeUIView(context: Context) -> CanvasScrollView {
        let view = CanvasScrollView(controller: context.coordinator)
        context.coordinator.onPageChange = onPageChange
        context.coordinator.setDocument(document)
        view.document = document
        return view
    }

    func updateUIView(_ view: CanvasScrollView, context: Context) {
        context.coordinator.onPageChange = onPageChange
        if view.document !== document {
            view.document = document
            context.coordinator.setDocument(document)
            view.setContentOffset(CGPoint(x: 0, y: -view.adjustedContentInset.top), animated: false)
        }
        view.setNeedsLayout()
    }
}

final class CanvasScrollView: UIScrollView, UIScrollViewDelegate {
    private let controller: CanvasController
    private let canvas = UIView()
    var document: CoreDocument?

    init(controller: CanvasController) {
        self.controller = controller
        super.init(frame: .zero)
        backgroundColor = .systemGroupedBackground
        alwaysBounceVertical = true
        showsHorizontalScrollIndicator = false
        delegate = self
        canvas.layer.addSublayer(controller.tiled.root)
        addSubview(canvas)
        registerForTraitChanges([UITraitDisplayScale.self]) { (view: CanvasScrollView, _) in
            view.setNeedsLayout()
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not available") }

    override func layoutSubviews() {
        super.layoutSubviews()
        refresh()
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        refresh()
    }

    private func refresh() {
        let width = bounds.width
        let scale = traitCollection.displayScale
        let size = CGSize(width: width, height: controller.contentHeight(width: width, displayScale: scale))
        if canvas.frame.size != size {
            // Bei neuer Breite die relative Lage im Dokument halten.
            let oldHeight = contentSize.height
            let top = contentOffset.y + adjustedContentInset.top
            canvas.frame = CGRect(origin: .zero, size: size)
            contentSize = size
            if oldHeight > 0 {
                let maxY = max(
                    -adjustedContentInset.top,
                    size.height + adjustedContentInset.bottom - bounds.height)
                contentOffset.y = min(
                    top / oldHeight * size.height - adjustedContentInset.top, maxY)
            }
        }
        controller.viewportChanged(width: width, displayScale: scale, visible: bounds)
    }
}
#endif
