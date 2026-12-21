// Inhalt eines Tabs: eine Hälfte oder zwei nebeneinander bzw. untereinander mit
// verschiebbarer Trennlinie (docs/app.md, Abschnitt „Tabs und Fenster“).
import SwiftUI

/// Was der Dateidialog wählt: ein PDF für „Öffnen…“ des Fensters oder eine Hälfte, einen
/// Ordner als neue Bibliothek oder als neuen Ordner der Bibliothek mit dieser Kennung.
enum ImportTarget: Equatable {
    case window
    case pane(UUID)
    case newLibrary
    case libraryFolder(String)

    var choosesFolder: Bool {
        switch self {
        case .window, .pane: false
        case .newLibrary, .libraryFolder: true
        }
    }
}

struct PaneSplit: View {
    let window: WindowModel
    let tab: TabState
    let themes: ThemeStore
    let onImport: (ImportTarget) -> Void
    /// Öffnet die Einstellungen, mit einer Kennung bei dieser Bibliothek.
    let onSettings: (String?) -> Void

    /// Breite der Fläche, an der die Trennlinie greift; sie liegt zwischen den Hälften,
    /// nicht über ihnen, weil AppKit und UIKit dort die Klicks bekommen.
    private static let handle: CGFloat = 8

    var body: some View {
        if tab.isSplit {
            GeometryReader { proxy in
                let sideBySide = tab.axis == .sideBySide
                let total = sideBySide ? proxy.size.width : proxy.size.height
                let first = max(0, (total - Self.handle) * tab.fraction)
                let layout = sideBySide ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
                layout {
                    pane(tab.panes[0], index: 0)
                        .frame(width: sideBySide ? first : nil, height: sideBySide ? nil : first)
                    divider(sideBySide: sideBySide, total: total)
                    pane(tab.panes[1], index: 1)
                }
                .coordinateSpace(.named(PaneSplit.space))
            }
        } else {
            pane(tab.panes[0], index: 0)
        }
    }

    private func pane(_ pane: PaneState, index: Int) -> some View {
        PaneView(
            window: window, pane: pane, isActive: tab.activePane == index, showsHeader: tab.isSplit,
            themes: themes, onImport: onImport, onSettings: onSettings)
    }

    /// Trennlinie; Ziehen setzt den Anteil der ersten Hälfte (0,2 bis 0,8).
    private func divider(sideBySide: Bool, total: CGFloat) -> some View {
        Rectangle()
            .fill(.separator)
            .frame(width: sideBySide ? 1 : nil, height: sideBySide ? nil : 1)
            .frame(width: sideBySide ? Self.handle : nil, height: sideBySide ? nil : Self.handle)
            .background(.bar)
            .contentShape(Rectangle())
            #if os(macOS)
            .pointerStyle(sideBySide ? .columnResize : .rowResize)
            #endif
            .gesture(
                DragGesture(coordinateSpace: .named(PaneSplit.space))
                    .onChanged { value in
                        guard total > Self.handle else { return }
                        let position = (sideBySide ? value.location.x : value.location.y) - Self.handle / 2
                        window.setFraction(Double(position / (total - Self.handle)))
                    })
            .focusable()
            .onKeyPress(keys: [.leftArrow, .rightArrow, .upArrow, .downArrow]) { press in
                move(press.key, sideBySide: sideBySide) ? .handled : .ignored
            }
            .accessibilityElement()
            .accessibilityLabel("Trennlinie")
            .accessibilityValue(Text(tab.fraction, format: .percent.precision(.fractionLength(0))))
            .accessibilityAdjustableAction { direction in
                switch direction {
                case .increment: window.setFraction(tab.fraction + Self.step)
                case .decrement: window.setFraction(tab.fraction - Self.step)
                @unknown default: break
                }
            }
    }

    /// Schritt der Trennlinie mit Pfeiltaste und Hilfstechnik.
    private static let step = 0.05

    private func move(_ key: KeyEquivalent, sideBySide: Bool) -> Bool {
        if key == (sideBySide ? .leftArrow : .upArrow) {
            window.setFraction(tab.fraction - Self.step)
        } else if key == (sideBySide ? .rightArrow : .downArrow) {
            window.setFraction(tab.fraction + Self.step)
        } else {
            return false
        }
        return true
    }

    static let space = "paneSplit"
}

/// Eine Hälfte: geteilt mit Kopf (Titel, Seite, Ordner, Schließen, aktive mit
/// Akzentstrich), darunter Dokument, Hinweis oder Leerzustand.
private struct PaneView: View {
    let window: WindowModel
    let pane: PaneState
    let isActive: Bool
    let showsHeader: Bool
    let themes: ThemeStore
    let onImport: (ImportTarget) -> Void
    /// Öffnet die Einstellungen, mit einer Kennung bei dieser Bibliothek.
    let onSettings: (String?) -> Void
    /// Verlauf des Fensters: Rückgängig der Markierungen trägt sich hier ein.
    @Environment(\.undoManager) private var undoManager

