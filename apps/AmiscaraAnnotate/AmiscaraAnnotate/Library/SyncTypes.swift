// Stand des Abgleichs einer Bibliothek für die Ansicht „Sync“ (#36, docs/app.md, Abschnitt
// „Sync“; Datenkonzept 6.5 und 6.6): Geräte, Hinweise und Zeilen in Quarantäne, wie der
// Kern sie liefert, mit Namen und Texten für die Oberfläche. Ohne Typen des Kerns, damit die
// Tests sie mit eigenen Werten prüfen können.
import Foundation

/// Was der Eintrag eines Geräts in `devices/` sagt.
enum SyncEntryState: Equatable, Sendable {
    case ok
    /// Das Gerät hat Logs, aber keinen Eintrag.
    case missing
    /// Noch nicht auf diesem Gerät; das Laden ist angestoßen.
    case evicted
    case unreadable
}

/// Warum eine Zeile in Quarantäne steht.
enum SyncQuarantineReason: Equatable, Sendable {
    case rest, damaged, format, newer, future

    /// Der Grund in Alltagssprache.
    var text: String {
        switch self {
        case .rest: String(localized: "Rest eines abgebrochenen Schreibens, es fehlt nichts")
        case .damaged: String(localized: "Beschädigte Zeile")
        case .format: String(localized: "Zeile gegen das Format")
        case .newer: String(localized: "Zeile einer neueren Version, wird nach einem Update gelesen")
        case .future: String(localized: "Zeile mit einer Zeit in der Zukunft, wird zu ihrer Zeit gelesen")
        }
    }

    /// Ob etwas fehlt oder wartet; ein Rest ist nur ein Hinweis.
    var needsAttention: Bool { self != .rest }
}

/// Fehlende Änderungen zwischen zwei Monatsdateien eines Geräts.
struct SyncGap: Equatable, Sendable {
    /// Monat der früheren Datei, `jjjj-mm`.
    let after: String
    /// Monat der späteren Datei, `jjjj-mm`.
    let before: String
}

/// Ein Gerät der Bibliothek, wie der Kern es sieht.
struct SyncDevice: Equatable, Sendable, Identifiable {
    /// Gerätekennung (UUID).
    let id: String
    let isThisDevice: Bool
    let entry: SyncEntryState
    /// `macos`, `ios`, `windows`, `linux`, `android` oder was eine neuere Version schreibt.
    let platform: String?
    /// Tag in UTC, an dem es zuletzt aktiv war, `jjjj-mm-tt`.
    let active: String?
    /// Ganze Tage von `active` bis heute in UTC.
    let inactiveDays: Int?
    /// Zeit der jüngsten gelesenen Änderung, Millisekunden seit 1970.
    let latestMs: UInt64?
    /// Größe seiner Logs auf diesem Gerät.
    let bytes: UInt64
    let evicted: Int
    let waiting: Int
    let gaps: [SyncGap]
    /// Seit 7 bis 179 Tagen still: Die Ansicht zeigt einen Hinweis.
    let silent: Bool
}

/// Eine Zeile in Quarantäne.
struct SyncQuarantineLine: Equatable, Sendable, Identifiable {
    /// Pfad des Logs relativ zur Bibliothek.
    let path: String
    /// Gerät des Logs, aus dem Pfad.
    let device: String?
    let offset: UInt64
    let reason: SyncQuarantineReason
    /// Seit wann, Millisekunden seit 1970.
    let sinceMs: UInt64

    var id: String { "\(path)#\(offset)" }
}

/// Zustand der Wolke am Knopf der Bibliothek.
enum SyncState: Equatable, Sendable {
    case synced, loading, waiting, attention, readOnly, unreachable, noData

    /// Ob die Wolke orange erscheint: ein Hinweis oder eine Bibliothek nur zum Lesen.
    var isWarning: Bool { self == .attention || self == .readOnly }

