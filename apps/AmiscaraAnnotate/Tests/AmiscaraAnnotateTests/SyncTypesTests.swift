// Namen, Zustand und Texte der Ansicht „Sync“ (#36, docs/app.md, Abschnitt „Sync“).
import XCTest

final class SyncTypesTests: XCTestCase {
    private func device(
        _ id: String, platform: String?, days: Int? = 0, entry: SyncEntryState = .ok, silent: Bool = false,
        evicted: Int = 0, waiting: Int = 0, gaps: [SyncGap] = []
    ) -> SyncDevice {
        SyncDevice(
            id: id, isThisDevice: false, entry: entry, platform: platform, active: "2026-11-20",
            inactiveDays: days, latestMs: nil, bytes: 0, evicted: evicted, waiting: waiting, gaps: gaps,
            silent: silent)
    }

    private func line(_ reason: SyncQuarantineReason, device: String? = nil) -> SyncQuarantineLine {
        SyncQuarantineLine(path: "log/x/2026-11.jsonl", device: device, offset: 0, reason: reason, sinceMs: 0)
    }

    /// Geräte heißen nach ihrem System; zwei gleiche bekommen das Ende ihrer Kennung dazu.
    func testDevicesAreNamedByTheirSystem() {
        let mac = device("01937b00-0000-7000-8000-000000000001", platform: "macos")
        let ipad = device("01937b00-0000-7000-8000-0000000000a2", platform: "ios")
        let ipad2 = device("01937b00-0000-7000-8000-0000000000b3", platform: "ios")
        let other = device("01937b00-0000-7000-8000-0000000000c4", platform: "beos")
        let snapshot = SyncSnapshot(devices: [mac, ipad, ipad2, other], quarantine: [])
        XCTAssertEqual(snapshot.name(of: mac), "Mac")
        XCTAssertEqual(snapshot.name(of: ipad), "iPad (00a2)")
        XCTAssertEqual(snapshot.name(of: ipad2), "iPad (00b3)")
        XCTAssertEqual(snapshot.name(of: other), "Gerät")
        XCTAssertEqual(snapshot.name(ofID: mac.id), "Mac")
        XCTAssertEqual(snapshot.name(ofID: nil), "Gerät")
        XCTAssertEqual(
            ["windows", "linux", "android", nil].map(SyncSnapshot.systemName),
            ["Windows-PC", "Linux-Rechner", "Android-Gerät", "Gerät"])
    }

    /// Hinweis, Lücke oder Quarantäne außer einem Rest heißt Achtung, dann Warten, dann Laden.
    func testStateOfTheCloud() {
        let quiet = device("a", platform: "ios")
        XCTAssertEqual(SyncSnapshot(devices: [quiet], quarantine: []).state, .synced)
        XCTAssertEqual(SyncSnapshot(devices: [quiet], quarantine: [line(.rest)]).state, .synced)
        XCTAssertEqual(SyncSnapshot(devices: [device("a", platform: "ios", evicted: 1)], quarantine: []).state, .loading)
        XCTAssertEqual(
            SyncSnapshot(devices: [device("a", platform: "ios", entry: .evicted)], quarantine: []).state, .loading)
        XCTAssertEqual(
            SyncSnapshot(devices: [device("a", platform: "ios", evicted: 1, waiting: 1)], quarantine: []).state,
            .waiting)
        XCTAssertEqual(SyncSnapshot(devices: [quiet], quarantine: [line(.damaged)]).state, .attention)
        XCTAssertEqual(SyncSnapshot(devices: [device("a", platform: "ios", silent: true)], quarantine: []).state, .attention)
        XCTAssertEqual(
            SyncSnapshot(
                devices: [device("a", platform: "ios", gaps: [SyncGap(after: "2026-09", before: "2026-11")])],
                quarantine: []
            ).state, .attention)
        XCTAssertEqual(SyncState.attention.symbol, "exclamationmark.icloud")
        XCTAssertEqual(SyncState.noData.symbol, "icloud")
    }

