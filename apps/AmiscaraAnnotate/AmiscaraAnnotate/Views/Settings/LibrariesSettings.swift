import SwiftUI

/// „Bibliotheken“: hinzufügen und entfernen, je Bibliothek Ort, Farbbedeutung, Einbetten und
/// Live-Export. Was im Begleitordner steht, gilt für alle Geräte (`LibrarySettingsModel`).
struct LibrariesSettings: View {
    let library: LibraryModel
    @Bindable var navigation: SettingsNavigation
    @State private var importing = false
    /// Bibliothek, deren Ordner neu gewählt wird; nil fügt eine hinzu.
    @State private var rechoosing: String?
    @State private var confirmRemove = false
    /// Bibliothek, deren Live-Export offen ist. Blatt und Meldungen hängen außen: Aus einem
    /// Abschnitt des Formulars heraus schließt ein Blatt auf dem iPad die Einstellungen.
    @State private var exporting: LibraryModel.Entry?
    @State private var message: String?

    private var entry: LibraryModel.Entry? {
        navigation.library.flatMap(library.entry) ?? library.libraries.first
    }

    var body: some View {
        Group {
            if let error = library.shelfError {
                ContentUnavailableView(
                    "Bibliotheken nicht verfügbar", systemImage: "exclamationmark.triangle",
                    description: Text(verbatim: error).foregroundStyle(.readableSecondary))
            } else if WelcomeModel.shared.isShown {
                // „Willkommen“ wählt die erste Bibliothek und wüsste von Änderungen hier nichts.
                ContentUnavailableView(
                    "Noch keine Bibliothek", systemImage: "books.vertical",
                    description: Text("Wähle deine erste Bibliothek in „Willkommen“.")
                        .foregroundStyle(.readableSecondary))
            } else if let entry {
                Form {
                    Section { chooser(entry) }
                    LibraryPlaceSection(entry: entry) {
                        rechoosing = entry.id
                        importing = true
                    }
                    if entry.url != nil, !entry.isUnreachable {
                        LibraryDataSections(
                            library: library, entry: entry, editExport: { exporting = entry },
                            report: { message = $0 }
                        )
                            .id(entry.id)
                    }
                }
            } else {
                ContentUnavailableView {
                    Label("Keine Bibliothek", systemImage: "books.vertical")
                } actions: {
                    Button("Bibliothek hinzufügen…") { add() }
                }
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.folder]) { result in
            guard case .success(let url) = result else { return }
            if let rechoosing {
                library.rechoose(rechoosing, folder: url)
            } else if let id = library.addLibrary(url) {
                navigation.library = id
            }
            takeMessage()
        }
        .sheet(item: $exporting) { entry in
            LiveExportSheet(model: .shared, library: library, libraryID: entry.id)
        }
        .alert(
            Text("„\(entry?.name ?? "")“ entfernen?"), isPresented: $confirmRemove, presenting: entry
        ) { entry in
            Button("Abbrechen", role: .cancel) {}
            Button("Entfernen", role: .destructive) {
                library.removeLibrary(entry.id)
                navigation.library = nil
                takeMessage()
            }
        } message: { _ in
            Text("Ordner, PDFs und Annotationen bleiben. Die Bibliothek verschwindet nur aus der App.")
        }
        .alert(
            "Bibliothek", isPresented: Binding(get: { message != nil }, set: { if !$0 { message = nil } }),
            presenting: message
        ) { _ in
            Button("OK") { message = nil }
        } message: { message in
            Text(message)
        }
    }

