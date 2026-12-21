import SwiftUI

/// Live-Export einer Bibliothek (#43, docs/app.md, Abschnitt „Live-Export“): Zielordner
/// dieses Geräts, Vorlage, Ein und Aus, was zuletzt geschrieben wurde und welche Dateien
/// nicht.
struct LiveExportSheet: View {
    let model: LiveExportModel
    let library: LibraryModel
    let libraryID: String
    @Environment(\.dismiss) private var dismiss
    @State private var choosing = false

    private var entry: LibraryModel.Entry? { library.entry(libraryID) }

    var body: some View {
        // Nach jeder Änderung neu lesen.
        let _ = model.revision
        let settings = model.settings(libraryID)
        let status = model.status[libraryID] ?? LiveExportModel.Status()
        NavigationStack {
            Form {
                if let unavailable = model.unavailable {
                    Label(unavailable, systemImage: "exclamationmark.triangle").foregroundStyle(.readableRed)
                } else {
                    Section {
                        Toggle(
                            "Live-Export auf diesem Gerät",
                            isOn: Binding(
                                get: { settings?.enabled ?? false },
                                set: { enabled in
                                    if settings == nil {
                                        if enabled { choosing = true }
                                    } else {
                                        model.setEnabled(enabled, for: libraryID)
                                    }
                                }))
                        LabeledContent("Ziel") {
                            HStack {
                                Text(verbatim: settings?.folderName ?? String(localized: "Kein Ordner"))
                                    .foregroundStyle(settings == nil ? .readableSecondary : .readablePrimary)
                                Button("Wählen…") { choosing = true }
                            }
                        }
                        Picker(
                            "Vorlage",
                            selection: Binding(
                                get: { settings?.template ?? LiveExportSettings.standard },
                                set: { model.setTemplate($0, for: libraryID) })
                        ) {
                            Text("Standard (Obsidian)").tag(LiveExportSettings.standard)
                            ForEach(model.templateNames, id: \.self) { name in
                                Text(verbatim: name).tag(name)
                            }
                        }
                        .readablePicker()
                        .disabled(settings == nil)
                    } footer: {
                        Text(
                            "Die App schreibt nur den Bereich zwischen den Markierungen der Datei. Eigener Text davor und danach bleibt."
                        )
                        .foregroundStyle(.readableSecondary)
                    }
                    if let settings {
                        TitledSection("Stand") {
                            if status.running {
                                Label("Schreibt…", systemImage: "arrow.triangle.2.circlepath")
                            } else if let file = status.lastWritten, let at = status.lastWrittenAt {
                                Text(
                                    "Zuletzt geschrieben \(at.formatted(date: .omitted, time: .shortened)): \(file)")
                            }
                            Text("\(settings.files) Dateien im Ziel")
                            if let message = status.message {
                                Label(message, systemImage: "exclamationmark.triangle").foregroundStyle(.readableRed)
                            }
                            ForEach(status.problems) { problem in
                                Label(line(problem), systemImage: icon(problem.kind))
                                    .foregroundStyle(problem.kind == .notDownloaded ? .readableSecondary : .readablePrimary)
                            }
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle(Text("Live-Export: \(entry?.name ?? "")"))
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Fertig") { dismiss() }
                }
                ToolbarItem(placement: .primaryAction) {
                    Button("Jetzt alle schreiben") { model.writeAll(libraryID) }
                        .disabled(settings?.enabled != true || status.running)
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 520, minHeight: 420)
        #endif
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.folder]) { result in
            guard case .success(let url) = result else { return }
            model.choose(url, for: libraryID)
        }
    }

    private func icon(_ kind: LiveExportHintKind) -> String {
        kind == .notDownloaded ? "icloud.and.arrow.down" : "exclamationmark.triangle"
    }

    /// Eine Zeile je Datei, die nicht geschrieben wurde.
    private func line(_ problem: LiveExportHint) -> String {
        let pdf = URL(fileURLWithPath: problem.document).lastPathComponent
        let file = problem.file ?? pdf
        switch problem.kind {
        case .otherDevice(let device):
            return String(localized: "\(file): wird von \(deviceName(device)) bedient, nicht geschrieben")
        case .broken:
            return String(localized: "\(file): Bereich unvollständig, nicht geschrieben")
        case .notDownloaded:
            return String(localized: "\(file): nicht auf dem Gerät, folgt nach dem Laden")
        case .protected:
            return String(localized: "\(pdf): braucht ein Passwort, nicht geschrieben")
        case .failed(let detail):
            return String(localized: "\(file): nicht geschrieben (\(detail))")
        }
    }

    /// Name des Geräts wie in der Ansicht „Sync“; ein unbekanntes ist „ein anderes Gerät“.
    private func deviceName(_ id: String) -> String {
        guard let snapshot = library.syncSnapshots[libraryID], snapshot.devices.contains(where: { $0.id == id })
        else { return String(localized: "einem anderen Gerät") }
        return String(localized: "„\(snapshot.name(ofID: id))“")
    }
}
