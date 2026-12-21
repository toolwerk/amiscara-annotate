// Ansicht „Sync“ einer Bibliothek als Popover am Wolken-Knopf (#36, docs/app.md, Abschnitt
// „Sync“; Mockup C5): Kopf mit Zustand und Ort, die Geräte nach System mit „zuletzt aktiv“,
// Hinweise auf stille Geräte und fehlende Änderungen, Dateien in Übertragung, Zeilen in
// Quarantäne, die täglichen Sicherungen zum Zurückspielen (#255) und auf dem Mac das
// Fehlerprotokoll. Die App zeigt nur den Stand, abgeglichen wird über den Ordner.
import SwiftUI

#if os(macOS)
import AppKit
#endif

struct SyncPopover: View {
    let library: LibraryModel
    let id: String
    /// Gerät, das nach Rückfrage ausgeblendet wird.
    @State private var removing: SyncDevice?
    /// Rückfrage, bevor die Kennung der Bibliothek neu angelegt wird (#193).
    @State private var creatingID = false
    /// Sicherung, die nach Rückfrage zurückgespielt wird (#255).
    @State private var restoring: LibraryBackup?
    /// Andere Bibliotheken mit derselben oder einer nicht lesbaren Kennung.
    @State private var sharing = BackupSharing()
    /// Rückfrage, bevor der Begleitordner für das Wiederherstellen neu angelegt wird.
    @State private var recreating = false
    /// Läuft gerade ein Zurückspielen.
    @State private var working = false
    /// Meldung nach dem letzten Zurückspielen oder Neuanlegen.
    @State private var restoreMessage: String?
    @State private var backupsShown = false