    private var model: DocumentModel? { window.models[pane.id] }

    var body: some View {
        VStack(spacing: 0) {
            if showsHeader { header }
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var header: some View {
        HStack(spacing: 6) {
            Rectangle()
                .fill(isActive ? Color.accentColor : Color.clear)
                .frame(width: 3)
            Text(headerTitle)
                .font(.callout)
                .lineLimit(1)
                .truncationMode(.middle)
                .foregroundStyle(isActive ? .readablePrimary : .readableSecondary)
            Spacer(minLength: 4)
            Button {
                window.activate(pane.id)
                onImport(.pane(pane.id))
            } label: {
                Label("PDF in dieser Hälfte öffnen", systemImage: "folder")
                    .labelStyle(.iconOnly)
            }
            .buttonStyle(.borderless)
            .help("PDF in dieser Hälfte öffnen")
            .disabled(window.sessionError != nil)
            Button {
                window.closePane(pane.id)
            } label: {
                Label("Hälfte schließen", systemImage: "xmark")
                    .labelStyle(.iconOnly)
            }
            .buttonStyle(.borderless)
            .help("Hälfte schließen")
        }
        .padding(.trailing, 8)
        .frame(height: 26)
        .background(.bar)
        .contentShape(Rectangle())
        .onTapGesture { window.activate(pane.id) }
        .overlay(alignment: .bottom) { Divider() }
    }

    /// „Name · S. 47“, leer „Kein PDF geöffnet“.
    private var headerTitle: String {
        guard let name = window.title(of: pane) else { return String(localized: "Kein PDF geöffnet") }
        guard let model, model.document != nil else { return name }
        return String(localized: "\(name) · S. \(model.currentPage + 1)")
    }

    @ViewBuilder private var content: some View {
        if let error = window.sessionError {
            ContentUnavailableView {
                Label("PDF-Engine nicht verfügbar", systemImage: "exclamationmark.triangle")
            } description: {
                Text(error).foregroundStyle(.readableSecondary)
            }
        } else if let model, let document = model.document {
            DocumentCanvas(
                document: document, settings: model.settings,
                style: themes.theme(for: model.filePath).tileStyle,
                startPage: model.currentPage, isActive: isActive,
                navigation: model.navigation,
                onViewChange: { page, zoom in model.viewChanged(page: page, zoom: zoom) },
                onUserZoom: { zoom in model.userZoomed(zoom) },
                onHistoryChange: { back, forward in model.historyChanged(back: back, forward: forward) },
                onTap: { tap in
                    // Werkzeug, Notiz, Textfeld und Form gehen vor einem Link, ein Link vor
                    // Auswahl und Markierungen.
                    let markups = model.markups
                    if markups.claimsTap(page: tap.page, point: tap.point, tolerance: tap.markupTolerance) {
                        markups.tapped(
                            page: tap.page, point: tap.point, tolerance: tap.markupTolerance, location: tap.location,
                            zoom: tap.zoom)
                        return
                    }
                    Task {
                        let link = await model.linkTapped(
                            page: tap.page, point: tap.point, tolerance: tap.linkTolerance,
                            generation: tap.generation)
                        if !link {
                            markups.tapped(
                                page: tap.page, point: tap.point, tolerance: tap.markupTolerance,
                                location: tap.location, zoom: tap.zoom)
                        }
                    }
                },
                onActivate: { [window, id = pane.id] in
                    if !isActive { window.activate(id) }
                },
                queue: model.renderQueue,
                start: model.start,
                highlight: model.highlight,
                onPositionChange: { page, offset in
                    model.positionChanged(page: page, offset: offset, from: document)
                },
                onFirstPageSharp: { model.firstPageSharp(from: document) },
                markups: model.markups.displayed,
                selection: model.markups.selection,
                selectedShape: model.markups.selectionMark(zoom: model.zoom),
                pdfRevision: model.markups.pdfRevision,
                toolActive: model.markups.placingTool,
                inkStyle: model.markups.inkStyle,
                onInk: { page, stroke in model.markups.addInk(page: page, stroke: stroke) },
                pointer: model.markups.pointer,
                onErase: { event in
                    let markups = model.markups
                    switch event {
                    case .began(let page, let point, let zoom): markups.beginErase(page: page, point: point, zoom: zoom)
                    case .moved(let point): markups.moveErase(to: point)
                    case .ended: Task { await markups.endErase() }
                    case .cancelled: markups.cancelErase()
                    }
                },
                history: undoManager,
                onSelect: { event in
                    let markups = model.markups
                    switch event {
                    case .began(let page, let point, let tolerance):
                        Task { await markups.beginSelection(page: page, point: point, tolerance: tolerance) }
                    case .moved(let point):
                        Task { await markups.moveSelection(to: point) }
                    case .ended(let location):
                        markups.endSelection(at: location)
                    case .cancelled:
                        markups.clearSelection()
                        markups.cancelShapes()
                    }
                },
                claimsShapeDrag: { page, point, tolerance, zoom, anyShape in
                    model.markups.claimsDrag(page: page, point: point, tolerance: tolerance, zoom: zoom, anyShape: anyShape)
                },
                onShape: { event in
                    let markups = model.markups
                    switch event {
                    case .began(let page, let point, let tolerance, let location, let zoom):
                        markups.beginShapeDrag(page: page, point: point, tolerance: tolerance, location: location, zoom: zoom)
                    case .moved(let point):
                        markups.moveShapeDrag(to: point)
                    case .ended:
                        Task { await markups.endShapeDrag() }
                    case .cancelled:
                        markups.cancelShapes()
                    }
                },
                onDeleteKey: { model.markups.deleteSelectedShape() },
                onSecondaryClick: { tap in
                    model.markups.openMenu(
                        page: tap.page, point: tap.point, tolerance: tap.markupTolerance, location: tap.location,
                        zoom: tap.zoom)
                },
                onScroll: { model.markups.viewMoved() },
                onCopy: { Task { await model.markups.copy() } },
                canCopy: { model.markups.canCopy },
                accessibility: CanvasAccessibility(
                    colors: model.markups.colors, lastColor: model.markups.lastColor, canMark: model.markups.canMark),
                onAccessibility: { model.markups.perform($0) },
                geometry: model.markups.canvas,
                onExtend: { model.markups.extendSelection($0) },
                onConfirm: { model.markups.confirm() },
                onEscape: { model.markups.escapeNote() },
                onToolKey: { ToolKey.choose($0, in: model.markups) }
            )
            .ignoresSafeArea(edges: .bottom)
            // Erst danach: Die Überlagerung bleibt im sicheren Bereich und weicht so auf dem
            // iPad der Bildschirmtastatur aus, mit Notiz samt „Fertig“ (#241).
            .overlay { MarkupOverlay(model: model.markups) }
            .onChange(of: LibraryModel.shared.markupRevision) { model.markups.reload() }
            .onChange(of: ObjectIdentifier(model.markups), initial: true) { model.markups.undoManager = undoManager }
            .onChange(of: undoManager) { _, manager in model.markups.undoManager = manager }
            // Menü, Notiz oder Textfeld ist zu: Die Tasten gehören wieder der Seite.
            .onChange(of: model.markups.hasOverlay) { _, open in
                if !open { model.markups.canvas.source?.takeFocusBack() }
            }
            .id(pane.id)
            .onChange(of: themes.theme(for: model.filePath).tileStyle, initial: true) { _, style in
                model.thumbnails.setStyle(style)
            }
        } else if let missing = model?.missingFile {
            ContentUnavailableView {
                Label("Datei nicht gefunden: \(missing)", systemImage: "questionmark.folder")
            } description: {
                if let reason = model?.missingReason { Text(reason).foregroundStyle(.readableSecondary) }
            } actions: {
                Button("PDF öffnen") { onImport(.pane(pane.id)) }
                    .prominentButton()
            }
            .contentShape(Rectangle())
            .onTapGesture { window.activate(pane.id) }
        } else if pane.file != nil {
            // Wird gerade wiederhergestellt.
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .contentShape(Rectangle())
                .onTapGesture { window.activate(pane.id) }
        } else {
            // Ohne Dokument die Bibliothek; ein PDF daraus öffnet in dieser Hälfte.
            LibraryView(library: LibraryModel.shared, actions: libraryActions)
        }
    }

    private var libraryActions: LibraryActions {
        let window = window
        let id = pane.id
        let library = LibraryModel.shared
        return LibraryActions(
            activate: { window.activate(id) },
            open: { item in
                guard let url = library.openableURL(of: item) else { return }
                window.activate(id)
                Task { await window.replace(id, with: url) }
            },
            openHit: { item, target in
                guard let url = library.openableURL(of: item) else { return }
                window.activate(id)
                Task { await window.replace(id, with: url, target: target) }
            },
            openPDF: { onImport(showsHeader ? .pane(id) : .window) },
            addLibrary: {
                window.activate(id)
                onImport(.newLibrary)
            },
            rechoose: { library in
                window.activate(id)
                onImport(.libraryFolder(library))
            },
            openSettings: onSettings)
    }
}
