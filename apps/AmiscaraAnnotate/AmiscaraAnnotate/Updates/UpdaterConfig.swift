import Foundation

/// Ob sich diese Fassung selbst aktualisieren kann (#56, docs/release.md). Ohne Sparkle, getestet.
enum UpdaterConfig {
    /// Wahr nur für ein App-Bundle mit einem Feed über https und einem echten öffentlichen
    /// Schlüssel; der Platzhalter in `project.yml` beginnt mit `__`.
    static func isConfigured(path: String, info: [String: Any]) -> Bool {
        guard path.hasSuffix(".app"),
            let feed = info["SUFeedURL"] as? String, feed.hasPrefix("https://"),
            let key = info["SUPublicEDKey"] as? String, !key.hasPrefix("__")
        else { return false }
        // Ein öffentlicher Ed25519-Schlüssel hat 32 Bytes.
        return Data(base64Encoded: key)?.count == 32
    }
}
