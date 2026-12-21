// Bibliotheksansicht in einer Hälfte ohne Dokument: links Zuletzt, Favoriten und die
// Bibliotheken samt Ordnern, rechts die PDFs als Raster mit Titelseite oder als Liste
// (docs/app.md, Abschnitt „Bibliothek“). Ohne eigene Werkzeugleiste, weil eine geteilte
// Ansicht zwei Bibliotheken zeigen kann; Ansicht und Sortierung stehen in einer Kopfzeile.
import SwiftUI

#if os(macOS)
import AppKit
#endif

/// Was die Ansicht vom Fenster braucht.
struct LibraryActions {
    /// Macht die Hälfte zur aktiven, bei einem Tippen oder Klick in die Bibliothek.
    let activate: () -> Void
    let open: (CatalogItem) -> Void
    /// Öffnet ein Dokument an einem Treffer der Suche.
    let openHit: (CatalogItem, SearchTarget) -> Void
    let openPDF: () -> Void
    let addLibrary: () -> Void
    let rechoose: (String) -> Void
    /// Öffnet die Einstellungen, mit einer Kennung bei dieser Bibliothek.
    let openSettings: (String?) -> Void
}

struct LibraryView: View {
    @Bindable var library: LibraryModel
    let actions: LibraryActions
    /// Auswahl der Seitenleiste, je Hälfte; sie beginnt mit der zuletzt gewählten der App,
    /// damit die Bibliothek nach einem Dokument dort steht, wo sie war.
    @State private var selection: LibrarySelection?
    @State private var tableSelection: Set<CatalogItem.ID> = []
    /// Nicht geladenes Dokument, das nach dem Laden öffnet, solange diese Hälfte es zeigt.
    @State private var awaitingOpen: Awaiting?
    /// Suche der Hälfte; mit Text zeigt sie die Treffer statt der Dokumente.
    @State private var search: LibrarySearchModel
    @FocusState private var searchFocused: Bool
    /// Ob die Ansicht „Sync“ am Wolken-Knopf offen ist.
    @State private var syncShown = false

    /// Ein Dokument, das nach dem Laden öffnet; aus der Suche mit seinem Treffer.
    private struct Awaiting: Equatable {
        let id: CatalogItem.ID
        let library: String
        let path: String
        let target: SearchTarget?
    }

    init(library: LibraryModel, actions: LibraryActions) {
        _library = Bindable(library)
        self.actions = actions
        _search = State(initialValue: LibrarySearchModel(source: library))
    }

    var body: some View {
        HStack(spacing: 0) {
            sidebar
                .frame(width: 240)
                #if os(macOS)
                // Auf dem Mac stört die Geste die Liste nicht; so wird die Hälfte auch beim
                // Klick auf die gewählte Zeile oder die leere Fläche aktiv.
                .simultaneousGesture(TapGesture().onEnded { actions.activate() })
                #endif
            Divider()
            detail
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .simultaneousGesture(TapGesture().onEnded { actions.activate() })
        }
        .onAppear {
            // Kaltstart bis Bibliothek sichtbar (#52, docs/messwerte.md).
            BenchLaunch.libraryAppeared()
            if selection == nil {
                let last = library.selection.flatMap {
                    isValid($0, ids: library.libraries.map(\.id)) ? $0 : nil
                }
                selection = last ?? defaultSelection
            }
        }
        .onChange(of: library.libraries.map(\.id)) { old, new in
            // Eine neue Bibliothek wird gewählt, eine entfernte gibt die Auswahl frei.
            if let added = new.first(where: { !old.contains($0) }) {
                selection = .library(added)
            } else if let current = selection, !isValid(current, ids: new) {
                selection = defaultSelection
            } else if selection == nil {
                selection = defaultSelection
            }
        }
        .onChange(of: selection, initial: true) { _, new in
            search.selection = new
        }
        // Eine Hälfte, die ein Dokument zeigt, sucht nicht im Hintergrund weiter.
        .onAppear { search.resume() }
        .onDisappear { search.stop() }
        .onChange(of: selection) { _, new in
            library.selection = new
            switch new {
            case .library(let id), .folder(let id, _): library.refresh(id)
            default: break
            }
        }
        .onChange(of: awaitedItem) { _, item in
            // Lädt noch: weiter warten. Geladen: öffnen. Verschwunden, gescheitert oder nicht
            // mehr in der Auswahl: nicht mehr warten.
            if item?.document.availability == .downloading { return }
            let target = awaitingOpen?.target
            awaitingOpen = nil
            guard let item, item.document.isLocal else { return }
            if let target {
                actions.openHit(item, target)
            } else {
                actions.open(item)
            }
        }
        .onChange(of: selectedFolderIsGone, initial: true) { _, gone in
            // Ein Ordner, den es nicht mehr gibt, gibt die Auswahl an seine Bibliothek.
            if gone, case .folder(let id, _) = selection { selection = .library(id) }
        }
    }