    private func chooser(_ entry: LibraryModel.Entry) -> some View {
        HStack(spacing: 16) {
            Picker(
                "Bibliothek", selection: Binding(get: { entry.id }, set: { navigation.library = $0 })
            ) {
                ForEach(library.libraries) { entry in
                    Text(verbatim: entry.name).tag(entry.id)
                }
            }
            .readablePicker()
            Button {
                add()
            } label: {
                Label("Bibliothek hinzufügen…", systemImage: "plus").labelStyle(.iconOnly)
            }
            .help("Bibliothek hinzufügen…")
            Button {
                confirmRemove = true
            } label: {
                Label("Bibliothek entfernen…", systemImage: "minus").labelStyle(.iconOnly)
            }
            .help("Bibliothek entfernen…")
        }
        // In einer Zeile des Formulars löste ein Tippen sonst beide Knöpfe aus.
        .buttonStyle(.borderless)
    }

    private func add() {
        rechoosing = nil
        importing = true
    }

    /// Meldungen des Modells zeigt sonst das Hauptfenster, hinter den Einstellungen.
    private func takeMessage() {
        message = library.message
        library.message = nil
    }
}

extension LibraryModel.Entry {
    fileprivate var isUnreachable: Bool {
        if case .unreachable = status { return true }
        return false
    }
}

/// Wo die Bibliothek liegt.
private struct LibraryPlaceSection: View {
    let entry: LibraryModel.Entry
    let rechoose: () -> Void

    var body: some View {
        Section {
            LabeledContent("Ort") {
                HStack {
                    Text(verbatim: place)
                        .lineLimit(2)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                        .foregroundStyle(.readableSecondary)
                    Button("Ändern…", action: rechoose)
                }
            }
            if case .unreachable(let reason) = entry.status {
                Label("nicht erreichbar: \(reason)", systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.readableRed)
            }
        }
    }

    /// Auf dem Mac der Pfad mit „~“, auf dem iPad nur der Ordner: Sein Pfad sagt dort nichts.
    private var place: String {
        let path = entry.url?.path ?? entry.knownPath ?? entry.name
        #if os(macOS)
        return (path as NSString).abbreviatingWithTildeInPath
            .replacingOccurrences(of: "~/Library/Mobile Documents/com~apple~CloudDocs", with: "iCloud Drive")
        #else
        return URL(fileURLWithPath: path).lastPathComponent
        #endif
    }
}

/// Farbbedeutung, Einbetten und Live-Export einer erreichbaren Bibliothek.
private struct LibraryDataSections: View {
    let library: LibraryModel
    let entry: LibraryModel.Entry
    @State private var model: LibrarySettingsModel
    @State private var exports = LiveExportModel.shared
    /// Öffnet „Live-Export“ dieser Bibliothek.
    private let editExport: () -> Void
    /// Zeigt eine Meldung des Modells.
    private let report: (String) -> Void

    init(
        library: LibraryModel, entry: LibraryModel.Entry, editExport: @escaping () -> Void,
        report: @escaping (String) -> Void
    ) {
        self.library = library
        self.entry = entry
        self.editExport = editExport
        self.report = report
        let id = entry.id
        _model = State(
            initialValue: LibrarySettingsModel(
                open: { () throws(MarkupFailure) in try await library.markupStore(library: id, create: false) },
                changed: { library.markupsChanged() }))
    }

    /// Die Aufgabe hängt an einem Abschnitt: An allen zusammen liefe sie je Abschnitt einmal.
    var body: some View {
        colorSection
            // Nach einem Abgleich können andere Geräte etwas geändert haben.
            .task(id: library.markupRevision) { await model.load() }
            .onChange(of: model.message) {
                guard let message = model.message else { return }
                model.message = nil
                report(message)
            }
        embedSection
        exportSection
    }

    private var colorSection: some View {
        Section {
            ForEach(model.colors) { color in
                MeaningField(color: color) { model.setMeaning($0, for: color.id) }
            }
            .disabled(model.state != .ready)
        } header: {
            Text("Farbbedeutung").foregroundStyle(.readableSecondary)
        } footer: {
            switch model.state {
            case .noCompanion:
                Text("Bedeutungen lassen sich erst nach der ersten Markierung der Bibliothek ändern.")
                    .foregroundStyle(.readableSecondary)
            case .failed(let detail):
                Text(verbatim: detail).foregroundStyle(.readableRed)
            case .loading, .ready:
                Text("Gilt auf allen Geräten dieser Bibliothek.").foregroundStyle(.readableSecondary)
            }
        }
    }

