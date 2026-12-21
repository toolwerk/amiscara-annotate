import SwiftUI

/// „Über“: Name, Version und Lizenz der App.
struct AboutSettings: View {
    /// Text aus `LICENSE` des Repos, als Ressource im Bundle.
    private static let license: String = {
        guard let url = Bundle.main.url(forResource: "LICENSE", withExtension: nil),
            let text = try? String(contentsOf: url, encoding: .utf8)
        else { return "" }
        return text
    }()

    private var version: String {
        let info = Bundle.main.infoDictionary
        let short = info?["CFBundleShortVersionString"] as? String ?? ""
        let build = info?["CFBundleVersion"] as? String ?? ""
        return String(localized: "Version \(short) (Build \(build))")
    }

    var body: some View {
        Form {
            Section {
                HStack(spacing: 14) {
                    AppIconView(size: 64)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Amiscara Annotate").font(.title2.bold())
                        Text(verbatim: version)
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                            .textSelection(.enabled)
                    }
                }
            }
            Section("MIT-Lizenz") {
                Text(verbatim: Self.license)
                    .font(.callout)
                    .textSelection(.enabled)
            }
        }
    }
}