    /// Das Dokument, auf das `awaitingOpen` wartet, wie die Auswahl es gerade zeigt; ein
    /// Treffer der Suche, wie seine Bibliothek ihn kennt.
    private var awaitedItem: CatalogItem? {
        guard let awaitingOpen else { return nil }
        if awaitingOpen.target != nil {
            return library.item(library: awaitingOpen.library, path: awaitingOpen.path)
        }
        guard let selection else { return nil }
        return library.items(for: selection).first { $0.id == awaitingOpen.id }
    }

    private var selectedFolderIsGone: Bool {
        guard case .folder(let id, let path) = selection, let entry = library.entry(id),
            entry.status == .ready
        else { return false }
        return !entry.folders.contains { $0.path == path }
    }

    /// Öffnet `item`, mit `target` am Treffer der Suche; ein nicht geladenes Dokument wird
    /// erst geladen und öffnet danach.
    private func open(_ item: CatalogItem, target: SearchTarget? = nil) {
        if let id = item.libraryID, !item.document.isLocal {
            if library.download(item) {
                awaitingOpen = Awaiting(id: item.id, library: id, path: item.document.path, target: target)
            }
            return
        }
        awaitingOpen = nil
        if let target {
            actions.openHit(item, target)
        } else {
            actions.open(item)
        }
    }

    private func isValid(_ selection: LibrarySelection, ids: [String]) -> Bool {
        switch selection {
        case .recent, .favorites: true
        case .library(let id), .folder(let id, _): ids.contains(id)
        }
    }

    private var defaultSelection: LibrarySelection? {
        library.libraries.first.map { .library($0.id) }
    }

    // MARK: Seitenleiste

    /// Auswahl, die nur die Liste der Seitenleiste setzt; das Tippen auf eine Zeile macht die
    /// Hälfte zur aktiven. Eine Geste um die Liste nähme auf dem iPad das Tippen auf eine
    /// Zeile (#243). Schreibt die Liste dieselbe Auswahl erneut oder setzt sie zurück (Zeile
    /// verschwunden), bleibt die aktive Hälfte.
    private var sidebarSelection: Binding<LibrarySelection?> {
        Binding(
            get: { selection },
            set: { new in
                let changed = new != selection
                selection = new
                if changed, new != nil { actions.activate() }
            })
    }

