// Messung der Zielwerte (#52, docs/messwerte.md): der Eintrag „Bibliothek sichtbar“ beim
// Start und in der Messfassung die Bibliothek aus dem Startargument.
import Foundation
import os

@MainActor
enum BenchLaunch {
    static let startupLogger = Logger(subsystem: "net.staude.amiscara.annotate", category: "startup")
    private static var libraryShown = false

    /// Nur in der Messfassung (Konfiguration Bench): `-benchLibrary <pfad>` fügt den Ordner
    /// als Bibliothek hinzu, wenn es ihn noch nicht als Bibliothek gibt. Ohne das Argument
    /// und in der normalen App tut es nichts.
    static func apply(arguments: [String] = ProcessInfo.processInfo.arguments) {
        #if BENCH
        guard let index = arguments.firstIndex(of: "-benchLibrary"), arguments.indices.contains(index + 1)
        else { return }
        let url = URL(fileURLWithPath: arguments[index + 1], isDirectory: true)
        let library = LibraryModel.shared
        let path = LibraryModel.canonicalPath(url)
        let known = library.libraries.contains { entry in
            entry.knownPath == path || entry.url.map(LibraryModel.canonicalPath) == path
        }
        if !known { library.addLibrary(url) }
        #endif
    }

    /// Die Bibliotheksansicht ist erschienen: einmal je Prozess „Bibliothek sichtbar nach
    /// N ms“ ab dem Start des Prozesses.
    static func libraryAppeared() {
        guard !libraryShown else { return }
        libraryShown = true
        guard let start = processStart() else { return }
        let milliseconds = Int((Date().timeIntervalSince(start) * 1000).rounded())
        startupLogger.info("Bibliothek sichtbar nach \(milliseconds) ms")
    }

    /// Startzeit des eigenen Prozesses laut Kern, nil, wenn sie sich nicht lesen lässt.
    static func processStart() -> Date? {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0, size > 0 else { return nil }
        let time = info.kp_proc.p_un.__p_starttime
        guard time.tv_sec > 0 else { return nil }
        return Date(timeIntervalSince1970: Double(time.tv_sec) + Double(time.tv_usec) / 1_000_000)
    }
}