    var symbol: String {
        switch self {
        case .synced: "checkmark.icloud"
        case .loading: "arrow.clockwise.icloud"
        case .waiting: "clock.arrow.circlepath"
        case .attention: "exclamationmark.icloud"
        case .readOnly: "lock.icloud"
        case .unreachable: "icloud.slash"
        case .noData: "icloud"
        }
    }

    var label: String {
        switch self {
        case .synced: String(localized: "Abgeglichen")
        case .loading: String(localized: "Lädt")
        case .waiting: String(localized: "Wartet auf Übertragung")
        case .attention: String(localized: "Hinweis")
        case .readOnly: String(localized: "Nur lesen")
        case .unreachable: String(localized: "Ordner nicht erreichbar")
        case .noData: String(localized: "Keine Begleitdaten")
        }
    }
}

/// Der Stand einer Bibliothek für die Ansicht „Sync“.
struct SyncSnapshot: Equatable, Sendable {
    var devices: [SyncDevice]
    var quarantine: [SyncQuarantineLine]
    /// Neuere Formatversion von `library.json`: Die Bibliothek ist nur zum Lesen offen (#158).
    var newerFormat: UInt64? = nil
    /// `library.json` fehlt auf diesem Gerät (#193): Die Bibliothek wartet auf ihre Kennung.
    var libraryMissing = false
    /// Konfliktkopien von `library.json` im Begleitordner, nur zur Erklärung (#193).
    var libraryCopies: [String] = []
    /// Warum die tägliche Sicherung im letzten Abgleich gescheitert ist (#255).
    var backupError: String? = nil

    static let empty = SyncSnapshot(devices: [], quarantine: [])

    /// Nur zum Lesen vor allem anderen; Hinweis, Lücke oder Quarantäne außer einem Rest:
    /// Achtung; sonst wartend, dann ladend, auch solange die Kennung fehlt. Konfliktkopien von
    /// `library.json` ändern den Zustand nicht: Sie bleiben liegen, bis jemand sie löscht.
    var state: SyncState {
        if newerFormat != nil { return .readOnly }
        if devices.contains(where: { $0.silent || !$0.gaps.isEmpty })
            || quarantine.contains(where: \.reason.needsAttention)
        {
            return .attention
        }
        if devices.contains(where: { $0.waiting > 0 }) { return .waiting }
        if libraryMissing || devices.contains(where: { $0.evicted > 0 || $0.entry == .evicted }) {
            return .loading
        }
        return .synced
    }

    /// Logs anderer Geräte, die noch geladen werden, und solche, die auf eine Zeile warten.
    var evicted: Int { devices.reduce(0) { $0 + $1.evicted } }
    var waiting: Int { devices.reduce(0) { $0 + $1.waiting } }

    /// Name eines Geräts nach seinem System; tragen zwei denselben, mit den letzten vier
    /// Zeichen der Kennung.
    func name(of device: SyncDevice) -> String {
        let name = Self.systemName(device.platform)
        let twins = devices.filter { Self.systemName($0.platform) == name }
        guard twins.count > 1 else { return name }
        return "\(name) (\(device.id.suffix(4)))"
    }

    /// Name des Geräts mit der Kennung `id`, „Gerät“ für ein unbekanntes.
    func name(ofID id: String?) -> String {
        guard let id, let device = devices.first(where: { $0.id == id }) else {
            return String(localized: "Gerät")
        }
        return name(of: device)
    }

    /// „heute 10:44“, „gestern 21:10“ oder „15.11.“ für eine Zeit in Millisekunden seit 1970.
    static func when(_ ms: UInt64) -> String {
        let date = Date(timeIntervalSince1970: Double(ms) / 1000)
        let time = date.formatted(date: .omitted, time: .shortened)
        if Calendar.current.isDateInToday(date) { return String(localized: "heute \(time)") }
        if Calendar.current.isDateInYesterday(date) { return String(localized: "gestern \(time)") }
        return date.formatted(.dateTime.day().month(.twoDigits))
    }