    private var sidebar: some View {
        List(selection: sidebarSelection) {
            Section {
                Label("Zuletzt", systemImage: "clock")
                    .readableBadge(library.recent.count)
                    .tag(LibrarySelection.recent)
                Label("Favoriten", systemImage: "star")
                    .readableBadge(library.favorites.count)
                    .tag(LibrarySelection.favorites)
            }
            TitledSection("Bibliotheken") {
                ForEach(library.libraries) { entry in
                    libraryRows(entry)
                }
                Button {
                    actions.addLibrary()
                } label: {
                    Label("Bibliothek hinzufügen…", systemImage: "plus")
                }
                .buttonStyle(.borderless)
            }
        }
        .listStyle(.sidebar)
        #if os(iOS)
        // Auf dem Mac stehen die Einstellungen im Menü der App.
        .safeAreaInset(edge: .bottom, alignment: .leading, spacing: 0) {
            Button {
                actions.openSettings(nil)
            } label: {
                Label("Einstellungen", systemImage: "gearshape")
                    .padding(.horizontal, 20)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .background(.bar)
        }
        #endif
    }

    @ViewBuilder private func libraryRows(_ entry: LibraryModel.Entry) -> some View {
        switch entry.status {
        case .unreachable(let reason):
            VStack(alignment: .leading, spacing: 2) {
                Label(entry.name, systemImage: "exclamationmark.triangle")
                Text("nicht erreichbar: \(reason)")
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
                Button("Ordner neu wählen…") { actions.rechoose(entry.id) }
                    .buttonStyle(.borderless)
                    .font(.caption)
            }
            .contextMenu { libraryMenu(entry) }
        case .loading, .ready:
            Label {
                HStack {
                    Text(entry.name)
                    if entry.status == .loading { ProgressView().controlSize(.small) }
                }
            } icon: {
                Image(systemName: "books.vertical")
            }
            .readableBadge(entry.documents.count)
            .tag(LibrarySelection.library(entry.id))
            .contextMenu { libraryMenu(entry) }
            ForEach(entry.folders, id: \.path) { folder in
                Label(folder.name, systemImage: "folder")
                    .readableBadge(folder.count)
                    .padding(.leading, CGFloat(folder.depth + 1) * 14)
                    .tag(LibrarySelection.folder(id: entry.id, path: folder.path))
            }
        }
    }

    @ViewBuilder private func libraryMenu(_ entry: LibraryModel.Entry) -> some View {
        Button("Neu einlesen") { library.refresh(entry.id) }
        Button("Ordner neu wählen…") { actions.rechoose(entry.id) }
        Button("Einstellungen…") { actions.openSettings(entry.id) }
        Divider()
        Button("Entfernen", role: .destructive) {
            library.removeLibrary(entry.id)
        }
    }

    // MARK: Inhalt

    @ViewBuilder private var detail: some View {
        if let error = library.shelfError {
            ContentUnavailableView {
                Label("Bibliotheken nicht verfügbar", systemImage: "exclamationmark.triangle")
            } description: {
                Text(error).foregroundStyle(.readableSecondary)
            } actions: {
                Button("PDF öffnen") { actions.openPDF() }
            }
        } else if let selection {
            let items = library.items(for: selection)
            VStack(spacing: 0) {
                header(selection, count: items.count)
                Divider()
                if search.isActive {
                    LibrarySearchView(search: search, library: library) { item, target in
                        open(item, target: target)
                    }
                } else {
                    content(items, selection: selection)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        } else {
            ContentUnavailableView {
                Label("Keine Bibliothek", systemImage: "books.vertical")
            } description: {
                Text("Wähle einen Ordner mit PDFs als Bibliothek oder öffne ein einzelnes PDF.")
                    .foregroundStyle(.readableSecondary)
            } actions: {
                Button("Bibliothek wählen") { actions.addLibrary() }
                    .prominentButton()
                Button("PDF öffnen") { actions.openPDF() }
            }
        }
    }

    private func countLabel(_ count: Int) -> String {
        String(localized: "\(count) Dokumente")
    }

    @ViewBuilder private func content(_ items: [CatalogItem], selection: LibrarySelection) -> some View {
        if items.isEmpty {
            emptyContent(selection)
        } else {
            switch library.viewMode {
            case .grid: grid(items)
            case .list: list(items)
            }
        }
    }

    @ViewBuilder private func emptyContent(_ selection: LibrarySelection) -> some View {
        switch selection {
        case .recent:
            ContentUnavailableView("Noch nichts geöffnet", systemImage: "clock")
        case .favorites:
            ContentUnavailableView {
                Label("Keine Favoriten", systemImage: "star")
            } description: {
                Text("Markiere ein Dokument über sein Kontextmenü als Favorit.").foregroundStyle(.readableSecondary)
            }
        case .library(let id), .folder(let id, _):
            switch library.entry(id)?.status {
            case .loading:
                ProgressView()
            case .unreachable(let reason):
                ContentUnavailableView {
                    Label("Bibliothek nicht erreichbar", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(reason).foregroundStyle(.readableSecondary)
                } actions: {
                    Button("Ordner neu wählen…") { actions.rechoose(id) }
                }
            case .ready, nil:
                ContentUnavailableView("Keine PDFs", systemImage: "doc")
            }
        }
    }

    private func grid(_ items: [CatalogItem]) -> some View {
        LibraryGrid(items: items, request: request(for:), open: { open($0) }, menu: { itemMenu($0) })
    }

    private func list(_ items: [CatalogItem]) -> some View {
        Table(items, selection: $tableSelection, sortOrder: sortOrder) {
            TableColumn("Name", value: \CatalogItem.name) { item in
                HStack {
                    Text(item.name)
                    if item.isMissing {
                        Text("Fehlt").foregroundStyle(.readableSecondary)
                    } else if item.source == .unavailable {
                        Text("Nicht erreichbar").foregroundStyle(.readableSecondary)
                    } else if item.source == .loading {
                        ProgressView().controlSize(.small)
                    } else if item.document.availability == .downloading {
                        ProgressView().controlSize(.small)
                        Text("Wird geladen").foregroundStyle(.readableSecondary)
                    } else if !item.document.isLocal {
                        Image(systemName: "icloud.and.arrow.down").foregroundStyle(.readableSecondary)
                    }
                }
            }
            TableColumn("★") { (item: CatalogItem) in
                Button {
                    library.setFavorite(item, !item.isFavorite)
                } label: {
                    Image(systemName: item.isFavorite ? "star.fill" : "star")
                        .foregroundStyle(item.isFavorite ? .readableYellow : .readableSecondary)
                        .accessibilityLabel(item.isFavorite ? "Aus Favoriten entfernen" : "Zu Favoriten")
                }
                .buttonStyle(.borderless)
                .disabled(item.libraryID == nil && item.favoriteLibrary == nil)
            }
            .width(24)
            TableColumn("Ordner") { (item: CatalogItem) in
                Text(item.document.folder).foregroundStyle(.readableSecondary)
            }
            TableColumn("Größe", value: \CatalogItem.size) { item in
                Text(Self.size(item)).monospacedDigit()
            }
            .width(min: 60, ideal: 80)
            TableColumn("Geändert", value: \CatalogItem.modifiedMs) { item in
                Text(Self.date(item.modifiedMs)).monospacedDigit()
            }
            TableColumn("Zuletzt geöffnet", value: \CatalogItem.lastOpenedMs) { item in
                Text(Self.date(item.lastOpenedMs)).monospacedDigit()
            }
        }
        .contextMenu(forSelectionType: CatalogItem.ID.self) { ids in
            if let item = items.first(where: { ids.contains($0.id) }) { itemMenu(item) }
        } primaryAction: { ids in
            if let item = items.first(where: { ids.contains($0.id) }) { open(item) }
        }
        .onKeyPress(.return) {
            guard let item = items.first(where: { tableSelection.contains($0.id) }), item.isOpenable else { return .ignored }
            open(item)
            return .handled
        }
    }

    /// Spaltenklick der Liste: setzt Sortierung und Richtung im Modell, sortiert wird im Kern.
    private var sortOrder: Binding<[KeyPathComparator<CatalogItem>]> {
        Binding(
            get: {
                // „Zuletzt“ steht immer neueste zuerst, der Spaltenkopf zeigt das.
                if selection == .recent {
                    return [KeyPathComparator(\CatalogItem.lastOpenedMs, order: .reverse)]
                }
                let order: SortOrder = library.sortAscending ? .forward : .reverse
                switch library.sortKey {
                case .name: return [KeyPathComparator(\CatalogItem.name, order: order)]
                case .size: return [KeyPathComparator(\CatalogItem.size, order: order)]
                case .modified: return [KeyPathComparator(\CatalogItem.modifiedMs, order: order)]
                case .lastOpened: return [KeyPathComparator(\CatalogItem.lastOpenedMs, order: order)]
                }
            },
            set: { order in
                // „Zuletzt“ bleibt neueste zuerst; ein Spaltenklick dort ändert nichts.
                guard selection != .recent, let first = order.first else { return }
                let path = first.keyPath
                let key: LibrarySortKey
                if path == \CatalogItem.name {
                    key = .name
                } else if path == \CatalogItem.size {
                    key = .size
                } else if path == \CatalogItem.modifiedMs {
                    key = .modified
                } else if path == \CatalogItem.lastOpenedMs {
                    key = .lastOpened
                } else {
                    return
                }
                library.sortKey = key
                library.sortAscending = first.order == .forward
            })
    }

    @ViewBuilder private func itemMenu(_ item: CatalogItem) -> some View {
        Button("Öffnen") { open(item) }
            .disabled(!item.isOpenable)
        if item.libraryID != nil, !item.document.isLocal {
            Button("Laden") { _ = library.download(item) }
                .disabled(item.document.availability == .downloading)
        }
        if item.libraryID != nil || item.favoriteLibrary != nil {
            Button(item.isFavorite ? "Aus Favoriten entfernen" : "Zu Favoriten") {
                library.setFavorite(item, !item.isFavorite)
            }
        }
        #if os(macOS)
        if let url = library.url(of: item), item.isOpenable {
            Button("Im Finder zeigen") {
                NSWorkspace.shared.activateFileViewerSelecting([url])
            }
        }
        #endif
    }

    /// Kopfzeile: Titel und Zahl der Auswahl, Suchfeld, mit Suche der Umfang, ohne Raster
    /// oder Liste und Sortierung, PDF öffnen.
    private func header(_ selection: LibrarySelection, count: Int) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 0) {
                Text(library.title(of: selection))
                    .font(.headline)
                    .lineLimit(1)
                Text(countLabel(count))
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
            }
            Spacer(minLength: 8)
            searchField
            if search.isActive, search.canWiden, search.selectionIsLibrary {
                Picker("Suchen in", selection: $search.scope) {
                    Text(library.title(of: librarySelection(selection))).tag(LibrarySearchModel.Scope.selection)
                    Text("Alle").tag(LibrarySearchModel.Scope.all)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                .help("In dieser Bibliothek oder in allen suchen")
            }
            if !search.isActive { viewControls(selection) }
            if let id = libraryID(of: selection) { syncButton(id) }
            Button {
                actions.openPDF()
            } label: {
                Label("PDF öffnen", systemImage: "doc.badge.plus")
                    .labelStyle(.iconOnly)
            }
            .buttonStyle(.borderless)
            .help("PDF öffnen")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.bar)
    }

    /// Die Bibliothek einer Auswahl, nil für Zuletzt und Favoriten.
    private func libraryID(of selection: LibrarySelection) -> String? {
        switch selection {
        case .library(let id), .folder(let id, _): id
        default: nil
        }
    }

    /// Wolke mit dem Zustand des Abgleichs; ein Klick zeigt die Ansicht „Sync“ (#36).
    private func syncButton(_ id: String) -> some View {
        let state = library.syncState(id)
        return Button {
            syncShown.toggle()
        } label: {
            Label("Sync: \(state.label)", systemImage: state.symbol)
                .labelStyle(.iconOnly)
                .foregroundStyle(state.isWarning ? AnyShapeStyle(.readableOrange) : AnyShapeStyle(.primary))
        }
        .buttonStyle(.borderless)
        .help("Sync: \(state.label)")
        // Auf dem iPad unter dem Knopf, über ihm in der Kopfzeile war nur ein Streifen Platz (#240).
        .popover(isPresented: $syncShown, arrowEdge: PopoverEdge.belowOnPad) {
            SyncPopover(library: library, id: id)
                .opaquePopover()
        }
    }

    /// Die Bibliothek eines Ordners, für den Namen im Schalter des Umfangs.
    private func librarySelection(_ selection: LibrarySelection) -> LibrarySelection {
        if case .folder(let id, _) = selection { return .library(id) }
        return selection
    }

    /// Feld „In Bibliothek suchen“ mit Löschen; Escape leert es.
    private var searchField: some View {
        HStack(spacing: 4) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(.readableSecondary)
            TextField(
                "In Bibliothek suchen", text: $search.text,
                prompt: Text("In Bibliothek suchen").foregroundStyle(.readableSecondary)
            )
                .textFieldStyle(.plain)
                .focused($searchFocused)
                .onKeyPress(.escape) {
                    guard !search.text.isEmpty else { return .ignored }
                    search.text = ""
                    return .handled
                }
                #if os(macOS)
                // Escape kann der Feldeditor des Mac abfangen, bevor `onKeyPress` es sieht.
                .onExitCommand { search.text = "" }
                #endif
                .onSubmit { searchFocused = false }
            if !search.text.isEmpty {
                Button {
                    search.text = ""
                } label: {
                    Label("Suche löschen", systemImage: "xmark.circle.fill")
                        .labelStyle(.iconOnly)
                        .foregroundStyle(.readableSecondary)
                }
                .buttonStyle(.borderless)
                .help("Suche löschen")
            }
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 3)
        .frame(minWidth: 140, idealWidth: 220, maxWidth: 260)
        .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary))
    }

    /// Raster oder Liste und Sortierung, nur ohne Suche.
    @ViewBuilder private func viewControls(_ selection: LibrarySelection) -> some View {
        Picker("Ansicht", selection: $library.viewMode) {
            Label("Raster", systemImage: "square.grid.2x2").tag(LibraryViewMode.grid)
            Label("Liste", systemImage: "list.bullet").tag(LibraryViewMode.list)
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .fixedSize()
        .help("Raster oder Liste")
        Menu {
            Picker("Sortieren nach", selection: $library.sortKey) {
                ForEach(LibrarySortKey.allCases, id: \.self) { key in
                    Text(key.title).tag(key)
                }
            }
            .pickerStyle(.inline)
            Picker("Reihenfolge", selection: $library.sortAscending) {
                Text("Aufsteigend").tag(true)
                Text("Absteigend").tag(false)
            }
            .pickerStyle(.inline)
        } label: {
            Label(String(localized: library.sortKey.title), systemImage: "arrow.up.arrow.down")
        }
        .fixedSize()
        .help("Sortieren")
        .disabled(selection == .recent)
    }

    private func request(for item: CatalogItem) -> ThumbnailRequest? {
        guard let id = item.libraryID, let url = library.url(of: item) else { return nil }
        return ThumbnailRequest(library: id, document: item.document, url: url)
    }

    static func size(_ item: CatalogItem) -> String {
        guard item.document.isLocal, item.isOpenable else { return "-" }
        return ByteCountFormatter.string(fromByteCount: Int64(clamping: item.size), countStyle: .file)
    }

    static func date(_ ms: UInt64) -> String {
        guard ms > 0 else { return "-" }
        return Date(timeIntervalSince1970: Double(ms) / 1000).formatted(date: .numeric, time: .shortened)
    }
}