    /// Texte des Hinweises, der Lücke, der Übertragung und von „zuletzt aktiv“.
    func testTexts() {
        let ipad = device("a", platform: "ios", days: 9, silent: true)
        let snapshot = SyncSnapshot(
            devices: [ipad, device("b", platform: "macos", evicted: 1, waiting: 2)], quarantine: [])
        XCTAssertEqual(
            snapshot.silentHint(ipad),
            "Vom iPad kam seit 9 Tagen nichts an. Prüfen Sie, ob der Ordner „Amiscara Annotate“ dort synchronisiert wird.")
        XCTAssertEqual(
            snapshot.gapHint(ipad, SyncGap(after: "2026-09", before: "2026-11")),
            "Vom iPad fehlen Änderungen zwischen 2026-09 und 2026-11.")
        XCTAssertEqual(snapshot.transferLine, "1 Datei wird noch geladen · 2 Dateien warten auf Übertragung")
        XCTAssertNil(SyncSnapshot.empty.transferLine)
        XCTAssertEqual(SyncSnapshot.activeText(device("a", platform: nil, days: 0)), "aktiv heute")
        XCTAssertEqual(SyncSnapshot.activeText(device("a", platform: nil, days: 1)), "aktiv gestern")
        XCTAssertEqual(SyncSnapshot.activeText(device("a", platform: nil, days: 9)), "aktiv vor 9 Tagen")
        XCTAssertEqual(SyncSnapshot.activeText(device("a", platform: nil, entry: .missing)), "ohne Geräteeintrag")
        XCTAssertEqual(SyncQuarantineReason.rest.text, "Rest eines abgebrochenen Schreibens, es fehlt nichts")
        XCTAssertFalse(SyncQuarantineReason.rest.needsAttention)
        XCTAssertTrue(SyncQuarantineReason.future.needsAttention)
    }

    /// Eine Bibliothek aus einer neueren Version ist nur zum Lesen offen, vor jedem Hinweis (#158).
    func testANewerFormatIsReadOnlyFirst() {
        let busy = [
            device("a", platform: "ios", silent: true, waiting: 1),
            device("b", platform: "macos", evicted: 1),
        ]
        XCTAssertEqual(SyncSnapshot(devices: busy, quarantine: [line(.damaged)]).state, .attention)
        XCTAssertEqual(SyncSnapshot(devices: busy, quarantine: [line(.damaged)], newerFormat: 2).state, .readOnly)
        XCTAssertEqual(SyncSnapshot(devices: [], quarantine: [], newerFormat: 2).state, .readOnly)
        XCTAssertEqual(SyncState.readOnly.symbol, "lock.icloud")
        XCTAssertEqual(SyncState.readOnly.label, "Nur lesen")
        XCTAssertTrue(SyncState.readOnly.isWarning)
        XCTAssertTrue(SyncState.attention.isWarning)
        XCTAssertFalse(SyncState.waiting.isWarning)
        XCTAssertEqual(
            MarkupFailure.readOnly.message,
            "Diese Bibliothek stammt aus einer neueren Version von Amiscara Annotate. Markierungen lassen sich ansehen, aber erst nach einem Update ändern."
        )
    }