    /// Name eines Systems; „iPad“ gilt bis V1.6 auch für das iPhone.
    static func systemName(_ platform: String?) -> String {
        switch platform {
        case "macos": String(localized: "Mac")
        case "ios": String(localized: "iPad")
        case "windows": String(localized: "Windows-PC")
        case "linux": String(localized: "Linux-Rechner")
        case "android": String(localized: "Android-Gerät")
        default: String(localized: "Gerät")
        }
    }

    /// Hinweis, wenn die tägliche Sicherung scheitert (#255), mit dem Grund aus dem Kern.
    static func backupErrorHint(_ detail: String) -> String {
        String(localized: "Die tägliche Sicherung dieser Bibliothek ist gescheitert: \(shownName(detail))")
    }

    /// Ein Tag `jjjj-mm-tt` als `tt.mm.jjjj`; ein anderer Text bleibt, wie er ist.
    static func backupDay(_ date: String) -> String {
        let parts = date.split(separator: "-")
        guard parts.count == 3 else { return date }
        return "\(parts[2]).\(parts[1]).\(parts[0])"
    }

    /// Zeile einer Sicherung in der Liste: Tag, Größe und bei der früheren Kennung ein Zusatz.
    static func backupLine(_ backup: LibraryBackup) -> String {
        let size = Int64(clamping: backup.size).formatted(.byteCount(style: .file))
        let line = "\(backupDay(backup.date)) · \(size)"
        return backup.earlier ? line + " · " + String(localized: "frühere Kennung") : line
    }

    /// Text der Rückfrage vor dem Zurückspielen (#255): Herkunft, Warnung für mehrere Geräte
    /// und bei geteilter Kennung die anderen Bibliotheken.
    static func restoreWarning(library: String, backup: LibraryBackup, sharing: BackupSharing) -> String {
        var text = String(
            localized:
                "Aus der Sicherung der Bibliothek „\(shownName(library))“ kommt zurück, was die Bibliothek nicht mehr kennt. Nur auf einem Gerät zurückspielen: Zurückgespielte Markierungen gelten als neu und gewinnen gegen Änderungen, die dieses Gerät noch nicht gelesen hat."
        )
        if backup.earlier {
            text += " " + String(
                localized: "Die Sicherung gehört zur Kennung, die die Bibliothek vor dem Verlust ihres Begleitordners hatte.")
        }
        if !sharing.shared.isEmpty {
            let names = sharing.shared.map { "„\(shownName($0))“" }.joined(separator: ", ")
            text += " " + String(
                localized:
                    "Dieselbe Kennung trägt auch \(names). Die Sicherung kann Markierungen dieser Bibliothek enthalten.")
        }
        if !sharing.unchecked.isEmpty {
            let names = sharing.unchecked.map { "„\(shownName($0))“" }.joined(separator: ", ")
            text += " " + String(
                localized:
                    "Nicht prüfen ließ sich, ob \(names) dieselbe Kennung trägt (nicht erreichbar oder nicht geladen).")
        }
        return text
    }

    /// Hinweis, solange `library.json` fehlt (#193).
    static var missingIDHint: String {
        String(
            localized:
                "Die Kennung dieser Bibliothek ist auf diesem Gerät noch nicht angekommen. Markierungen gehen schon, Farbbedeutungen lassen sich erst danach ändern."
        )
    }