/// Eine Zelle des Rasters: Titelseite, Name, Stern.
struct LibraryGridCell: View {
    let item: CatalogItem
    let request: ThumbnailRequest?
    @State private var image: CGImage?

    var body: some View {
        VStack(spacing: 6) {
            cover
                .frame(width: 140, height: 180)
                .overlay(alignment: .topTrailing) {
                    if item.isFavorite {
                        Image(systemName: "star.fill")
                            .foregroundStyle(Color(hex: 0xFFD60A))
                            // Dunkler Grund: Gelb auf einer weißen Titelseite wäre nicht zu sehen.
                            .padding(5)
                            .background(.black.opacity(0.65), in: Circle())
                            .padding(4)
                    }
                }
            Text(item.name)
                .font(.callout)
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .frame(width: 140)
        }
        .contentShape(Rectangle())
        .task(id: request?.key) {
            guard let request else { return }
            image = ThumbnailCache.shared.cached(for: request)
            if image == nil {
                image = await ThumbnailCache.shared.image(for: request)
            }
        }
    }

    @ViewBuilder private var cover: some View {
        if let image {
            Image(decorative: image, scale: 2)
                .resizable()
                .aspectRatio(contentMode: .fit)
                .background(Color.white)
                .shadow(color: .black.opacity(0.25), radius: 2, y: 1)
                .frame(maxWidth: 140, maxHeight: 180, alignment: .bottom)
        } else {
            placeholder
        }
    }