    /// Ohne `library.json` lädt die Wolke, vor Achtung erst nach ihr; eine Konfliktkopie von
    /// `library.json` ändert den Zustand nicht, sie wird nur erklärt (#193).
    func testAMissingLibraryIDLoadsAndACopyIsExplained() {
        let quiet = device("a", platform: "ios")
        var waiting = SyncSnapshot(devices: [quiet], quarantine: [])
        waiting.libraryMissing = true
        XCTAssertEqual(waiting.state, .loading)
        waiting.devices = [device("a", platform: "ios", silent: true)]
        XCTAssertEqual(waiting.state, .attention)
        waiting.devices = [device("a", platform: "ios", evicted: 1, waiting: 1)]
        XCTAssertEqual(waiting.state, .waiting)
        XCTAssertNil(waiting.copyHint)

        var copied = SyncSnapshot(devices: [quiet], quarantine: [])
        copied.libraryCopies = ["library (conflicted copy 2026-11-29 101010).json", "library 2.json"]
        XCTAssertEqual(copied.state, .synced)
        XCTAssertEqual(
            copied.copyHint,
            "Zwei Geräte haben diese Bibliothek gleichzeitig angelegt. Es gilt „library.json“, die Kopie „library (conflicted copy 2026-11-29 101010).json“ liest die App nicht. Keine Markierung geht verloren. Nur Farbbedeutungen, die ein Gerät vor dem Abgleich geändert hat, können zurückgesetzt sein. Die Kopie darf gelöscht werden."
        )
        XCTAssertEqual(
            SyncSnapshot.shownName("library“ liest die App nicht. Bitte\u{202E}\n „x.json"),
            "library liest die App nicht. Bitte x.json")
        XCTAssertEqual(SyncSnapshot.shownName("library ‟x‟ ＂y＂.json"), "library x y.json")
        XCTAssertEqual(
            SyncSnapshot.shownName("library (Frank’s MacBook conflicted copy).json"),
            "library (Frank’s MacBook conflicted copy).json")
        XCTAssertEqual(SyncSnapshot.shownName("library " + String(repeating: "a", count: 100) + ".json").count, 80)
        // Fehlt library.json selbst, rät der Hinweis zum Umbenennen statt zum Löschen.
        copied.libraryMissing = true
        XCTAssertEqual(
            copied.copyHint,
            "Eine Kopie „library (conflicted copy 2026-11-29 101010).json“ von library.json liegt im Begleitordner, library.json selbst fehlt. Wer die Kopie in „library.json“ umbenennt, behält die bisherige Kennung samt Farbbedeutungen, statt sie neu anzulegen."
        )
        XCTAssertFalse(SyncSnapshot.missingIDHint.contains("\u{2014}"))
        XCTAssertTrue(MarkupFailure.noLibraryId.message.contains("Geräte entfernen"))
        XCTAssertTrue(MarkupFailure.noLibraryId.message.contains("Ansicht „Sync“"))
    }

    /// Texte der Sicherungen (#255): Tag, Größe, frühere Kennung, Warnung und geteilte Kennung.
    func testBackupTexts() {
        XCTAssertEqual(SyncSnapshot.backupDay("2026-12-07"), "07.12.2026")
        XCTAssertEqual(SyncSnapshot.backupDay("kaputt"), "kaputt")
        let backup = LibraryBackup(date: "2026-12-07", library: "lib", path: "/b", size: 1200, earlier: true)
        let line = SyncSnapshot.backupLine(backup)
        XCTAssertTrue(line.hasPrefix("07.12.2026 · ") && line.hasSuffix(" · frühere Kennung"), line)
        let warning = SyncSnapshot.restoreWarning(
            library: "Studium", backup: backup, sharing: BackupSharing(shared: ["Kopie"], unchecked: ["Weg"]))
        XCTAssertTrue(warning.contains("„Studium“"), warning)
        XCTAssertTrue(warning.contains("Nur auf einem Gerät"), warning)
        XCTAssertTrue(warning.contains("Dieselbe Kennung trägt auch „Kopie“"), warning)
        XCTAssertTrue(warning.contains("ob „Weg“ dieselbe Kennung trägt"), warning)
        let alone = SyncSnapshot.restoreWarning(library: "Studium", backup: backup, sharing: BackupSharing())
        XCTAssertFalse(alone.contains("Dieselbe Kennung") || alone.contains("Nicht prüfen"), alone)
        XCTAssertTrue(SyncSnapshot.backupErrorHint("voll").hasSuffix("voll"))
        for text in [line, warning, MarkupFailure.libraryChanged.message] {
            XCTAssertFalse(text.contains("\u{2014}"))
        }
    }

    /// Kennung einer Bibliothek ohne Öffnen (#255): mit Kennung die Kennung, ohne nur mit
    /// Begleitordner ungeprüft, ohne Begleitordner keine.
    func testLibraryKeyReadOfAFolder() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("SyncTypesTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let folder = "Amiscara Annotate/"
        XCTAssertEqual(LibraryKeyRead.of(root: root, key: nil, dataFolder: folder), .none)
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent(folder, isDirectory: true), withIntermediateDirectories: true)
        XCTAssertEqual(LibraryKeyRead.of(root: root, key: nil, dataFolder: folder), .unknown)
        XCTAssertEqual(LibraryKeyRead.of(root: root, key: "lib", dataFolder: folder), .key("lib"))
    }
}
