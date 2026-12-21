import SwiftUI
import UniformTypeIdentifiers

/// Die Kopie, die „Als Kopie exportieren“ sichert: das PDF mit den eingebetteten Markierungen.
struct EmbeddedPDF: FileDocument {
    static let readableContentTypes: [UTType] = [.pdf]

    var data: Data

    init(data: Data) {
        self.data = data
    }

    init(configuration: ReadConfiguration) throws {
        data = configuration.file.regularFileContents ?? Data()
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}

/// „In PDF schreiben“ (#48, docs/app.md, Abschnitt „Einbetten“): Anzahl je Art, Original
/// aktualisieren auf dem Einbett-Gerät oder Kopie exportieren, die Warnung bei signierten PDFs,
/// das Umstellen des Einbett-Geräts und das Einbetten beim Schließen (#49).
struct EmbedSheet: View {
    @Bindable var model: EmbedModel
    @Environment(\.dismiss) private var dismiss
    @State private var confirmSigned = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(counts)
                        .monospacedDigit()
                    if model.info.skipped > 0 {
                        Text("\(model.info.skipped) bleiben nur in den Begleitdaten: aus dem PDF übernommen und unverändert, verwaist oder ohne Bild im PDF.")
                            .font(.callout)
                            .foregroundStyle(.readableSecondary)
                    }
                }
                Section {
                    Picker("Ziel", selection: $model.target) {
                        VStack(alignment: .leading) {
                            Text("Original aktualisieren")
                            Text("Lässt sich zurücknehmen")
                                .font(.caption)
                                .foregroundStyle(.readableSecondary)
                        }
                        .tag(EmbedModel.Target.original)
                        .selectionDisabled(!model.canWriteOriginal)
                        VStack(alignment: .leading) {
                            Text("Als Kopie exportieren")
                            Text(verbatim: "„\(model.copyName)“")
                                .font(.caption)
                                .foregroundStyle(.readableSecondary)
                        }
                        .tag(EmbedModel.Target.copy)
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                }
                if model.canUndo {
                    Section {
                        DestructiveButton("Einbettung zurücknehmen") {
                            Task { await model.undoEmbedding() }
                        }
                        .disabled(model.busy)
                    }
                }
                Section {
                    deviceHint
                    if model.info.signed {
                        Label(
                            "Signiert: Das Original bleibt unverändert, die Kopie bricht die Signatur.",
                            systemImage: "signature")
                    }
                    if model.info.encrypted {
                        Label(
                            "Das PDF ist verschlüsselt und nimmt keine Annotationen auf.",
                            systemImage: "lock")
                    }
                }
                if model.canSetAutoEmbed {
                    Section {
                        Toggle(
                            "Beim Schließen automatisch einbetten",
                            isOn: Binding(
                                get: { model.info.autoEmbed },
                                set: { on in Task { await model.setAutoEmbed(on) } }))
                            .disabled(model.busy)
                    } footer: {
                        Text("Gilt für alle Dokumente dieser Bibliothek.").foregroundStyle(.readableSecondary)
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle(Text("Annotationen in PDF schreiben"))
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Abbrechen") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("In PDF schreiben") { write() }
                        .disabled(!model.canEmbed)
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 480, minHeight: 380)
        #endif
        .onChange(of: model.done) { if model.done { dismiss() } }
        .fileExporter(
            isPresented: Binding(get: { model.copy != nil }, set: { if !$0 { model.copy = nil } }),
            document: EmbeddedPDF(data: model.copy ?? Data()), contentType: .pdf,
            defaultFilename: model.copyName
        ) { result in
            switch result {
            case .success: dismiss()
            case .failure(let error):
                model.message = String(localized: "Die Datei ließ sich nicht sichern: \(error.localizedDescription)")
            }
        }
        .alert("Signiertes PDF kopieren?", isPresented: $confirmSigned) {
            Button("Abbrechen", role: .cancel) {}
            Button("Kopie schreiben") { Task { await model.run(allowSigned: true) } }
        } message: {
            Text("In der Kopie gilt die Signatur als gebrochen. Das Original bleibt unverändert.")
        }
        .alert(
            "In PDF schreiben",
            isPresented: Binding(get: { model.message != nil }, set: { if !$0 { model.message = nil } }),
            presenting: model.message
        ) { _ in
            Button("OK") { model.message = nil }
        } message: { message in
            Text(message)
        }
    }

    /// Anzahl je Art in einer Zeile.
    private var counts: String {
        let info = model.info
        return String(
            localized: "\(info.markups) Markierungen, \(info.notes) Notizen, \(info.drawings) Zeichnungen")
    }

    /// Wer ins Original schreibt, mit dem Knopf zum Umstellen.
    @ViewBuilder private var deviceHint: some View {
        if !model.info.inLibrary {
            Text("Diese Datei liegt in keiner Bibliothek: Die App schreibt nur eine Kopie.")
                .foregroundStyle(.readableSecondary)
        } else {
            EmbedDeviceHint(
                thisDevice: model.info.thisDevice, hasEmbedDevice: model.info.hasEmbedDevice, busy: model.busy
            ) {
                await model.becomeEmbedDevice()
            }
        }
    }

    private func write() {
        if model.needsSignedConfirmation {
            confirmSigned = true
        } else {
            Task { await model.run() }
        }
    }
}

/// Welches Gerät einer Bibliothek ins Original schreibt, mit dem Knopf zum Umstellen; im Dialog
/// „In PDF schreiben“ und in den Einstellungen der Bibliothek.
struct EmbedDeviceHint: View {
    let thisDevice: Bool
    let hasEmbedDevice: Bool
    let busy: Bool
    let become: () async -> Void

    var body: some View {
        if thisDevice {
            Text("Dieses Gerät ist das Einbett-Gerät der Bibliothek.")
                .foregroundStyle(.readableSecondary)
        } else {
            Group {
                if hasEmbedDevice {
                    Text("Ins Original schreibt ein anderes Gerät dieser Bibliothek.")
                } else {
                    Text("Die Vorgaben der Bibliothek sind noch nicht auf diesem Gerät: Es kennt das Einbett-Gerät noch nicht. Wer jetzt umstellt, löst das Gerät ab, das die Bibliothek angelegt hat.")
                }
            }
            .foregroundStyle(.readableSecondary)
            Button("Dieses Gerät wird Einbett-Gerät") { Task { await become() } }
                .disabled(busy)
        }
    }
}