    private var placeholder: some View {
        RoundedRectangle(cornerRadius: 4)
            .fill(.quaternary)
            .overlay {
                VStack(spacing: 6) {
                    if item.document.availability == .downloading {
                        ProgressView()
                    } else {
                        Image(systemName: symbol)
                            .font(.largeTitle)
                            .foregroundStyle(.readableSecondary)
                    }
                    if let note = item.note {
                        Text(verbatim: note)
                            .font(.caption)
                            .foregroundStyle(.readableSecondary)
                    }
                }
            }
            .frame(width: 120, height: 160)
    }

    private var symbol: String {
        if item.isMissing { return "questionmark.folder" }
        if item.source == .unavailable { return "exclamationmark.triangle" }
        if item.source == .loading { return "hourglass" }
        if !item.document.isLocal { return "icloud.and.arrow.down" }
        return "doc"
    }

}

extension CatalogItem {
    /// Warum sich das Dokument nicht gleich öffnen lässt; steht auf der Titelseite und in der
    /// Ansage.
    var note: String? {
        if isMissing { return String(localized: "Fehlt") }
        if source == .unavailable { return String(localized: "Nicht erreichbar") }
        if document.availability == .downloading { return String(localized: "Wird geladen") }
        if !document.isLocal { return String(localized: "Nicht geladen") }
        return nil
    }
}
