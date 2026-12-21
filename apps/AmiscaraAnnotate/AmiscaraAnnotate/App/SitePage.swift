import Foundation

/// Webseiten der App aus `site/` (#55, docs/release.md, Abschnitt „Webseiten“). Getestet.
enum SitePage: String, CaseIterable {
    case privacy = "datenschutz.html"
    case support = "support.html"

    /// `nil`, solange in `project.yml` bei `AmiscaraSiteURL` der Platzhalter steht: Dann gibt es
    /// die Seiten noch nicht, und die App zeigt keinen Link ins Leere.
    func url(info: [String: Any]) -> URL? {
        guard let text = info["AmiscaraSiteURL"] as? String, text.hasPrefix("https://"),
            text.hasSuffix("/"), let base = URL(string: text)
        else { return nil }
        return base.appending(path: rawValue)
    }
}
