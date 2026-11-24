// Ausschluss von Sicherungen (docs/datenkonzept.md, Abschnitte 6.1 und 10; docs/app.md,
// „Markierungen“): die Gerätekennung, damit ein wiederhergestelltes Gerät eine neue bekommt,
// und der lokale Zwischenstand im Cache, der sich aus den Logs neu aufbauen lässt. Die Logs
// liegen im Bibliotheksordner und gehören in die Sicherung.
import Foundation

enum BackupExclusion {
    /// Schließt die Datei oder den Ordner `url` von Sicherungen aus (Time Machine, iCloud-
    /// Backup). Ein Ordner muss da sein; der Ausschluss gilt für alles darin.
    static func exclude(_ url: URL) throws {
        var url = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try url.setResourceValues(values)
    }

    /// Ob `url` von Sicherungen ausgeschlossen ist; frisch gelesen, ohne zwischengespeicherte
    /// Werte.
    static func isExcluded(_ url: URL) -> Bool {
        let fresh = URL(fileURLWithPath: url.path)
        return (try? fresh.resourceValues(forKeys: [.isExcludedFromBackupKey]))?.isExcludedFromBackup ?? false
    }
}
