// Gemerkte Passwörter geschützter PDFs, nur im Schlüsselbund des Geräts.
// Ohne die erzeugten Typen, damit die Tests ohne den Kern auskommen.
import CryptoKit
import Foundation
import Security
import os

/// Prüfsumme des Inhalts einer Datei: An ihr hängt ein gemerktes Passwort, damit es
/// nach Umbenennen oder Verschieben weiter gilt.
enum FileFingerprint {
    private static let blockSize = 1 << 20

    /// SHA-256 des Inhalts, als Hex in Kleinbuchstaben, in Blöcken von 1 MiB gelesen.
    static func sha256(of url: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hasher = SHA256()
        while let block = try handle.read(upToCount: blockSize), !block.isEmpty {
            hasher.update(data: block)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }
}

/// Ablage gemerkter Passwörter, Schlüssel ist die Prüfsumme der Datei. Nichts wirft:
/// Ein Fehler der Ablage heißt nur, dass die App wieder fragt.
protocol PasswordStore: Sendable {
    func password(for fingerprint: String) -> String?
    /// Merkt das Passwort; `label` ist der Name des Eintrags in der Schlüsselbundverwaltung.
    func save(_ password: String, for fingerprint: String, label: String)
    func remove(for fingerprint: String)
}

/// Einträge `kSecClassGenericPassword` mit der Prüfsumme als Account, nur auf diesem
/// Gerät (ohne iCloud-Schlüsselbund).
/// Auf dem Mac im Anmelde-Schlüsselbund: Der Datenschutz-Schlüsselbund verlangt ein
/// Entitlement, das die Fassung mit Developer ID ohne Provisioning-Profil nicht hat.
struct KeychainPasswordStore: PasswordStore {
    /// Die Messfassung (#52) liest und löscht nie die gemerkten Passwörter der installierten App.
    #if BENCH
    static let defaultService = "net.staude.amiscara.annotate.bench.pdf-password"
    #else
    static let defaultService = "net.staude.amiscara.annotate.pdf-password"
    #endif

    private static let logger = Logger(
        subsystem: "net.staude.amiscara.annotate", category: "keychain")

    let service: String

    init(service: String = Self.defaultService) {
        self.service = service
    }

    func password(for fingerprint: String) -> String? {
        var query = baseQuery(fingerprint)
        query[kSecReturnData] = true
        query[kSecMatchLimit] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        switch status {
        case errSecSuccess:
            guard let data = result as? Data, let password = String(data: data, encoding: .utf8)
            else {
                Self.logger.error("Eintrag ohne lesbares Passwort")
                return nil
            }
            return password
        case errSecItemNotFound:
            return nil
        default:
            Self.log("Lesen", status)
            return nil
        }
    }

    func save(_ password: String, for fingerprint: String, label: String) {
        let data = Data(password.utf8)
        var item = baseQuery(fingerprint)
        item[kSecValueData] = data
        item[kSecAttrLabel] = label
        item[kSecAttrAccessible] = kSecAttrAccessibleWhenUnlocked
        let status = SecItemAdd(item as CFDictionary, nil)
        switch status {
        case errSecSuccess:
            return
        case errSecDuplicateItem:
            let update: [CFString: Any] = [kSecValueData: data, kSecAttrLabel: label]
            let updated = SecItemUpdate(
                baseQuery(fingerprint) as CFDictionary, update as CFDictionary)
            if updated != errSecSuccess { Self.log("Aktualisieren", updated) }
        default:
            Self.log("Speichern", status)
        }
    }

    func remove(for fingerprint: String) {
        let status = SecItemDelete(baseQuery(fingerprint) as CFDictionary)
        if status != errSecSuccess, status != errSecItemNotFound { Self.log("Löschen", status) }
    }

    /// Zahl der gemerkten Passwörter, nil, wenn sich der Schlüsselbund nicht lesen lässt; liest
    /// nur die Einträge, nie ein Passwort.
    func count() -> Int? { fingerprints()?.count }

    /// Vergisst alle gemerkten Passwörter dieser App; false, wenn eines blieb oder sich das
    /// nicht prüfen lässt.
    @discardableResult
    func removeAll() -> Bool {
        // Einzeln: Der Anmelde-Schlüsselbund des Mac löscht je Aufruf nur einen Eintrag.
        for fingerprint in fingerprints() ?? [] { remove(for: fingerprint) }
        return fingerprints()?.isEmpty == true
    }

    /// Prüfsummen aller Einträge dieses Diensts, nil bei einem Fehler des Schlüsselbunds.
    private func fingerprints() -> [String]? {
        let query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecMatchLimit: kSecMatchLimitAll,
            kSecReturnAttributes: true,
        ]
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess else {
            if status == errSecItemNotFound { return [] }
            Self.log("Auflisten", status)
            return nil
        }
        let items = result as? [[CFString: Any]] ?? []
        return items.compactMap { $0[kSecAttrAccount] as? String }
    }

    private func baseQuery(_ fingerprint: String) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: fingerprint]
    }

    /// Nur Vorgang und Statuscode, nie das Passwort.
    private static func log(_ operation: String, _ status: OSStatus) {
        logger.error("\(operation, privacy: .public) im Schlüsselbund gescheitert: \(status, privacy: .public)")
    }
}