    private var state: SyncState { library.syncState(id) }
    private var snapshot: SyncSnapshot { library.syncSnapshots[id] ?? .empty }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            Divider()
            switch state {
            case .unreachable:
                Text("Der Ordner der Bibliothek ist nicht erreichbar.")
                    .foregroundStyle(.readableSecondary)
            case .noData:
                Text("Noch keine Begleitdaten. Sie entstehen mit der ersten Markierung.")
                    .foregroundStyle(.readableSecondary)
                Button("Aus Sicherung wiederherstellen …") { recreating = true }
                    .controlSize(.small)
                    .disabled(working)
                restoreNote
            default:
                if let backupError = snapshot.backupError {
                    hint(SyncSnapshot.backupErrorHint(backupError)) { EmptyView() }
                }
                if state == .readOnly {
                    hint(MarkupFailure.readOnly.message, symbol: "lock.fill") { EmptyView() }
                }
                if snapshot.libraryMissing {
                    hint(SyncSnapshot.missingIDHint) {
                        Button("Kennung neu anlegen …") { creatingID = true }
                            .controlSize(.small)
                    }
                }
                if let copyHint = snapshot.copyHint {
                    hint(copyHint, symbol: "info.circle.fill", tint: .readableSecondary) { EmptyView() }
                }
                devices
                if let transfer = snapshot.transferLine {
                    Label(transfer, systemImage: "clock.arrow.circlepath")
                        .font(.callout)
                        .foregroundStyle(.readableSecondary)
                }
                quarantine
                backupsSection
            }
            Divider()
            footer
        }
        .padding(14)
        .frame(width: 380)
        .task { await library.loadSync(id) }
        .confirmationDialog(
            removalQuestion, isPresented: removalShown, titleVisibility: .visible, presenting: removing
        ) { device in
            Button("Gerät entfernen", role: .destructive) {
                Task { await library.removeDevice(library: id, device: device.id) }
            }
        } message: { _ in
            Text("Es erscheint wieder, sobald es etwas liefert. Seine Änderungen bleiben in der Bibliothek.")
        }
        .confirmationDialog(
            restoreQuestion, isPresented: restoreShown, titleVisibility: .visible, presenting: restoring
        ) { backup in
            Button("Zurückspielen") { restore(backup) }
            Button("Abbrechen", role: .cancel) {}
        } message: { backup in
            Text(SyncSnapshot.restoreWarning(library: library.entry(id)?.name ?? "", backup: backup, sharing: sharing))
        }
        .confirmationDialog(
            "Begleitordner neu anlegen?", isPresented: $recreating, titleVisibility: .visible
        ) {
            Button("Neu anlegen") {
                working = true
                Task {
                    restoreMessage = await library.restoreCompanion(library: id)
                    backupsShown = true
                    working = false
                }
            }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text(
                "Die Bibliothek bekommt einen neuen Begleitordner mit neuer Kennung. Danach erscheinen hier die Sicherungen ihrer bisherigen Kennung zum Zurückspielen."
            )
        }
        .confirmationDialog("Kennung neu anlegen?", isPresented: $creatingID, titleVisibility: .visible) {
            Button("Neu anlegen") {
                Task { await library.createLibraryID(library: id) }
            }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text(
                "Nur nötig, wenn library.json verloren ist. Kommt sie später doch an, gilt eine der beiden Kennungen; Markierungen bleiben erhalten."
            )
        }
    }

    private var restoreShown: Binding<Bool> {
        Binding(get: { restoring != nil }, set: { if !$0 { restoring = nil } })
    }

    private var restoreQuestion: String {
        guard let restoring else { return "" }
        return String(localized: "Sicherung vom \(SyncSnapshot.backupDay(restoring.date)) zurückspielen?")
    }

    /// Fragt nach, nachdem die Namen anderer Bibliotheken mit derselben Kennung gelesen sind.
    private func ask(_ backup: LibraryBackup) {
        Task {
            sharing = await library.sharing(library: id, key: backup.library)
            restoring = backup
        }
    }

    private func restore(_ backup: LibraryBackup) {
        working = true
        restoreMessage = nil
        Task {
            restoreMessage = await library.restoreBackup(library: id, backup: backup)
            working = false
        }
    }

    /// Die Sicherungen dieser Bibliothek, eingeklappt (#255).
    @ViewBuilder private var backupsSection: some View {
        let list = library.backups[id] ?? []
        DisclosureGroup(isExpanded: $backupsShown) {
            VStack(alignment: .leading, spacing: 6) {
                if list.isEmpty {
                    Text("Noch keine Sicherung. Das Gerät sichert jede Bibliothek einmal am Tag.")
                        .font(.caption)
                        .foregroundStyle(.readableSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(list) { backup in
                    HStack(spacing: 6) {
                        if backup.earlier {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .foregroundStyle(.readableOrange)
                                .accessibilityLabel("Frühere Kennung")
                        }
                        Text(SyncSnapshot.backupLine(backup))
                            .font(.caption)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer()
                        Button("Zurückspielen") { ask(backup) }
                            .controlSize(.small)
                            .disabled(working)
                    }
                }
                restoreNote
            }
            .padding(.top, 4)
        } label: {
            Text("Sicherungen (\(list.count))")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.readableSecondary)
                .textCase(.uppercase)
        }
    }

    @ViewBuilder private var restoreNote: some View {
        if working {
            ProgressView().controlSize(.small)
        } else if let restoreMessage {
            Text(restoreMessage)
                .font(.caption)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var removalShown: Binding<Bool> {
        Binding(get: { removing != nil }, set: { if !$0 { removing = nil } })
    }

    private var removalQuestion: String {
        guard let removing else { return "" }
        return String(localized: "\(snapshot.name(of: removing)) aus der Ansicht entfernen?")
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Label(library.entry(id)?.name ?? "", systemImage: "icloud")
                    .font(.headline)
                    .lineLimit(1)
                Spacer()
                Label(state.label, systemImage: state.symbol)
                    .font(.caption.weight(.medium))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Capsule().fill(state.isWarning ? Color.orange.opacity(0.2) : Color.secondary.opacity(0.15)))
            }
            if let url = library.entry(id)?.url {
                Text(Self.place(url))
                    .font(.caption)
                    .foregroundStyle(.readableSecondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
    }

    private var devices: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Geräte")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.readableSecondary)
                .textCase(.uppercase)
            ForEach(snapshot.devices) { device in
                deviceRow(device)
                if device.silent {
                    hint(snapshot.silentHint(device)) {
                        Button("Gerät entfernen") { removing = device }
                            .controlSize(.small)
                    }
                }
                ForEach(device.gaps, id: \.after) { gap in
                    hint(snapshot.gapHint(device, gap)) { EmptyView() }
                }
            }
        }
    }

    private func deviceRow(_ device: SyncDevice) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Image(systemName: Self.symbol(device.platform))
                    .frame(width: 18)
                Text(snapshot.name(of: device))
                    .fontWeight(.medium)
                if device.isThisDevice {
                    Text("dieses Gerät")
                        .font(.caption2)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Capsule().fill(Color.accentColor.opacity(0.15)))
                }
                if device.silent || !device.gaps.isEmpty {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.readableOrange)
                        .accessibilityLabel("Hinweis")
                }
                Spacer()
                Text(SyncSnapshot.activeText(device))
                    .font(.caption)
                    .foregroundStyle(device.silent ? .readableOrange : .readableSecondary)
            }
            HStack(spacing: 12) {
                Text("Änderungen \(device.bytes.formatted(.byteCount(style: .file)))")
                if let latest = device.latestMs {
                    Text("geändert \(SyncSnapshot.when(latest))")
                }
            }
            .font(.caption)
            .foregroundStyle(.readableSecondary)
            .padding(.leading, 24)
        }
        .contextMenu {
            if !device.isThisDevice {
                Button("Gerät entfernen") { removing = device }
            }
        }
    }

    private func hint<Action: View>(
        _ text: String, symbol: String = "exclamationmark.triangle.fill", tint: ReadableStyle = .readableOrange,
        @ViewBuilder action: () -> Action
    ) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: symbol)
                .foregroundStyle(tint)
            VStack(alignment: .trailing, spacing: 6) {
                Text(text)
                    .font(.callout)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
                action()
            }
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 6).fill(tint.opacity(0.1)))
    }

    @ViewBuilder private var quarantine: some View {
        if !snapshot.quarantine.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                Text("Quarantäne")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.readableSecondary)
                    .textCase(.uppercase)
                ForEach(snapshot.quarantine) { line in
                    Text(
                        "\(line.reason.text) · \(snapshot.name(ofID: line.device)) · seit \(Self.day(line.sinceMs))"
                    )
                    .font(.caption)
                    .foregroundStyle(line.reason.needsAttention ? .readablePrimary : .readableSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private var footer: some View {
        HStack(alignment: .firstTextBaseline) {
            Text("Jedes Gerät schreibt nur seine eigene Änderungsdatei.")
                .font(.caption)
                .foregroundStyle(.readableSecondary)
                .fixedSize(horizontal: false, vertical: true)
            #if os(macOS)
            if let log = library.errorLog, FileManager.default.fileExists(atPath: log.path) {
                Spacer()
                Button("Fehlerprotokoll") {
                    NSWorkspace.shared.activateFileViewerSelecting([log])
                }
                .controlSize(.small)
                .help("Das Fehlerprotokoll im Finder zeigen")
            }
            #endif
        }
    }

    /// Ort der Bibliothek: in iCloud Drive „iCloud Drive · iCloud Drive/Studium“, sonst der
    /// Ordner mit `~` für den Benutzerordner.
    static func place(_ url: URL) -> String {
        let path = url.standardizedFileURL.path
        let cloud = "/Library/Mobile Documents/com~apple~CloudDocs"
        if let range = path.range(of: cloud) {
            let inside = path[range.upperBound...]
            return String(localized: "iCloud Drive · iCloud Drive\(String(inside))")
        }
        let home = NSHomeDirectory()
        return path.hasPrefix(home + "/") ? "~" + path.dropFirst(home.count) : path
    }

    static func symbol(_ platform: String?) -> String {
        switch platform {
        case "macos": "laptopcomputer"
        case "ios": "ipad"
        case "android": "smartphone"
        case "windows", "linux": "desktopcomputer"
        default: "questionmark.square.dashed"
        }
    }

    static func day(_ ms: UInt64) -> String {
        Date(timeIntervalSince1970: Double(ms) / 1000).formatted(.dateTime.day().month(.twoDigits))
    }
}