    /// Erklärung einer Konfliktkopie von `library.json` (#193), mit dem Namen der ersten; nil
    /// ohne Kopie. Fehlt `library.json` selbst, trägt die Kopie die bisherige Kennung: Dann
    /// rät der Hinweis zum Umbenennen statt zum Löschen.
    var copyHint: String? {
        guard let first = libraryCopies.first else { return nil }
        let copy = Self.shownName(first)
        if libraryMissing {
            return String(
                localized:
                    "Eine Kopie „\(copy)“ von library.json liegt im Begleitordner, library.json selbst fehlt. Wer die Kopie in „library.json“ umbenennt, behält die bisherige Kennung samt Farbbedeutungen, statt sie neu anzulegen."
            )
        }
        return String(
            localized:
                "Zwei Geräte haben diese Bibliothek gleichzeitig angelegt. Es gilt „library.json“, die Kopie „\(copy)“ liest die App nicht. Keine Markierung geht verloren. Nur Farbbedeutungen, die ein Gerät vor dem Abgleich geändert hat, können zurückgesetzt sein. Die Kopie darf gelöscht werden."
        )
    }

    /// Ein Dateiname aus dem geteilten Begleitordner, wie er in einem Hinweis erscheint: ohne
    /// Steuer- und Formatzeichen (auch Bidi), doppelte Anführungszeichen und Zeilenumbrüche,
    /// höchstens 80 Zeichen, damit kein Name das Zitat „…“ schließt und den Satz der App
    /// fortschreibt. Apostrophe bleiben, etwa in einem Gerätenamen wie „Frank’s MacBook“.
    static func shownName(_ name: String) -> String {
        let quotes: Set<Character> = [
            "\"", "„", "“", "”", "‟", "«", "»", "‹", "›", "＂", "〝", "〞", "〟", "「", "」", "『", "』",
        ]
        let kept = name.unicodeScalars.filter { scalar in
            switch scalar.properties.generalCategory {
            case .control, .format, .lineSeparator, .paragraphSeparator: false
            default: !quotes.contains(Character(scalar))
            }
        }
        let clean = String(String.UnicodeScalarView(kept))
        return clean.count > 80 ? String(clean.prefix(79)) + "…" : clean
    }

    /// Hinweis zu einem stillen Gerät (Datenkonzept 6.6). „Vom“ passt zu jedem Namen.
    func silentHint(_ device: SyncDevice) -> String {
        let name = name(of: device)
        let days = device.inactiveDays ?? 7
        return String(
            localized:
                "Vom \(name) kam seit \(days) Tagen nichts an. Prüfen Sie, ob der Ordner „Amiscara Annotate“ dort synchronisiert wird."
        )
    }

    /// Hinweis zu fehlenden Änderungen eines Geräts.
    func gapHint(_ device: SyncDevice, _ gap: SyncGap) -> String {
        String(localized: "Vom \(name(of: device)) fehlen Änderungen zwischen \(gap.after) und \(gap.before).")
    }

    /// „1 Datei wird noch geladen · 2 Dateien warten auf Übertragung“, nil ohne beides.
    var transferLine: String? {
        var parts: [String] = []
        if evicted == 1 {
            parts.append(String(localized: "1 Datei wird noch geladen"))
        } else if evicted > 1 {
            parts.append(String(localized: "\(evicted) Dateien werden noch geladen"))
        }
        if waiting == 1 {
            parts.append(String(localized: "1 Datei wartet auf Übertragung"))
        } else if waiting > 1 {
            parts.append(String(localized: "\(waiting) Dateien warten auf Übertragung"))
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// „aktiv heute“, „aktiv gestern“, „aktiv vor 9 Tagen“, ohne Eintrag ein Hinweis darauf.
    static func activeText(_ device: SyncDevice) -> String {
        switch device.entry {
        case .missing: return String(localized: "ohne Geräteeintrag")
        case .evicted: return String(localized: "Eintrag wird geladen")
        case .unreadable: return String(localized: "Eintrag nicht lesbar")
        case .ok: break
        }
        switch device.inactiveDays {
        case nil: return String(localized: "ohne Datum")
        case 0: return String(localized: "aktiv heute")
        case 1: return String(localized: "aktiv gestern")
        case let days?: return String(localized: "aktiv vor \(days) Tagen")
        }
    }
}
