import SwiftUI

/// Erster Start (#50, docs/app.md, Abschnitt „Erster Start“): füllt jedes Fenster, bis die erste
/// Bibliothek offen ist. Was die Schritte tun, steht in `WelcomeModel`.
struct WelcomeView: View {
    @Bindable var model: WelcomeModel
    @Bindable var author: AuthorName
    @State private var choosing = false
    @FocusState private var nameFocused: Bool

    var body: some View {
        ScrollView {
            VStack(spacing: 16) {
                AppIconView(size: 96)
                progress
                step
                    .frame(maxWidth: .infinity)
                if let message = model.message {
                    Label(message, systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.readableRed)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: 520)
            .padding(32)
            .frame(maxWidth: .infinity)
        }
        .defaultScrollAnchor(.center)
        .scrollBounceBehavior(.basedOnSize)
        .frame(minWidth: 480, minHeight: 440)
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.folder]) { result in
            switch result {
            case .success(let url): model.use(url)
            case .failure(let error): model.pickerFailed(error)
            }
        }
    }

    /// Die vier Schritte als Punkte.
    private var progress: some View {
        HStack(spacing: 6) {
            ForEach(WelcomeModel.Step.allCases, id: \.self) { step in
                Capsule()
                    .fill(step == model.step ? AnyShapeStyle(.tint) : AnyShapeStyle(.readableSecondary))
                    .frame(width: step == model.step ? 34 : 22, height: 4)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text("Schritt \(model.step.rawValue + 1) von \(WelcomeModel.Step.allCases.count)"))
    }

    @ViewBuilder private var step: some View {
        switch model.step {
        case .start: start
        case .library: libraryStep
        case .author: authorStep
        case .done: done
        }
    }

    // MARK: 1 Standardprogramm oder Pencil

    private var start: some View {
        VStack(spacing: 14) {
            title("Willkommen bei Amiscara Annotate")
            Text(
                "Lesen, markieren, lernen. Kostenlos, ohne Konto. Deine PDFs bleiben unverändert, Annotationen liegen in einem offenen Format daneben."
            )
            .foregroundStyle(.readableSecondary)
            .multilineTextAlignment(.center)
            #if os(macOS)
            if DefaultPDFApp.isThisApp {
                next { model.skipDefaultApp() }
            } else {
                card("Als Standardprogramm für PDF verwenden?", "PDFs aus dem Finder öffnen sich dann hier. Lässt sich jederzeit ändern.")
                HStack {
                    Button("Nicht jetzt") { model.skipDefaultApp() }
                    Button("Verwenden") { Task { await model.useAsDefaultApp(DefaultPDFApp.use) } }
                        .prominentButton()
                        .keyboardShortcut(.defaultAction)
                }
                .controlSize(.large)
                .disabled(model.busy)
            }
            #else
            card(
                "Mit dem Apple Pencil schreibst du, mit dem Finger blätterst du.",
                "Doppeltippen und Drücken folgen den Einstellungen des iPad unter „Apple Pencil“.")
            next { model.skipDefaultApp() }
            #endif
        }
    }

    private func card(_ heading: LocalizedStringKey, _ text: LocalizedStringKey) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(heading).bold()
            Text(text).font(.callout).foregroundStyle(.readableSecondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
    }

    // MARK: 2 Bibliothek

    private var libraryStep: some View {
        VStack(alignment: .leading, spacing: 10) {
            title("Wo soll deine Bibliothek liegen?")
                .frame(maxWidth: .infinity)
            Text("Eine Bibliothek ist ein Ordner. Was den Ordner abgleicht, gleicht auch die Annotationen ab.")
                .foregroundStyle(.readableSecondary)
            option(.cloud, "iCloud Drive / Amiscara Annotate", cloudHint)
                .disabled(model.cloud == .off)
            option(
                .existing, "Bestehenden Ordner mit PDFs wählen",
                "Zum Beispiel eine Nextcloud-Freigabe oder ein Syncthing-Ordner.")
            option(.local, "Nur auf diesem Gerät", localHint)
            navigation {
                if model.needsPicker { choosing = true } else { model.useDefaultFolder() }
            }
        }
    }

    private var cloudHint: LocalizedStringKey {
        switch model.cloud {
        case .folder: "Empfohlen. Mac und iPad sehen dieselbe Bibliothek."
        case .picker:
            "Empfohlen. Mac und iPad sehen dieselbe Bibliothek. Wähle im nächsten Fenster in iCloud Drive den Ordner „Amiscara Annotate“ oder lege ihn dort an."
        case .off: "iCloud Drive ist aus."
        }
    }

    private var localHint: LocalizedStringKey {
        #if os(macOS)
        "Ordner „Amiscara Annotate“ in Dokumente, ohne Abgleich."
        #else
        "In der Dateien-App unter „Auf meinem iPad“, ohne Abgleich."
        #endif
    }

    private func option(_ place: WelcomeModel.Place, _ heading: LocalizedStringKey, _ hint: LocalizedStringKey)
        -> some View
    {
        let chosen = model.place == place
        return Button {
            model.place = place
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: chosen ? "largecircle.fill.circle" : "circle")
                    .foregroundStyle(chosen ? AnyShapeStyle(.tint) : AnyShapeStyle(.readableSecondary))
                VStack(alignment: .leading, spacing: 2) {
                    Text(heading).bold()
                    Text(hint).font(.callout).foregroundStyle(.readableSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading)
            .padding(12)
            .background(.quaternary.opacity(chosen ? 0.6 : 0.25), in: RoundedRectangle(cornerRadius: 10))
            .overlay {
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(chosen ? AnyShapeStyle(.tint) : AnyShapeStyle(.clear), lineWidth: 1.5)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    // MARK: 3 Name

    private var authorStep: some View {
        VStack(alignment: .leading, spacing: 10) {
            title("Wie sollen Annotationen unterschrieben sein?")
                .frame(maxWidth: .infinity)
            Text(
                "Der Name steht an jeder neuen Annotation, damit in geteilten Bibliotheken sichtbar ist, wer was markiert hat."
            )
            .foregroundStyle(.readableSecondary)
            TextField("Name", text: $author.text)
                .textFieldStyle(.roundedBorder)
                .controlSize(.large)
                .focused($nameFocused)
                .onSubmit { model.authorEntered() }
            if author.failed {
                Text("Der Name ließ sich nicht sichern.").foregroundStyle(.readableRed)
            }
            Text("Frei wählbar, auch leer. Steht auch in Exporten und in PDFs mit deinen Annotationen. Gerät: \(ThisDevice.name).")
                .font(.callout)
                .foregroundStyle(.readableSecondary)
            navigation { model.authorEntered() }
        }
        .onAppear { nameFocused = true }
    }

    // MARK: 4 Fertig

    private var done: some View {
        VStack(spacing: 14) {
            title("Fertig")
            Text("Deine Bibliothek ist eingerichtet. Name, Bibliotheken und Werkzeuge änderst du später in den Einstellungen.")
                .foregroundStyle(.readableSecondary)
                .multilineTextAlignment(.center)
            Button("Zur Bibliothek") { model.finish() }
                .prominentButton()
                .controlSize(.large)
                .keyboardShortcut(.defaultAction)
            Button("Zurück") { model.back() }
                .buttonStyle(.borderless)
        }
    }

    // MARK: Bausteine

    private func title(_ text: LocalizedStringKey) -> some View {
        Text(text)
            .font(.title.bold())
            .multilineTextAlignment(.center)
            .accessibilityAddTraits(.isHeader)
    }

    private func next(_ action: @escaping () -> Void) -> some View {
        Button("Weiter", action: action)
            .prominentButton()
            .controlSize(.large)
            .keyboardShortcut(.defaultAction)
    }

    private func navigation(_ action: @escaping () -> Void) -> some View {
        HStack {
            Button("Zurück") { model.back() }
                .controlSize(.large)
            next(action)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 6)
    }
}

/// Das Symbol der App.
struct AppIconView: View {
    let size: CGFloat

    var body: some View {
        Group {
            #if os(macOS)
            Image(nsImage: NSApplication.shared.applicationIconImage)
                .resizable()
            #else
            if let icon = Self.icon {
                Image(uiImage: icon)
                    .resizable()
                    .clipShape(RoundedRectangle(cornerRadius: size * 0.225, style: .continuous))
            }
            #endif
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    #if os(iOS)
    /// Das größte der flachen Bilder, die Xcode aus dem App-Icon ins Bundle legt.
    private static let icon: UIImage? = {
        let icons =
            Bundle.main.infoDictionary?["CFBundleIcons~ipad"] as? [String: Any]
            ?? Bundle.main.infoDictionary?["CFBundleIcons"] as? [String: Any]
        let primary = icons?["CFBundlePrimaryIcon"] as? [String: Any]
        let files = primary?["CFBundleIconFiles"] as? [String] ?? []
        return files.last.flatMap { UIImage(named: $0) }
    }()
    #endif
}

extension WelcomeModel {
    /// Der erste Start der App, an ihren Bibliotheken.
    static let shared: WelcomeModel = {
        let library = LibraryModel.shared
        #if os(macOS)
        let drive = FileManager.default.homeDirectoryForCurrentUser
            .appending(path: "Library/Mobile Documents/com~apple~CloudDocs", directoryHint: .isDirectory)
        let cloud: CloudAccess = FileManager.default.fileExists(atPath: drive.path) ? .folder(drive) : .off
        #else
        let cloud = CloudAccess.picker
        #endif
        return WelcomeModel(
            hasLibraries: library.shelfError == nil ? library.hasLibraries : nil, cloud: cloud,
            documents: .documentsDirectory,
            add: { folder in
                if let id = library.addLibrary(folder) { return .success(id) }
                let message = library.message ?? String(localized: "Der Ordner lässt sich nicht merken.")
                library.message = nil
                return .failure(WelcomeFailure(message: message))
            },
            remove: { library.removeLibrary($0) },
            open: { library.selection = .library($0) })
    }()
}
