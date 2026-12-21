import SwiftUI

/// „Allgemein“: Autorname, Standardprogramm und Updates (Mac), Erscheinungsbild, gemerkte Passwörter.
struct GeneralSettings: View {
    @Bindable var author: AuthorName
    let themes: ThemeStore
    /// Zahl der gemerkten Passwörter, nil, bis sie gezählt sind oder wenn das nicht geht.
    @State private var passwords: Int?
    @State private var passwordsUnreadable = false
    @State private var confirmForget = false
    @State private var message: String?
    #if os(macOS)
    @State private var isDefaultApp = DefaultPDFApp.isThisApp
    @State private var switching = false
    #endif

    private static let store = KeychainPasswordStore()

    var body: some View {
        Form {
            Section {
                LabeledContent("Autorname") {
                    TextField(
                        "Autorname", text: $author.text,
                        prompt: Text("Ohne Namen").foregroundStyle(.readableSecondary)
                    )
                        .labelsHidden()
                        .multilineTextAlignment(.trailing)
                }
                LabeledContent("Gerät") {
                    Text(verbatim: ThisDevice.name).foregroundStyle(.readableSecondary)
                }
            } footer: {
                if author.failed {
                    Text("Der Name ließ sich nicht sichern.").foregroundStyle(.readableRed)
                } else {
                    Text("Der Name steht an jeder neuen Annotation, auch in Exporten und eingebettet im PDF. Bestehende bleiben, wie sie sind.")
                        .foregroundStyle(.readableSecondary)
                }
            }
            #if os(macOS)
            Section {
                LabeledContent("Standardprogramm für PDF") {
                    if isDefaultApp {
                        Text("Ist Standardprogramm")
                    } else {
                        Button("Verwenden") { useAsDefault() }
                            .disabled(switching)
                    }
                }
            }
            UpdateSettings(updater: .shared)
            #endif
            Section {
                Picker(
                    "Erscheinungsbild",
                    selection: Binding(get: { themes.global }, set: { themes.setGlobal($0) })
                ) {
                    ForEach(PageTheme.allCases, id: \.self) { theme in
                        Text(theme.title).tag(theme)
                    }
                }
                .readablePicker()
            } footer: {
                if themes.failed {
                    Text("Das Erscheinungsbild ließ sich nicht sichern.").foregroundStyle(.readableRed)
                } else {
                    Text("Gilt für die App und für jedes Dokument ohne eigenes Erscheinungsbild.")
                        .foregroundStyle(.readableSecondary)
                }
            }
            Section {
                LabeledContent("Gemerkte Passwörter") {
                    HStack {
                        if let passwords { Text(passwords, format: .number).monospacedDigit() }
                        DestructiveButton("Alle vergessen") { confirmForget = true }
                            .disabled((passwords ?? 0) == 0)
                    }
                }
            } footer: {
                if passwordsUnreadable {
                    Text("Der Schlüsselbund lässt sich nicht lesen.").foregroundStyle(.readableRed)
                } else {
                    Text("Passwörter geschützter PDFs, nur im Schlüsselbund dieses Geräts.")
                        .foregroundStyle(.readableSecondary)
                }
            }
        }
        .task { await countPasswords() }
        #if os(macOS)
        // In den Systemeinstellungen oder im Finder kann es sich inzwischen geändert haben.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            isDefaultApp = DefaultPDFApp.isThisApp
        }
        #endif
        .alert("Alle gemerkten Passwörter vergessen?", isPresented: $confirmForget) {
            Button("Abbrechen", role: .cancel) {}
            Button("Alle vergessen", role: .destructive) { forgetPasswords() }
        } message: {
            Text("Beim nächsten Öffnen eines geschützten PDFs fragt die App wieder nach dem Passwort.")
        }
        .alert(
            "Einstellungen", isPresented: Binding(get: { message != nil }, set: { if !$0 { message = nil } }),
            presenting: message
        ) { _ in
            Button("OK") { message = nil }
        } message: { message in
            Text(message)
        }
    }

    private func countPasswords() async {
        let store = Self.store
        passwords = await Task.detached { store.count() }.value
        passwordsUnreadable = passwords == nil
    }

    private func forgetPasswords() {
        let store = Self.store
        Task {
            let forgotten = await Task.detached { store.removeAll() }.value
            if !forgotten { message = String(localized: "Einige Passwörter ließen sich nicht löschen.") }
            await countPasswords()
        }
    }

    #if os(macOS)
    private func useAsDefault() {
        switching = true
        Task {
            message = await DefaultPDFApp.use()
            isDefaultApp = DefaultPDFApp.isThisApp
            switching = false
        }
    }
    #endif
}