    @ViewBuilder private var embedSection: some View {
        if let embedding = model.embedding {
            Section {
                if embedding.thisDevice {
                    Picker(
                        "In PDF schreiben",
                        selection: Binding(
                            get: { embedding.autoEmbed }, set: { on in Task { await model.setAutoEmbed(on) } })
                    ) {
                        Text("Nur auf Wunsch").tag(false)
                        Text("Automatisch beim Schließen").tag(true)
                    }
                    .readablePicker()
                    .disabled(model.busy)
                }
                EmbedDeviceHint(
                    thisDevice: embedding.thisDevice, hasEmbedDevice: embedding.hasEmbedDevice, busy: model.busy
                ) {
                    await model.becomeEmbedDevice()
                }
            } header: {
                Text("Einbetten").foregroundStyle(.readableSecondary)
            } footer: {
                Text("Nur das Einbett-Gerät schreibt ins Original, andere Geräte exportieren eine Kopie.")
                    .foregroundStyle(.readableSecondary)
            }
        }
    }

    @ViewBuilder private var exportSection: some View {
        // Nach jeder Änderung neu lesen.
        let _ = exports.revision
        let settings = exports.settings(entry.id)
        Section {
            Toggle(
                "Live-Export auf diesem Gerät",
                isOn: Binding(
                    get: { settings?.enabled ?? false },
                    set: { on in
                        // Ohne Ziel gibt es nichts einzuschalten: erst wählen.
                        guard settings != nil else {
                            if on { editExport() }
                            return
                        }
                        exports.setEnabled(on, for: entry.id)
                        if exports.settings(entry.id)?.enabled != on, let message = exports.status[entry.id]?.message {
                            report(message)
                        }
                    }))
                .disabled(exports.unavailable != nil)
            LabeledContent("Ziel") {
                HStack {
                    Text(verbatim: settings?.folderName ?? String(localized: "Kein Ordner"))
                        .foregroundStyle(settings == nil ? .readableSecondary : .readablePrimary)
                    Button("Bearbeiten…", action: editExport)
                }
            }
        } header: {
            Text("Export").foregroundStyle(.readableSecondary)
        } footer: {
            if let unavailable = exports.unavailable {
                Text(verbatim: unavailable).foregroundStyle(.readableRed)
            }
        }
    }
}

/// Die Bedeutung einer Farbe. Jede Änderung ist eine Zeile im Log der Bibliothek, deshalb
/// sichert das Feld erst beim Verlassen oder mit der Eingabetaste.
private struct MeaningField: View {
    let color: MarkupColor
    let save: (String) -> Void
    @State private var draft: MeaningDraft
    @FocusState private var focused: Bool

    init(color: MarkupColor, save: @escaping (String) -> Void) {
        self.color = color
        self.save = save
        _draft = State(initialValue: MeaningDraft(color.meaning))
    }

    var body: some View {
        LabeledContent {
            TextField(text: $draft.text, prompt: Text("Ohne Bedeutung").foregroundStyle(.readableSecondary)) {
                Text(verbatim: color.name)
            }
                .labelsHidden()
                .multilineTextAlignment(.trailing)
                .focused($focused)
                .onSubmit { commit() }
        } label: {
            HStack {
                Circle()
                    .fill(Color(cgColor: color.cgColor))
                    .frame(width: 16, height: 16)
                Text(verbatim: color.name)
            }
        }
        .onChange(of: focused) { if !focused { commit() } }
        .onChange(of: color.meaning) { draft.take(color.meaning) }
        .onDisappear { commit() }
    }

    private func commit() {
        if let text = draft.finish(stored: color.meaning) { save(text) }
    }
}
