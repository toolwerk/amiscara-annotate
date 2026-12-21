import Foundation
import Observation

/// Was das Einbetten einer offenen Datei schreiben würde und was die Datei erlaubt (#48,
/// docs/einbetten.md).
struct EmbedInfo: Equatable, Sendable {
    /// Markierungen an Text.
    var markups = 0
    /// Notizen und Textfelder.
    var notes = 0
    /// Formen und Freihand.
    var drawings = 0
    /// Ausgelassene: aus dem PDF übernommen und unverändert, verwaist, ohne Bild.
    var skipped = 0
    /// Signiert: nie ins Original, als Kopie nur nach Bestätigung.
    var signed = false
    /// Verschlüsselt: kein Einbetten.
    var encrypted = false
    /// Dieses Gerät darf ins Original schreiben (Einbett-Gerät, Datei der Bibliothek).
    var writable = false
    /// Eine Einbettung lässt sich zurücknehmen.
    var undoable = false
    /// Dieses Gerät ist das Einbett-Gerät der Bibliothek.
    var thisDevice = false
    /// Die Bibliothek nennt ein Einbett-Gerät; ohne Vorgaben (noch unterwegs) keines.
    var hasEmbedDevice = false
    /// Die Datei liegt in einer Bibliothek (keine Einzeldatei).
    var inLibrary = false
    /// Die Bibliothek bettet beim Schließen eines Dokuments ein (#49).
    var autoEmbed = false

    /// Alles, was geschrieben würde.
    var total: Int { markups + notes + drawings }
}

/// Was „In PDF schreiben“ getan hat.
enum EmbedResult: Equatable, Sendable {
    /// Das Original ist neu geschrieben.
    case original
    /// Die Kopie, die auf den Dialog zum Sichern wartet.
    case copy(Data)
    /// Das PDF enthält schon alles: nichts geschrieben.
    case nothing
}

/// Was „Einbettung zurücknehmen“ getan hat.
enum EmbedUndone: Equatable, Sendable {
    /// Das letzte Update ist abgeschnitten: die Datei ist wieder die Fassung davor.
    case cut
    /// Die Datei wurde danach geändert: so viele eigene Annotationen sind herausgenommen.
    case removed(Int)
    /// Nichts zurückzunehmen.
    case nothing

    /// Meldung, wenn es nichts zurückzunehmen gab.
    static var nothingMessage: String {
        String(localized: "In der Datei steht keine Einbettung, die sich zurücknehmen lässt.")
    }
}

extension MarkupFailure {
    /// Meldung zu einem Fehler beim Einbetten: Ein Fehler des Kerns betrifft das PDF, nicht
    /// eine Markierung.
    var embedMessage: String {
        if case .failed(let detail) = self {
            return String(localized: "Das PDF ließ sich nicht schreiben: \(detail)")
        }
        return message
    }

    /// Meldung zu einem Fehler beim Umschalten einer Einstellung der Bibliothek.
    var settingMessage: String {
        if case .failed(let detail) = self {
            return String(localized: "Die Einstellung ließ sich nicht sichern: \(detail)")
        }
        return message
    }
}

/// Bettet die Markierungen einer Datei ins PDF ein; in der App `CoreMarkupStore`, in den Tests
/// eine Attrappe. `source` ist der volle Pfad der offenen Datei.
protocol PDFEmbedder: AnyObject, Sendable {
    func embedInfo(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, source: String, inLibrary: Bool
    ) async throws(MarkupFailure) -> EmbedInfo
    /// Schreibt eine Kopie nach `target`; die Zahl der geschriebenen und entfernten
    /// Annotationen, ohne beide entsteht keine Datei.
    func embedCopy(
        of ref: any MarkupDocumentRef, in document: any OpenedDocument, source: String, target: String,
        allowSigned: Bool
    ) async throws(MarkupFailure) -> Int
    /// Schreibt ins Original; die Zahl der geschriebenen und entfernten Annotationen, ohne
    /// beide bleibt die Datei, wie sie ist.
    func embedOriginal(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async throws(MarkupFailure)
        -> Int
    func undoEmbedding(of ref: any MarkupDocumentRef) async throws(MarkupFailure) -> EmbedUndone
    /// Ob „Einbettung zurücknehmen“ etwas finden kann, ohne die Datei zu lesen.
    func canUndoEmbedding(of ref: any MarkupDocumentRef) async -> Bool
    /// Macht dieses Gerät zum Einbett-Gerät der Bibliothek.
    func becomeEmbedDevice() async throws(MarkupFailure)
    /// Schaltet das Einbetten beim Schließen für die ganze Bibliothek ein oder aus (#49).
    func setAutoEmbed(_ on: Bool) async throws(MarkupFailure)
    /// Das Dokument ist geschlossen: bettet ein, wenn die Bibliothek es verlangt und dieses
    /// Gerät ihr Einbett-Gerät ist (#49). true, wenn die Datei neu geschrieben ist; ein Fehler
    /// steht im Fehlerprotokoll.
    func autoEmbed(of ref: any MarkupDocumentRef, in document: any OpenedDocument) async -> Bool
}

/// Der Dialog „In PDF schreiben“ (#48, docs/app.md, Abschnitt „Einbetten“): Anzahl je Art,
/// Original aktualisieren (nur auf dem Einbett-Gerät) oder Kopie exportieren, die Warnung bei
/// signierten PDFs und das Umstellen des Einbett-Geräts.
@MainActor
@Observable
final class EmbedModel {
    enum Target: Hashable {
        case original
        case copy
    }

