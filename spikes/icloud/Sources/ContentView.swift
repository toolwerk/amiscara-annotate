// Oberfläche der Versuchs-App: Ordner wählen, Dateien mit Zustand, Logzeilen mit
// gemessener Verzögerung und der Knopf, der eine Zeile anhängt.
import SwiftUI

struct ContentView: View {
    @State private var model = SpikeModel()
    @State private var picking = false
    @Environment(\.scenePhase) private var phase

    var body: some View {
        NavigationStack {
            List {
                folderSection
                if let snapshot = model.snapshot {
                    filesSection(snapshot)
                    ForEach(snapshot.logs, id: \.path) { log in
                        logSection(log)
                    }
                }
            }
            .navigationTitle("Spike iCloud")
            .toolbar {
                Button("Neu einlesen") { model.refresh(reason: "Von Hand neu eingelesen") }
                    .disabled(model.folder == nil)
            }
            .fileImporter(isPresented: $picking, allowedContentTypes: [.folder]) { result in
                switch result {
                case .success(let url): model.use(folder: url)
                case .failure(let error): picking = false; print("Auswahl: \(error)")
                }
            }
        }
        .onChange(of: phase) { _, new in
            // Beim Wechsel in den Vordergrund neu einlesen (docs/datenkonzept.md, 6.4).
            if new == .active { model.refresh(reason: "Vordergrund") }
        }
    }

    private var folderSection: some View {
        Section("Bibliothek") {
            if let folder = model.folder {
                LabeledContent("Ordner", value: folder.lastPathComponent)
            }
            LabeledContent("Gerät", value: model.deviceName)
            LabeledContent("Kennung", value: model.device)
            Button("Ordner wählen") { picking = true }
            Button("Zeile anhängen") { model.appendLine() }
                .disabled(model.folder == nil || model.busy)
            Text(model.status)
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
    }

    private func filesSection(_ snapshot: LibrarySnapshot) -> some View {
        Section("Dateien (\(snapshot.files.count))") {
            if snapshot.files.isEmpty {
                Text("Keine Dateien").foregroundStyle(.secondary)
            }
            ForEach(snapshot.files, id: \.path) { file in
                HStack {
                    VStack(alignment: .leading) {
                        Text(file.path)
                        Text(Self.describe(file))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    // Nur bei nicht geladenen Dateien: Während eines laufenden Downloads
                    // würde ein zweiter Druck die Messung von Versuch 2 stören.
                    if file.state == .notDownloaded {
                        Button("Laden") { model.download(path: file.path) }
                            .buttonStyle(.borderless)
                    }
                }
            }
        }
    }

    private func logSection(_ log: LogTail) -> some View {
        Section("Log \(log.path) (ab Byte \(log.readOffset))") {
            if log.lines.isEmpty {
                Text("Keine Zeilen").foregroundStyle(.secondary)
            }
            ForEach(Array(log.lines.enumerated()), id: \.offset) { _, line in
                VStack(alignment: .leading) {
                    Text(line).font(.system(.footnote, design: .monospaced))
                    if let delay = model.delays[line] {
                        Text("Verzögerung \(delay) ms")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else if model.preexisting.contains(line) {
                        // Vor der Wahl des Ordners geschrieben: nicht gemessen, damit
                        // Median und Maximum nur echte Messwerte enthalten.
                        Text("beim Start vorhanden, nicht gemessen")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    /// Zustand und Größe einer Datei als ein Satz.
    private static func describe(_ file: FileEntry) -> String {
        switch file.state {
        case .local: return "lokal, \(file.size) Bytes"
        case .notDownloaded: return "nicht geladen"
        case .downloading: return "wird geladen"
        }
    }
}