    /// Stand der Datei; nach dem Umstellen des Einbett-Geräts neu gelesen.
    private(set) var info: EmbedInfo
    /// Gewähltes Ziel.
    var target: Target
    /// Name der Datei ohne Endung, für die Kopie „<Name> (annotiert).pdf“.
    let fileStem: String
    /// Läuft gerade ein Schreiben.
    private(set) var busy = false
    /// Meldung zum letzten gescheiterten Schritt; nichts wurde geschrieben.
    var message: String?
    /// Die fertige Kopie, die auf den Dialog zum Sichern wartet.
    var copy: Data?
    /// Das Original ist geschrieben oder zurückgenommen: das Sheet schließt.
    private(set) var done = false

    @ObservationIgnored private let embed: @MainActor (Target, Bool) async throws(MarkupFailure) -> EmbedResult
    @ObservationIgnored private let switchDevice: @MainActor () async throws(MarkupFailure) -> EmbedInfo
    @ObservationIgnored private let undo: (@MainActor () async throws(MarkupFailure) -> EmbedUndone)?
    @ObservationIgnored private let switchAutoEmbed: (@MainActor (Bool) async throws(MarkupFailure) -> Void)?

    /// `embed` schreibt ins Ziel, mit Erlaubnis für signierte PDFs, und gibt bei der Kopie ihre
    /// Bytes zurück, `.nothing`, wenn das PDF schon alles enthält; `switchDevice` stellt das Einbett-Gerät um und liest den Stand neu;
    /// `undo` nimmt die letzte Einbettung ins Original zurück und öffnet die Datei neu;
    /// `switchAutoEmbed` schaltet das Einbetten beim Schließen für die Bibliothek um.
    init(
        info: EmbedInfo, fileName: String,
        embed: @escaping @MainActor (Target, Bool) async throws(MarkupFailure) -> EmbedResult,
        switchDevice: @escaping @MainActor () async throws(MarkupFailure) -> EmbedInfo,
        undo: (@MainActor () async throws(MarkupFailure) -> EmbedUndone)? = nil,
        switchAutoEmbed: (@MainActor (Bool) async throws(MarkupFailure) -> Void)? = nil
    ) {
        self.info = info
        fileStem = (fileName as NSString).deletingPathExtension
        target = info.writable ? .original : .copy
        self.embed = embed
        self.switchDevice = switchDevice
        self.undo = undo
        self.switchAutoEmbed = switchAutoEmbed
    }

    /// Name der Kopie.
    var copyName: String { String(localized: "\(fileStem) (annotiert).pdf") }

    /// Ob das Original wählbar ist.
    var canWriteOriginal: Bool { info.writable }

    /// Ob dieses Gerät Einbett-Gerät werden kann: Datei einer Bibliothek, ein anderes ist es.
    var canBecomeEmbedDevice: Bool { info.inLibrary && !info.thisDevice }

    /// Ob der Schalter „Beim Schließen automatisch einbetten“ im Dialog steht: nur auf dem
    /// Einbett-Gerät der Bibliothek (#49).
    var canSetAutoEmbed: Bool { switchAutoEmbed != nil && info.inLibrary && info.thisDevice }

    /// Ob „In PDF schreiben“ geht. Auch ohne etwas Neues: Das Einbetten nimmt dann noch
    /// gelöschte oder geänderte Annotationen aus dem PDF und ändert sonst nichts.
    var canEmbed: Bool {
        !busy && !info.encrypted && (target == .copy || canWriteOriginal)
    }

    /// Ob „Einbettung zurücknehmen“ im Dialog steht, für das iPad ohne Menüleiste.
    var canUndo: Bool { undo != nil && info.writable && info.undoable }

    /// Ob vor dem Schreiben bestätigt werden muss, dass die Kopie die Signatur bricht.
    var needsSignedConfirmation: Bool { target == .copy && info.signed }

    /// Schreibt; `allowSigned` nach der Bestätigung für ein signiertes PDF. Ohne sie schreibt
    /// es für ein signiertes PDF nichts.
    func run(allowSigned: Bool = false) async {
        guard canEmbed, allowSigned || !needsSignedConfirmation else { return }
        busy = true
        defer { busy = false }
        do throws(MarkupFailure) {
            switch try await embed(target, allowSigned) {
            case .original: done = true
            case .copy(let data): copy = data
            case .nothing:
                message = String(localized: "Nichts zu schreiben: Das PDF enthält schon alle Annotationen.")
            }
        } catch {
            message = error.embedMessage
        }
    }

    /// Nimmt die letzte Einbettung ins Original zurück; danach schließt das Sheet.
    func undoEmbedding() async {
        guard canUndo, !busy, let undo else { return }
        busy = true
        defer { busy = false }
        do throws(MarkupFailure) {
            switch try await undo() {
            case .cut, .removed: done = true
            case .nothing: message = EmbedUndone.nothingMessage
            }
        } catch {
            message = error.embedMessage
        }
    }

    /// Schaltet das Einbetten beim Schließen um; scheitert es, bleibt der alte Wert.
    func setAutoEmbed(_ on: Bool) async {
        guard canSetAutoEmbed, !busy, on != info.autoEmbed, let switchAutoEmbed else { return }
        busy = true
        defer { busy = false }
        do throws(MarkupFailure) {
            try await switchAutoEmbed(on)
            info.autoEmbed = on
        } catch {
            message = error.settingMessage
        }
    }

    /// Macht dieses Gerät zum Einbett-Gerät; danach ist das Original wählbar.
    func becomeEmbedDevice() async {
        busy = true
        defer { busy = false }
        do throws(MarkupFailure) {
            info = try await switchDevice()
            if info.writable { target = .original }
        } catch {
            message = error.embedMessage
        }
    }
}
