// Markierungen einer Hälfte: was die offene Datei für die Bibliothek ist, ihre
// Markierungen, die Auswahl im Text, das Menü und die Notiz (docs/app.md, Abschnitt
// „Markierungen“), dazu Werkzeug, Notizen, Textfelder und Formen (Abschnitt „Notizen,
// Textfelder und Formen“), die Freihand (Abschnitt „Freihand“), Radierer und Rückgängig
// (Abschnitt „Werkzeugleiste, Palette und Rückgängig“), Tags und Lesezeichen (Abschnitt
// „Annotationsliste und Lesezeichen“). Ohne die Typen des Kerns, die Tests geben eine
// Attrappe des Stores.
import CoreGraphics
import Foundation
import Observation
import os
#if os(macOS)
import AppKit
#else
import UIKit
#endif

@MainActor
@Observable
final class MarkupModel {
    /// Ob und wie die offene Datei Markierungen bekommen kann.
    enum Availability: Equatable {
        /// Kein Dokument offen.
        case none
        /// Ohne Bibliotheken der App (kein Kern): keine Markierungen.
        case outsideLibrary
        /// Die Datei liegt in einer Bibliothek, die gerade nicht erreichbar ist: Markieren geht
        /// erst wieder mit ihr (#164).
        case unreachable
        /// Die Datei wird erkannt.
        case loading
        /// Markieren geht.
        case ready
        /// Kopie eines Dokuments: erst nach „Als eigenes Dokument übernehmen“.
        case copy
        /// Passt zu mehreren Dokumenten: erst nach „Dokument wählen…“ (#164).
        case ambiguous
        /// Erkennen gescheitert, mit Meldung.
        case failed(String)
    }

    /// Wofür das Menü steht.
    enum MenuTarget: Equatable {
        case selection
        case markup(String)
    }

    /// Das Menü an `location` (Punkte der Kachelansicht, oben links 0).
    struct Menu: Equatable {
        let target: MenuTarget
        let location: CGPoint
        /// Mit der Tastatur geöffnet: der Fokus geht auf den ersten Knopf.
        var fromKeyboard = false
    }

    /// Wo eine Pop-up-Notiz entsteht, bevor ihr erstes Zeichen sie anlegt.
    struct NotePlace: Equatable {
        let page: Int
        /// Mitte des Symbols, Punkte der Seite.
        let point: CGPoint
        let color: String
    }

    /// Die offene Notiz einer Markierung, Form oder Pop-up-Notiz.
    struct NoteEditor: Equatable {
        /// Kennung der Annotation; bei einer neuen Pop-up-Notiz ein Platzhalter bis zum
        /// ersten Zeichen (`place`).
        var markup: String
        var text: String
        /// Wo das Fenster der Notiz steht (Punkte der Kachelansicht).
        let location: CGPoint
        /// Ob gerade getippt wird (Klartext) oder die Notiz gezeigt (Markdown).
        var editing: Bool
        /// Gesetzt für eine neue Pop-up-Notiz, die noch nicht angelegt ist.
        var place: NotePlace? = nil
    }

    /// Werkzeug der Werkzeugleiste; ohne Werkzeug gilt die Auswahl.
    enum Tool: Equatable, Hashable {
        case note
        case textbox
        /// Rechteck, Ellipse, Linie oder Pfeil.
        case shape(MarkupType)
        /// Freihand mit Stift, Marker oder Füller; bleibt nach jedem Strich aktiv.
        case ink(InkTool)
        /// Markieren an Text: eine Auswahl wird ohne Menü markiert; bleibt aktiv.
        case text(MarkupType)
        /// Hand (Mac): Ziehen schiebt die Seiten; bleibt aktiv.
        case hand
        /// Radierer: löscht ganze Striche der Freihand, ein Zug ist ein Schritt; bleibt aktiv.
        case eraser

        /// Die Art, die ein Klick oder Ziehen auf der Seite anlegt: Notiz, Textfeld, Form; nil
        /// für die übrigen Werkzeuge, die nach Gebrauch aktiv bleiben.
        var placedType: MarkupType? {
            switch self {
            case .note: .note
            case .textbox: .textbox
            case .shape(let type): type
            case .ink, .text, .hand, .eraser: nil
            }
        }

        /// Die Stiftart der Freihand; nil für jedes andere Werkzeug.
        var inkTool: InkTool? {
            if case .ink(let tool) = self { tool } else { nil }
        }
    }

    /// Wie die Ansicht den nächsten Strich der Freihand zeichnet.
    struct InkStyle: Equatable {
        let tool: InkTool
        let color: String
        /// Sichtbare Breite des Strichs in Punkten der Seite (#212).
        var width: CGFloat
    }

    /// Ein laufender Zug des Radierers auf der Seite `page`.
    struct Erasing: Equatable {
        let serial: Int
        let page: Int
        /// Wie weit neben einem Strich der Radierer noch trifft, in Punkten der Seite.
        let reach: CGFloat
        var last: CGPoint
        /// Getroffene Striche in ihrer Reihenfolge; sie sind bis zum Ende des Zugs verborgen.
        var hits: [String] = []
    }

    /// Das offene Textfeld: ein Feld zum Tippen über seiner Stelle auf der Seite.
    struct TextBoxEditor: Equatable {
        /// Nummer des geöffneten Felds; bleibt, wenn das erste Zeichen es anlegt.
        let key: Int
        /// Kennung der Annotation; nil, bis das erste Zeichen das Textfeld anlegt.
        var markup: String?
        let page: Int
        /// Lage auf der Seite; die Höhe wächst mit dem Text.
        var rect: CGRect
        var text: String
        let fontSize: CGFloat
        let color: String
        /// Höhe beim Öffnen: kleiner wird das Feld beim Tippen nicht.
        var minHeight: CGFloat = 0
        /// Wo die obere linke Ecke des Felds in der Kachelansicht steht, und der Zoom dabei.
        let origin: CGPoint
        let zoom: CGFloat
    }

    /// Ein laufendes Ziehen: anlegen mit dem Werkzeug, verschieben oder an einem Anfasser
    /// die Größe ändern.
    private struct ShapeDrag {
        enum Kind {
            case create(MarkupType)
            case move(id: String, original: ShapeGeometry)
            case resize(id: String, handle: Int, original: ShapeGeometry)
            /// Freihand verschieben: ihre Striche vor dem Ziehen und deren Mittellinien.
            case moveInk(id: String, original: [InkStroke], bounds: CGRect)
        }
        let kind: Kind
        let page: Int
        let start: CGPoint
        let location: CGPoint
        let zoom: CGFloat
        var geometry: ShapeGeometry
        var current: CGPoint
        /// Weg der Freihand beim Verschieben.
        var delta: CGSize = .zero
    }

    private(set) var availability: Availability = .none
    private(set) var markups: [MarkupItem] = []
    /// Zählt hoch, wenn die PDF-Engine Annotationen des PDFs ausgeblendet hat, weil sie als
    /// Markierungen übernommen sind: Die Ansicht rendert dann alle Kacheln neu (docs/app.md,
    /// Abschnitt „Annotationen aus dem PDF“). Nur wachsend, über alle Dokumente der Hälfte.
    private(set) var pdfRevision = 0
    /// Lesezeichen der Datei, nach Seite.
    private(set) var bookmarks: [BookmarkItem] = []
    /// Markierungen ohne Platz in dieser Fassung der Datei, nach Seite (#37, docs/app.md,
    /// Abschnitt „Neue Fassung“).
    private(set) var orphans: [OrphanItem] = []
    /// Der Hinweis oben im Dokument: was das Neu-Verankern gefunden hat. Er erscheint, wenn
    /// dieses Öffnen Markierungen neu verankert hat oder Verwaiste da sind, bis „Später“.
    private(set) var reanchorNotice: ReanchorSummary?
    /// Die verwaiste Markierung, für die gerade eine Textstelle gewählt wird („Von Hand setzen“).
    private(set) var placing: OrphanItem?
    /// Ob die Liste der Verwaisten am Hinweis offen ist.
    var showsOrphans = false
    /// Die jüngste Lesestelle der Datei über alle Geräte (#40, docs/app.md, Abschnitt
    /// „Lesestelle“); nil ohne oder für eine Datei, die kein Dokument der Bibliothek ist.
    private(set) var readingNews: SyncedReadingPlace?
    /// Seiten, die die Hälfte gerade zeigt (in der Doppelseite beide der Zeile); setzt
    /// `DocumentModel`.
    var readingPages: Set<Int> = [0]
    /// Gerät und Zeit der ausgeblendeten oder angenommenen Lesestelle; dieselbe kommt nicht
    /// wieder, auch wenn sich nur der Name des Geräts geändert hat.
    private var dismissedReading: (device: String, timeMs: UInt64)?
    /// Ob die Lesestelle dieses Geräts für den Pfad der Datei bekannt war (`reading.json`).
    @ObservationIgnored private var localPlace = false
    /// Ob die Hälfte das Dokument an dieser gemerkten Stelle geöffnet hat (nicht an einem
    /// Treffer oder einer Vorgabe): nur dann gilt eine unbewegte Stelle als Lesestelle.
    @ObservationIgnored private var opensAtLocalPlace = false
    /// Springt an eine angebotene Lesestelle; setzt `DocumentModel`.
    @ObservationIgnored var onContinueReading: (@MainActor (SyncedReadingPlace) -> Void)?
    /// Letztes Schreiben einer Lesestelle; das nächste wartet darauf, damit nie eine ältere
    /// Stelle zuletzt ankommt.
    @ObservationIgnored private var readingWrites: Task<Void, Never>?
    /// Zählt die Aufrufe von `saveReading`; ein wartendes Schreiben, das älter ist als das
    /// zuletzt sofort geschriebene (`setReadingNow`), entfällt.
    @ObservationIgnored private var readingVersion = 0
    @ObservationIgnored private var readingNowVersion = 0
    @ObservationIgnored private var readingNowGeneration = -1
    private(set) var colors: [MarkupColor] = MarkupColor.defaults
    private(set) var selection: TextSelection? {
        didSet {
            if selection != nil {
                insertion = nil
            } else if let old = oldValue, !old.isEmpty {
                insertion = TextCaret(page: old.page, anchor: old.range.upperBound, focus: old.range.upperBound)
            }
        }
    }
    /// Einfügestelle ohne Auswahl, dort geht die Auswahl mit der Tastatur weiter: das Ende der
    /// letzten Auswahl (etwa nach dem Markieren) oder die der Hilfstechnik.
    @ObservationIgnored private var insertion: TextCaret?
    /// Ob das PDF das Kopieren seines Texts erlaubt (#284). Bis die Antwort des Kerns da ist
    /// und wenn sie sich nicht lesen lässt, gilt es als verboten. Gesperrt ist nur Text aus
    /// dem PDF (Auswahl, Zitat einer Markierung), nicht eigener Text in Notizen und Textfeldern.
    private(set) var canCopy = false
    /// Zählt die Abfragen von `canCopy`; eine ältere Antwort zählt nicht mehr.
    @ObservationIgnored private var copyCheck = 0
    var menu: Menu?
    private(set) var note: NoteEditor?
    /// Meldung zur letzten gescheiterten Änderung.
    var message: String?
    /// Art für die nächste Markierung: die zuletzt gewählte.
    private(set) var lastType: MarkupType = .highlight
    /// Farbe für die nächste Markierung und das nächste Werkzeug, für alle Hälften gleich.
    var lastColor: String { toolBox.color }
    /// Werkzeug der Werkzeugleiste; nach jeder angelegten Notiz, jedem Textfeld und jeder
    /// Form wieder nil (Auswahl), die übrigen bleiben aktiv.
    var tool: Tool? {
        didSet {
            guard tool != oldValue else { return }
            previousTool = oldValue
            shapeDrag = nil
            if tool != .eraser { erasing = nil }
            if tool != nil {
                placing = nil
                // Die Einfügestelle gilt auch der Auswahl mit dem neuen Werkzeug.
                let caret = selection.flatMap { $0.isEmpty ? TextCaret(page: $0.page, anchor: $0.focus, focus: $0.focus) : nil }
                clearSelection()
                if let caret { insertion = caret }
                selectedShape = nil
                if textBox != nil { closeTextBox() }
            }
        }
    }
    /// Kennung der ausgewählten Notiz, des Textfelds oder der Form, mit Rahmen und Anfassern.
    private(set) var selectedShape: String?
    /// Das offene Textfeld.
    private(set) var textBox: TextBoxEditor?
    /// Laufendes Ziehen; die Lage ändert sich nur hier, bis es endet.
    private var shapeDrag: ShapeDrag?
    /// Laufender Zug des Radierers.
    private(set) var erasing: Erasing?
    /// Das Werkzeug davor, für den Doppeltipp des Pencil.
    @ObservationIgnored private(set) var previousTool: Tool?
    /// Farbe, Breiten und Favoriten, für alle Hälften gleich.
    let toolBox: ToolBox
    /// Verlauf des Fensters für Rückgängig und Wiederholen; ohne ihn wird nichts eingetragen.
    @ObservationIgnored weak var undoManager: UndoManager?
    @ObservationIgnored private let undo: MarkupUndo
    @ObservationIgnored private var nextErasing = 0
    /// Die Kachelansicht der Hälfte, für Menü, Tasten und Hilfstechnik (docs/barrierefreiheit.md).
    @ObservationIgnored let canvas = CanvasGeometry()
    /// Schritte der Auswahl mit der Tastatur, nacheinander.
    @ObservationIgnored private var caretSteps: Task<Void, Never>?
    /// Schritte, die noch laufen.
    @ObservationIgnored private var pendingSteps = 0
    /// Stelle nach dem letzten Schritt; hält die waagerechte Lage von Zeile zu Zeile.
    @ObservationIgnored private var lastCaret: TextCaret?
    /// Zuletzt aus der Liste gezeigte Annotation; die Eingabetaste öffnet ihr Menü.
    @ObservationIgnored private(set) var shownFromList: String?

    /// Ob die offene Datei Markierungen bekommen kann.
    var canMark: Bool { availability == .ready }

    /// Ob die offene Datei ein Dokument ist, dessen Markierungen sich einbetten lassen (#48).
    private(set) var canEmbed = false
    /// Ob „Einbettung zurücknehmen“ etwas finden kann: Einbett-Gerät, und die Datei nennt das
    /// Dokument (#48). Gelesen nach dem Laden, ohne die Datei zu lesen.
    private(set) var canUndoEmbedding = false

    /// Ob die offene Datei außerhalb jeder Bibliothek liegt (Ablage für Einzeldateien, #164).
    var isSingleFile: Bool { place.map(Self.isSingle) ?? false }

    /// Pause nach dem letzten Tippen, bevor die Notiz geschrieben wird.
    static let noteDelay: Duration = .seconds(2)
    /// Weg in Bildschirmpunkten, unter dem ein Ziehen mit Werkzeug als Klick gilt.
    static let clickDistance: CGFloat = 4
    /// Größen eines neuen Rechtecks und einer neuen Ellipse, Länge einer neuen Linie.
    static let defaultArea = CGSize(width: 72, height: 48)
    static let defaultLength: CGFloat = 72
    /// Bildschirmpunkte, die der Radierer neben einem Strich noch trifft (zur halben Breite).
    static let eraserReach: CGFloat = 4
    /// Ob ein Klick mit dem Radierer radiert: auf dem Mac die Maus; auf dem iPad radiert nur
    /// der Pencil (über die Ansicht), ein Tippen mit dem Finger wirkt wie ohne Werkzeug.
    #if os(macOS)
    static let tapErases = true
    #else
    static let tapErases = false
    #endif
    static let logger = Logger(subsystem: "net.staude.amiscara.annotate", category: "markups")

    @ObservationIgnored private let libraries: (any MarkupLibraries)?
    @ObservationIgnored private let copyText: @MainActor (String) -> Void
    @ObservationIgnored private var document: (any OpenedDocument)?
    @ObservationIgnored private var url: URL?
    @ObservationIgnored private var place: MarkupPlace? {
        didSet {
            if place == .unreachable {
                away = true
            } else if away, place != nil {
                away = false
                returns += 1
            }
        }
    }
    /// Ob die Bibliothek zuletzt nicht erreichbar war, und wie oft sie seitdem zurückkam: Der
    /// Fehler eines Aufrufs von davor sperrt das Dokument nicht noch einmal (#353).
    @ObservationIgnored private var away = false
    @ObservationIgnored private var returns = 0
    @ObservationIgnored private var store: (any MarkupStore)?
    @ObservationIgnored private var ref: (any MarkupDocumentRef)?
    /// Steigt mit jedem Dokument; Antworten zu einem früheren zählen nicht.
    @ObservationIgnored private var generation = 0
    /// Zählt die Abfragen der Auswahl; nur die jüngste gilt. Der Beginn zählt für sich, damit
    /// ein Ziehen, das vor seiner Antwort weitergeht, ihn nicht verwirft.
    @ObservationIgnored private var beginQuery = 0
    @ObservationIgnored private var moveQuery = 0
    /// Ob der Beginn einer Auswahl noch auf den Kern wartet; Ziehen und Ende in der Zeit
    /// kommen danach.
    @ObservationIgnored private var beginning = false
    @ObservationIgnored private var pendingMove: CGPoint?
    @ObservationIgnored private var pendingEnd: CGPoint?
    /// Laufende Abfragen des Ziehens dieser Runde (`moveRound`); das Ende wartet auf sie.
    @ObservationIgnored private var movesInFlight = 0
    /// Steigt, wenn eine Auswahl endet oder abbricht; Abfragen einer älteren Runde zählen
    /// nicht mehr mit.
    @ObservationIgnored private var moveRound = 0
    /// Ob gerade eine Markierung entsteht; ein zweiter Klick legt keine zweite an.
    @ObservationIgnored private var creating = false
    /// Letztes Schreiben einer Notiz; das nächste wartet darauf, damit nie ein älterer Text
    /// zuletzt ankommt.
    @ObservationIgnored private var noteWrites: Task<Void, Never>?
    /// Zählt den Text der Notiz; ein Schreiben mit älterem Stand als dem zuletzt
    /// geschriebenen entfällt.
    @ObservationIgnored private var noteVersion = 0
    @ObservationIgnored private var writtenVersion = 0
    /// Getippt oder geschlossen, aber noch nicht im Log: wird beim Beenden sofort geschrieben.
    @ObservationIgnored private var unwritten: (markup: String, text: String?, version: Int, store: any MarkupStore)?
    @ObservationIgnored private var noteTask: Task<Void, Never>?
    /// Ob gerade geladen wird; ein Einlesen der Bibliothek währenddessen lädt danach neu.
    @ObservationIgnored private var loading = false
    @ObservationIgnored private var reloadQueued = false
    /// Ob die Annotationen des PDFs für das offene Dokument schon übernommen sind: einmal je
    /// geöffnetem Dokument.
    @ObservationIgnored private var imported = false
    /// Ob „Später“ den Hinweis zum Neu-Verankern für das offene Dokument ausgeblendet hat.
    @ObservationIgnored private var noticeDismissed = false
    /// Ob dieses Öffnen schon Markierungen neu verankert hat.
    @ObservationIgnored private var anchoredHere = false
    /// Zählt eigene Änderungen an den Markierungen, vor und nach dem Schreiben; ein Laden,
    /// das davor oder währenddessen begann, überschreibt sie nicht, sondern lädt danach neu.
    @ObservationIgnored private var localChanges = 0
    /// Ob gerade eine Kopie übernommen wird; ein zweiter Klick übernimmt nicht noch einmal.
    @ObservationIgnored private var adopting = false
    /// Die Dokumente, die eine mehrdeutige Datei sein kann, für das Blatt „Dokument wählen…“
    /// (#164); leer, solange es nicht offen ist.
    private(set) var candidates: [MarkupCandidate] = []
    /// Ob das Blatt „Dokument wählen…“ offen ist.
    var showsCandidates = false
    /// Ob gerade ein Dokument gewählt wird; ein zweiter Klick wählt nicht noch einmal.
    @ObservationIgnored private var choosing = false
    /// Neue Pop-up-Notizen, die ihr erstes Zeichen schon angelegt hat: Platzhalter zu Kennung und
    /// Store, in den sie kam. Bleibt über einen Wechsel des Dokuments, damit der Text, der nach
    /// dem ersten Zeichen kam, die Notiz noch findet (#355); jeder Platzhalter ist neu.
    @ObservationIgnored private var createdNotes: [String: (id: String, store: any MarkupStore)] = [:]
    @ObservationIgnored private var nextDraft = 0
    /// Neue Pop-up-Notizen, deren Anlegen gerade läuft.
    @ObservationIgnored private var creatingNotes: Set<String> = []
    /// Klick oder Tippen, mit dem das Menü zuletzt aufging: für „Text bearbeiten“.
    @ObservationIgnored private var menuTap: (page: Int, point: CGPoint, location: CGPoint, zoom: CGFloat)?
    /// Schreiben des Textfelds, nacheinander wie bei der Notiz.
    @ObservationIgnored private var textWrites: Task<Void, Never>?
    @ObservationIgnored private var textTask: Task<Void, Never>?
    /// Ob das Textfeld Getipptes hat, das noch nicht im Log steht.
    @ObservationIgnored private var textDirty = false
    /// Anlegen von Formen, Textfeldern und Pop-up-Notizen, eins nach dem anderen (#353).
    @ObservationIgnored private var shapeWrites: Task<Void, Never>?
    /// Schreiben der Striche der Freihand, einer nach dem anderen: so meldet nur der erste
    /// Strich eine neue Datei als Dokument an.
    @ObservationIgnored private var inkWrites: Task<Void, Never>?
    @ObservationIgnored private var nextInk = 0
    /// Striche, Formen, Textfelder und Notizen, die noch nicht geschrieben sind, die laufenden
    /// mitgezählt.
    @ObservationIgnored private var waitingWrites = 0
    /// Wohin die Striche und neuen Annotationen verlassener Dokumente gehören, die beim Wechsel
    /// noch warteten (#328, #355), je Dokument (`generation`), bis alle geschrieben sind.
    @ObservationIgnored private var leftTargets: [Int: LeftTarget] = [:]

    /// Ort, Dokument und, sofern schon bekannt, Store und Datei wartender Striche und
    /// Annotationen.
    private struct LeftTarget {
        let place: MarkupPlace
        let document: any OpenedDocument
        var store: (any MarkupStore)?
        var ref: (any MarkupDocumentRef)?
    }

    /// Wo ein geschriebener Strich steht: seine Kennung aus dem Kern, Store und Dokument, in
    /// die er kam.
    private struct WrittenInk {
        let id: String
        let store: any MarkupStore
        let document: any OpenedDocument
    }

    /// Geschriebene Striche nach der Kennung ihres Entwurfs, mit dem Store, in den sie kamen.
    /// Bleibt über einen Wechsel des Dokuments, damit Notiz, Änderungen und Löschen eines
    /// wartenden Strichs ihn danach noch finden. Ohne Dokument: Das nimmt, wer den Strich ändert,
    /// beim Aufruf mit, damit kein geschlossenes PDF im Speicher bleibt. Die Stores hält die
    /// Bibliothek ohnehin.
    @ObservationIgnored private var writtenInk: [String: (id: String, store: any MarkupStore)] = [:]

    /// Änderungen an Strichen (Verschieben, Farbe, Stiftart, Tags), streng nacheinander, auch
    /// nach einem Wechsel des Dokuments: Eine Änderung an einem wartenden Strich kommt erst nach
    /// ihm, und das Beenden und Einbetten warten darauf (#337).
    @ObservationIgnored private var inkChanges: Task<Void, Never>?

    /// Löschen und Radieren, das noch läuft; ein wartender Strich verschwindet erst nach seinem
    /// Schreiben, und das Beenden wartet auch darauf.
    @ObservationIgnored private var deletions: Task<Void, Never>?

    /// `libraries` sind die Bibliotheken der App (ohne gibt es keine Markierungen),
    /// `copyText` legt Text in die Zwischenablage.
    init(
        libraries: (any MarkupLibraries)? = nil,
        toolBox: ToolBox = ToolBox(store: nil),
        undo: MarkupUndo = .shared,
        copyText: @escaping @MainActor (String) -> Void = MarkupModel.pasteboard
    ) {
        self.libraries = libraries
        self.toolBox = toolBox
        self.undo = undo
        self.copyText = copyText
    }

    // MARK: Rückgängig

    /// Trägt `step` unter `name` in den Verlauf des Fensters ein; ohne Schritt oder Verlauf nichts.
    private func register(_ step: (any MarkupUndoStep)?, _ name: String, store: any MarkupStore) {
        guard let step, let undoManager else { return }
        let libraries = libraries
        undo.register(
            step, name: name, store: store, manager: undoManager,
            report: MarkupUndo.Report(
                changed: { libraries?.markupsChanged() },
                message: { [weak self] text in self?.message = text }))
    }

    /// Die Zwischenablage des Systems.
    static func pasteboard(_ text: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #else
        UIPasteboard.general.string = text
        #endif
    }

    // MARK: Dokument

    /// Ein anderes Dokument (oder keins) in der Hälfte: eine offene Notiz wird geschrieben,
    /// alles andere verworfen, dann die neue Datei erkannt.
    /// `localPlace`: ob `reading.json` für den Pfad eine Stelle hatte, `opensAtLocalPlace`: ob
    /// das Dokument an ihr öffnet (#40).
    func setDocument(
        _ document: (any OpenedDocument)?, url: URL?, localPlace: Bool = false, opensAtLocalPlace: Bool = false
    ) {
        forget()
        self.localPlace = localPlace
        self.opensAtLocalPlace = opensAtLocalPlace
        self.document = document
        self.url = url
        checkCopy(document)
        guard document != nil, let url else {
            place = nil
            availability = .none
            return
        }
        guard let libraries else {
            place = nil
            availability = .outsideLibrary
            return
        }
        let place = libraries.markupPlace(of: url)
        self.place = place
        guard place != .unreachable else {
            availability = .unreachable
            return
        }
        availability = .loading
        let generation = generation
        Task { await self.load(generation) }
    }

    /// Liest das Recht zum Kopieren des neuen Dokuments, unabhängig von Bibliothek und Ort;
    /// bis dahin ist Kopieren gesperrt. Nicht in `forget()`, weil das auch bei einem anderen
    /// Ort derselben Datei läuft und das Recht am PDF hängt.
    private func checkCopy(_ document: (any OpenedDocument)?) {
        canCopy = false
        copyCheck += 1
        guard let text = document as? TextSelecting else { return }
        let check = copyCheck
        Task {
            let allowed = await text.copyAllowed()
            guard check == self.copyCheck else { return }
            self.canCopy = allowed
        }
    }

    /// Vergisst alles zur offenen Datei außer Datei und Ort: eine offene Notiz wird
    /// geschrieben, laufende Antworten zählen nicht mehr. Für ein anderes Dokument und für
    /// einen anderen Ort derselben Datei (#164).
    private func forget() {
        saveNoteNow(closing: true)
        closeTextBox()
        leaveDocument()
        generation += 1
        store = nil
        ref = nil
        markups = []
        bookmarks = []
        clearSelection()
        insertion = nil
        note = nil
        tool = nil
        selectedShape = nil
        shapeDrag = nil
        erasing = nil
        lastCaret = nil
        shownFromList = nil
        message = nil
        imported = false
        orphans = []
        reanchorNotice = nil
        placing = nil
        showsOrphans = false
        noticeDismissed = false
        anchoredHere = false
        candidates = []
        showsCandidates = false
        readingNews = nil
        dismissedReading = nil
        colors = MarkupColor.defaults
        canEmbed = false
        canUndoEmbedding = false
    }

    /// Nach jedem Einlesen der Bibliothek: Änderungen anderer Geräte zeigen, eine noch nicht
    /// geladene Datei erneut versuchen.
    func reload() {
        guard document != nil else { return }
        // Die Bibliothek war beim Öffnen vielleicht noch nicht erreichbar, oder eine Einzeldatei
        // liegt in einer Bibliothek, die erst jetzt aufgelöst ist (#164).
        // Die Bibliothek ist nicht mehr erreichbar (ausgehängt, weggezogen, #238): kein Markieren
        // mehr, bis sie zurück ist. Nur dieser Wechsel; eine entfernte Bibliothek macht die
        // Datei nicht zur Einzeldatei.
        if case .library = place, let url, let libraries, libraries.markupPlace(of: url) == .unreachable {
            becomeUnreachable()
            return
        }
        if let current = place, current == .unreachable || Self.isSingle(current), let url, let libraries {
            let found = libraries.markupPlace(of: url)
            if found != current, case .library = found, current == .unreachable, note != nil || textBox != nil {
                // Zurück mit offener Notiz oder offenem Textfeld (#238): beide bleiben, und nach dem
                // Laden wird geschrieben, was in der Zwischenzeit getippt ist, auch eine neue
                // Notiz, deren erstes Zeichen nach dem Wegfall kam.
                place = found
                availability = .loading
                let generation = generation
                Task {
                    await self.load(generation)
                    guard generation == self.generation, self.availability == .ready else { return }
                    self.writeKeptEditors()
                }
                return
            }
            if found != current {
                forget()
                place = found
                guard found != .unreachable else {
                    availability = .unreachable
                    return
                }
                availability = .loading
                // Wie bei einem neuen Dokument: Ein laufendes Laden zählt nicht mehr.
                let generation = generation
                Task { await self.load(generation) }
                return
            } else if found == .unreachable {
                return
            }
        }
        if loading {
            reloadQueued = true
            return
        }
        let generation = generation
        Task { await self.load(generation) }
    }

    /// Die Bibliothek der Datei ist nicht erreichbar (#238): alles zur Datei vergessen, das
    /// Werkzeug aus, der Hinweis statt der Markierungen. Zurück geht es mit `reload()`, sobald
    /// die Bibliothek wieder erreichbar ist.
    ///
    /// Eine offene Notiz und ein offenes Textfeld bleiben samt Store stehen, damit kein getippter
    /// Text verloren geht: Schreiben scheitert dann weiter mit Meldung, und kommt die Bibliothek
    /// zurück, bleiben sie offen und `writeKeptEditors` schreibt nach dem Laden ihren Stand.
    private func becomeUnreachable() {
        guard place != .unreachable || availability != .unreachable else { return }
        if note == nil, textBox == nil {
            forget()
        } else {
            // Ein laufendes Laden zählt nicht mehr, sonst meldete es die Datei wieder bereit.
            leaveDocument()
            generation += 1
        }
        tool = nil
        place = .unreachable
        availability = .unreachable
    }

    /// Ein gescheiterter Aufruf: die Meldung zeigen, bei nicht erreichbarer Bibliothek vorher in
    /// den Hinweis wechseln (#238). Mit `store` nur, wenn das der Store der offenen Datei ist:
    /// Schreibt eine Notiz nach einem Wechsel des Dokuments noch in den alten, bleibt das neue
    /// Dokument, wie es ist. Ohne `store` gilt der Aufruf der offenen Datei (Öffnen, Erkennen).
    /// `since` ist `returns` vor dem Aufruf: Kam die Bibliothek seitdem zurück, ist der Fehler
    /// überholt und zeigt nur seine Meldung (#353).
    private func fail(_ error: MarkupFailure, store failed: (any MarkupStore)? = nil, since: Int) {
        if error == .unreachable, since == returns, failed == nil || failed === store { becomeUnreachable() }
        message = error.message
    }

    /// Schreibt nach der Rückkehr der Bibliothek, was in der offenen Notiz und im offenen Textfeld
    /// noch nicht im Log steht (#238).
    private func writeKeptEditors() {
        if note != nil, noteVersion > writtenVersion { saveNoteNow() }
        if let editor = textBox, textDirty {
            textTask?.cancel()
            textTask = nil
            queueTextWrite(editor, closing: false)
        }
    }

    private static func isSingle(_ place: MarkupPlace) -> Bool {
        if case .single = place { true } else { false }
    }

    /// Erkennt die Datei am Ort `place` mit dem Store dieses Orts.
    private static func identify(_ place: MarkupPlace, with store: any MarkupStore) async throws(MarkupFailure)
        -> any MarkupDocumentRef
    {
        switch place {
        case .library(_, let path): return try await store.identify(path: path)
        case .single(let url): return try await store.identify(file: url)
        case .unreachable: throw .notMarkable
        }
    }

    /// Nach dem Laden und nach allem, was die Datei ohne neues Laden zum Dokument macht (#331):
    /// eine Annotation, eine Lesestelle, das Übernehmen einer Kopie.
    private func updateCanEmbed() {
        let embeddable = ref?.state == .document && store is any PDFEmbedder
        if canEmbed != embeddable { canEmbed = embeddable }
    }

    private func load(_ generation: Int) async {
        guard let libraries, let place, place != .unreachable, let document else { return }
        loading = true
        defer {
            loading = false
            if reloadQueued, generation == self.generation {
                reloadQueued = false
                reload()
            }
        }
        let changes = localChanges
        do throws(MarkupFailure) {
            if store == nil {
                // Ohne Begleitordner gibt es noch nichts zu zeigen; die erste Markierung legt ihn an.
                guard let opened = try await libraries.markupStore(for: place, create: false)
                else {
                    guard generation == self.generation else { return }
                    availability = .ready
                    return
                }
                guard generation == self.generation else { return }
                store = opened
            }
            guard let store else { return }
            // Noch kein Dokument (unbekannt, Kopie, mehrdeutig): vielleicht hat es inzwischen
            // eine andere Hälfte oder ein anderes Gerät angemeldet oder übernommen.
            if ref == nil || ref?.state != .document {
                let identified = try await Self.identify(place, with: store)
                guard generation == self.generation else { return }
                // Eine Markierung dazwischen hat den neueren Handle; ein unbekannter ersetzt
                // nie einen anderen, sonst meldete eine laufende Markierung die Datei doppelt an.
                // Eine gewählte Kopie bleibt, sonst fragte jedes Einlesen erneut (#164).
                let chosenCopy = ref?.state == .copy && identified.state == .ambiguous
                if ref == nil || (ref?.state != .document && identified.state != .unknown && !chosenCopy) {
                    ref = identified
                }
            }
            guard let ref else { return }
            await importPDF(store: store, ref: ref, document: document, generation: generation)
            guard generation == self.generation else { return }
            let shown = try await store.markups(of: ref, in: document)
            let marks = try await store.bookmarks(of: ref)
            let colors = await store.colors()
            guard generation == self.generation else { return }
            self.colors = colors
            availability = Self.availability(of: ref.state)
            guard changes == localChanges else {
                // Eine eigene Änderung kam dazwischen: dieses Ergebnis ist schon veraltet.
                reloadQueued = true
                return
            }
            markups = shown
            bookmarks = marks
            updateCanEmbed()
            if ref.state == .document {
                if case .library = place, let embedder = store as? any PDFEmbedder {
                    let undoable = await embedder.canUndoEmbedding(of: ref)
                    guard generation == self.generation else { return }
                    canUndoEmbedding = undoable
                }
                await reanchor(store: store, ref: ref, document: document, generation: generation)
                // Die Lesestelle über alle Geräte gibt es nur in einer Bibliothek (#40).
                if case .library = place {
                    await loadReadingNews(store: store, ref: ref, generation: generation)
                }
            }
        } catch {
            guard generation == self.generation else { return }
            switch error {
            // Beim nächsten Einlesen der Bibliothek erneut.
            case .notDownloaded: availability = .loading
            case .unreachable: becomeUnreachable()
            default: availability = .failed(error.message)
            }
        }
    }

    // MARK: Lesestelle über alle Geräte

    /// Die angebotene Lesestelle (#40): die jüngste über alle Geräte, wenn sie von einem
    /// anderen Gerät kommt oder dieses Gerät für den Pfad keine kannte (umbenannt, verschoben),
    /// sie auf einer anderen Seite steht und nicht ausgeblendet ist.
    var readingOffer: SyncedReadingPlace? {
        guard let news = readingNews, !readingPages.contains(news.page), !news.own || !localPlace else { return nil }
        if let dismissed = dismissedReading, dismissed.device == news.device, dismissed.timeMs == news.timeMs {
            return nil
        }
        return news
    }

    /// Blendet die angebotene Lesestelle aus, bis eine neuere kommt.
    func dismissReadingOffer() {
        dismissedReading = readingNews.map { ($0.device, $0.timeMs) }
    }

    /// Springt an die angebotene Lesestelle; danach kommt sie nicht wieder.
    func continueReading() {
        guard let offer = readingOffer else { return }
        dismissedReading = (offer.device, offer.timeMs)
        onContinueReading?(offer)
    }

    /// Liest die jüngste Lesestelle neu; ein Fehler steht im Log, die bisherige bleibt.
    private func loadReadingNews(store: any MarkupStore, ref: any MarkupDocumentRef, generation: Int) async {
        do throws(MarkupFailure) {
            let news = try await store.readingNews(of: ref)
            guard generation == self.generation else { return }
            readingNews = news
        } catch {
            Self.readingLogger.notice("Lesestelle anderer Geräte nicht lesbar: \(error.message, privacy: .public)")
        }
    }

    static let readingLogger = Logger(subsystem: "net.staude.amiscara.annotate", category: "reading")

    /// Schreibt die Lesestelle `place` als Lesestelle über alle Geräte, wenn der Kern es
    /// verlangt (#40); `final` beim Verlassen des Dokuments, mit `wait` im Thread des
    /// Aufrufers (Hintergrund, Beenden). Ohne Bibliothek (auch für eine Einzeldatei und eine
    /// gerade nicht erreichbare Bibliothek, #164), für eine Kopie und eine mehrdeutige Datei
    /// nichts. Fehler stehen nur im Log `reading`, nie als Meldung.
    ///
    /// Ohne `moved` (seit dem Öffnen nicht bewegt, nur beim Verlassen) geht die Stelle nur
    /// weiter, wenn sie aus `reading.json` kam und die Datei schon erkannt ist; der Kern
    /// schreibt sie nur, solange noch kein Gerät eine Lesestelle hat: So kommt eine vor #40
    /// gemerkte Stelle einmal ins Log, ohne einen Begleitordner anzulegen.
    func saveReading(_ place: ReadingPlace, final: Bool, wait: Bool = false, moved: Bool = true) {
        guard case .library = self.place, libraries != nil, document != nil else { return }
        // Unbewegt entscheidet der Kern, ob schon ein Gerät eine Lesestelle hat.
        if !moved {
            guard final, opensAtLocalPlace, store != nil, ref?.state == .document else { return }
        }
        // Die Stelle steht jetzt auch in `reading.json`: die eigene ist kein Angebot mehr.
        localPlace = true
        if moved { opensAtLocalPlace = false }
        if let state = ref?.state, state == .copy || state == .ambiguous { return }
        readingVersion += 1
        let version = readingVersion
        if wait {
            // Nur mit schon erkannter Datei: beim Beenden kann nichts mehr warten.
            guard let store, let ref else { return }
            readingNowVersion = version
            readingNowGeneration = generation
            store.setReadingNow(in: ref, place: place, moved: moved)
            return
        }
        // Store und Datei gelten für das Dokument jetzt; beim Wechsel ist danach schon das
        // nächste da.
        let current: (store: any MarkupStore, ref: any MarkupDocumentRef)? = store.flatMap { store in ref.map { (store, $0) } }
        // Erst jenseits der ersten Seite darf das Lesen den Begleitordner anlegen.
        guard current != nil || (!final && place.page > 0) else { return }
        let generation = generation
        let previous = readingWrites
        readingWrites = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            do throws(MarkupFailure) {
                let target: (store: any MarkupStore, ref: any MarkupDocumentRef)?
                if let current { target = current } else { target = try await self.readingTarget(generation) }
                // Inzwischen sofort geschrieben (Hintergrund): diese Stelle ist älter.
                guard let (store, ref) = target,
                    generation != self.readingNowGeneration || version > self.readingNowVersion
                else { return }
                let wrote = try await store.setReading(in: ref, place: place, final: final, moved: moved)
                guard wrote, generation == self.generation else { return }
                self.updateCanEmbed()
                await self.loadReadingNews(store: store, ref: ref, generation: generation)
            } catch {
                Self.readingLogger.notice("Lesestelle nicht im Log: \(error.message, privacy: .public)")
            }
        }
    }

    /// Store und Datei zum Schreiben der Lesestelle, wie `writableTarget`, ohne Verfügbarkeit,
    /// Menü oder Meldung zu ändern; nil, wenn das Dokument wechselte oder die Datei eine Kopie
    /// oder mehrdeutig ist.
    private func readingTarget(_ generation: Int) async throws(MarkupFailure)
        -> (store: any MarkupStore, ref: any MarkupDocumentRef)?
    {
        guard let place, case .library(_, let path) = place, let libraries, generation == self.generation else {
            return nil
        }
        if store == nil {
            let opened = try await libraries.markupStore(for: place, create: true)
            guard generation == self.generation else { return nil }
            if store == nil { store = opened }
        }
        guard let store, generation == self.generation else { return nil }
        if ref == nil {
            let identified = try await store.identify(path: path)
            guard generation == self.generation else { return nil }
            if ref == nil { ref = identified }
        }
        guard let ref, generation == self.generation, ref.state == .document || ref.state == .unknown else {
            return nil
        }
        return (store, ref)
    }

    /// Übernimmt die Annotationen des PDFs einmal je geöffnetem Dokument, nur in einer
    /// Bibliothek, die schon Begleitdaten hat (der Store ist dann da), und nur für ein
    /// Dokument oder eine unbekannte Datei; eine Kopie und eine mehrdeutige Datei lesen
    /// nichts. Ein Fehler steht im Log, die Markierungen erscheinen trotzdem; das nächste
    /// Öffnen holt den Rest nach.
    private func importPDF(
        store: any MarkupStore, ref: any MarkupDocumentRef, document: any OpenedDocument, generation: Int
    ) async {
        guard !imported, ref.state == .document || ref.state == .unknown else { return }
        imported = true
        do throws(MarkupFailure) {
            let hidden = try await store.importPDF(of: ref, in: document)
            guard generation == self.generation, hidden > 0 else { return }
            pdfRevision += 1
        } catch {
            Self.logger.notice("Annotationen des PDFs nicht übernommen: \(error.message, privacy: .public)")
        }
    }

    /// Verankert die Markierungen neu, nach jedem Laden: ohne fehlende Anker kostet das nur
    /// eine Abfrage. Hat es etwas verankert, kommen die Markierungen neu. Ein Fehler steht im
    /// Log; die Markierungen bleiben, wie sie sind.
    private func reanchor(
        store: any MarkupStore, ref: any MarkupDocumentRef, document: any OpenedDocument, generation: Int
    ) async {
        do throws(MarkupFailure) {
            let changes = localChanges
            var summary = try await store.reanchor(of: ref, in: document)
            guard generation == self.generation else { return }
            if summary.anchored > 0 {
                anchoredHere = true
                let shown = try await store.markups(of: ref, in: document)
                guard generation == self.generation else { return }
                if changes == localChanges { markups = shown } else { reloadQueued = true }
            }
            orphans = summary.orphans
            if let placing, !summary.orphans.contains(where: { $0.id == placing.id }) {
                self.placing = nil
            }
            // Die Seitenzahl davor kennt nur der erste Durchlauf einer neuen Fassung.
            if summary.pagesBefore == nil { summary.pagesBefore = reanchorNotice?.pagesBefore }
            if !noticeDismissed, anchoredHere || !summary.orphans.isEmpty {
                reanchorNotice = summary
            } else {
                reanchorNotice = nil
            }
        } catch {
            Self.logger.notice("Neu-Verankern gescheitert: \(error.message, privacy: .public)")
        }
    }

    /// „Später“: Der Hinweis zum Neu-Verankern verschwindet bis zum nächsten Öffnen.
    func dismissReanchorNotice() {
        noticeDismissed = true
        reanchorNotice = nil
        showsOrphans = false
    }

    /// „Von Hand setzen“: Die nächste Auswahl im Text setzt die verwaiste Markierung `orphan`.
    func startPlacing(_ orphan: OrphanItem) {
        guard orphan.quote != nil else { return }
        tool = nil
        clearSelection()
        showsOrphans = false
        placing = orphan
    }

    /// „Abbrechen“ (auch Escape): kein Setzen mehr.
    func cancelPlacing() {
        placing = nil
    }

    /// „Hier verankern“: Die verwaiste Markierung kommt an die vorgeschlagene Stelle.
    func acceptSuggestion(_ orphan: OrphanItem) async {
        guard let suggestion = orphan.suggestion else { return }
        await place(orphan, page: suggestion.page, range: suggestion.chars)
    }

    /// Setzt `orphan` auf die Zeichen `range` der Seite `page`; danach lädt das Dokument neu.
    private func place(_ orphan: OrphanItem, page: Int, range: Range<Int>) async {
        guard let store, let ref, let document, canMark else { return }
        let generation = generation
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            try await store.placeOrphan(orphan.id, of: ref, in: document, page: page, range: range)
            localChanges += 1
            guard generation == self.generation else { return }
            if placing?.id == orphan.id { placing = nil }
            selection = nil
            menu = nil
            orphans.removeAll { $0.id == orphan.id }
            if let notice = reanchorNotice, notice.orphans.contains(where: { $0.id == orphan.id }) {
                reanchorNotice?.orphans.removeAll { $0.id == orphan.id }
                reanchorNotice?.found = notice.found + 1
            }
            showsOrphans = false
            reload()
        } catch {
            guard generation == self.generation else { return }
            fail(error, store: store, since: returns)
        }
    }

    /// „Als freie Notiz behalten“ (#221): Die verwaiste Markierung `orphan` wird eine Notiz auf
    /// der Seite, auf der sie lag, mit Zitat und bisheriger Notiz; Widerrufen macht sie wieder
    /// verwaist.
    func keepAsNote(_ orphan: OrphanItem) async {
        guard let store, let ref, let document, canMark, orphan.quote != nil else { return }
        let generation = generation
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.keepOrphanAsNote(orphan.id, of: ref, in: document)
            localChanges += 1
            // Geschrieben ist geschrieben: widerrufbar, auch wenn die Hälfte inzwischen ein
            // anderes Dokument zeigt (wie beim Löschen).
            register(step, String(localized: "Als freie Notiz behalten"), store: store)
            guard generation == self.generation else { return }
            dropOrphan(orphan.id)
            reload()
        } catch {
            guard generation == self.generation else { return }
            fail(error, store: store, since: returns)
        }
    }

    /// Nimmt die Verwaiste `id` aus Liste und Hinweis, nach Löschen oder „Als freie Notiz
    /// behalten“: Eine mit Zitat zählt im Hinweis nicht mehr zu den Markierungen am Text. Ohne
    /// Verwaiste schließt die Liste.
    private func dropOrphan(_ id: String) {
        if let gone = orphans.first(where: { $0.id == id }), gone.quote != nil, let notice = reanchorNotice,
            notice.total > 0
        {
            reanchorNotice?.total = notice.total - 1
        }
        orphans.removeAll { $0.id == id }
        reanchorNotice?.orphans.removeAll { $0.id == id }
        if placing?.id == id { placing = nil }
        if orphans.isEmpty { showsOrphans = false }
    }

    private static func availability(of state: MarkupDocumentState) -> Availability {
        switch state {
        case .document, .unknown: .ready
        case .copy: .copy
        case .ambiguous: .ambiguous
        }
    }

    // MARK: Auswahl

    /// Ziehen beginnt an `point` der Seite `page` (Punkte der Seite): nur über Text, bis
    /// `tolerance` daneben, entsteht eine Auswahl.
    func beginSelection(page: Int, point: CGPoint, tolerance: CGFloat) async {
        guard let text = document as? TextSelecting else { return }
        menu = nil
        selection = nil
        beginQuery += 1
        moveQuery += 1
        let query = beginQuery
        let generation = generation
        beginning = true
        pendingMove = nil
        pendingEnd = nil
        let position = await text.textPosition(page: page, at: point, tolerance: tolerance)
        guard query == beginQuery, generation == self.generation else { return }
        beginning = false
        selection = position.map { TextSelection(page: page, anchor: $0, focus: $0) }
        // Ein Ziehen in der Zeit holt die Abfrage nach, ihr Ende dann auch das Loslassen.
        if let move = pendingMove {
            pendingMove = nil
            await moveSelection(to: move)
        } else if let end = pendingEnd {
            pendingEnd = nil
            endSelection(at: end)
        }
    }

    /// Das Ziehen ist an `point` der Seite der Auswahl (Punkte der Seite, auch außerhalb
    /// von ihr, dann am nächsten Zeichen).
    func moveSelection(to point: CGPoint) async {
        if beginning {
            pendingMove = point
            return
        }
        guard let text = document as? TextSelecting, let document, let current = selection else { return }
        moveQuery += 1
        let query = moveQuery
        let round = moveRound
        movesInFlight += 1
        defer {
            if round == moveRound { movesInFlight -= 1 }
            if round == moveRound, movesInFlight == 0, !beginning, let end = pendingEnd {
                pendingEnd = nil
                endSelection(at: end)
            }
        }
        let generation = generation
        let size =
            document.pageSizes.indices.contains(current.page) ? document.pageSizes[current.page] : .zero
        let inside = CGPoint(x: min(max(point.x, 0), size.width), y: min(max(point.y, 0), size.height))
        guard let focus = await text.textPosition(page: current.page, at: inside, tolerance: .greatestFiniteMagnitude)
        else { return }
        let range = min(current.anchor, focus)..<max(current.anchor, focus)
        let rects =
            range.isEmpty
            ? [] : await document.textRects(page: current.page, start: range.lowerBound, count: range.count)
        guard query == moveQuery, generation == self.generation, selection?.page == current.page else {
            return
        }
        selection?.focus = focus
        selection?.rects = rects
    }

    /// Das Ziehen endet an `location` (Punkte der Kachelansicht): mit Text in der Auswahl
    /// kommt das Menü.
    func endSelection(at location: CGPoint) {
        if beginning || movesInFlight > 0 {
            pendingEnd = location
            return
        }
        guard let selection else { return }
        if selection.isEmpty {
            self.selection = nil
        } else if let placing {
            // „Von Hand setzen“: Die Auswahl ist die neue Stelle, ohne Menü.
            Task { await self.place(placing, page: selection.page, range: selection.range) }
        } else if case .text(let type) = tool {
            // Mit einem Werkzeug zum Markieren gilt die Auswahl gleich, ohne Menü.
            let color = lastColor
            Task { _ = await self.create(type: type, color: color) }
        } else {
            menu = Menu(target: .selection, location: location)
        }
    }

    /// Auswahl und Menü weg (Escape, Tippen daneben).
    func clearSelection() {
        beginQuery += 1
        moveQuery += 1
        beginning = false
        movesInFlight = 0
        moveRound += 1
        pendingMove = nil
        pendingEnd = nil
        selection = nil
        menu = nil
        lastCaret = nil
        shownFromList = nil
    }

    /// Die Ansicht hat sich bewegt: das Menü und das offene Textfeld passen nicht mehr zur
    /// Stelle; das Textfeld schließt und schreibt.
    func viewMoved() {
        if menu != nil { menu = nil }
        if textBox != nil { closeTextBox() }
    }

    /// Ob ein Klick an `point` der Seite `page` vor einem Link den Markierungen gilt: mit
    /// Werkzeug (außer der Freihand, die selbst zeichnet) und auf einer Notiz, einem
    /// Textfeld, einer Form oder der Freihand.
    func claimsTap(page: Int, point: CGPoint, tolerance: CGFloat) -> Bool {
        tool?.placedType != nil || (tool == .eraser && Self.tapErases)
            || shapeHit(page: page, point: point, tolerance: tolerance) != nil
    }

    /// Stiftart, Farbe und Breite für die Ansicht, solange die Freihand das Werkzeug ist.
    var inkStyle: InkStyle? {
        guard canMark, let ink = tool?.inkTool else { return nil }
        return InkStyle(tool: ink, color: lastColor, width: toolBox.inkWidth(ink))
    }

    /// Ob ein Werkzeug aktiv ist, das eine Notiz, ein Textfeld oder eine Form anlegt: dann
    /// zieht ein Finger sie auf.
    var placingTool: Bool { tool?.placedType != nil }

    /// Wie die Ansicht Ziehen und Zeiger behandelt.
    var pointer: CanvasPointer {
        guard canMark else { return tool == .hand ? .hand : .normal }
        switch tool {
        case .hand: return .hand
        case .eraser: return .eraser
        default: return .normal
        }
    }

    /// Klick oder Tippen ohne Link an `point` der Seite `page`: mit Werkzeug entsteht dort
    /// eine Annotation in Standardgröße; sonst schließt eine offene Auswahl, ein offenes Menü
    /// oder Textfeld, oder eine Markierung dort öffnet ihr Menü, eine Pop-up-Notiz dazu ihren
    /// Text. true, wenn der Klick etwas bewirkt hat.
    @discardableResult
    func tapped(page: Int, point: CGPoint, tolerance: CGFloat, location: CGPoint, zoom: CGFloat = 1) -> Bool {
        if let tool, tool.placedType != nil {
            Task { await place(tool: tool, page: page, at: point, location: location, zoom: zoom) }
            return true
        }
        if tool == .eraser, Self.tapErases {
            // Ein Klick ist ein kurzer Zug.
            beginErase(page: page, point: point, zoom: zoom)
            Task { await endErase() }
            return true
        }
        if textBox != nil {
            closeTextBox()
            return true
        }
        if selection != nil || menu != nil {
            clearSelection()
            if let selectedShape, shapeHit(page: page, point: point, tolerance: tolerance)?.id != selectedShape {
                self.selectedShape = nil
            }
            return true
        }
        let opened = openMenu(page: page, point: point, tolerance: tolerance, location: location, zoom: zoom)
        if !opened, selectedShape != nil {
            selectedShape = nil
            return true
        }
        if opened, let item = menuMarkup, item.type == .note {
            openNote(for: item.id, at: location, keepingMenu: true)
        }
        return opened
    }

    /// Rechtsklick (Mac) an `point`: öffnet das Menü der Markierung dort; eine Notiz, ein
    /// Textfeld oder eine Form wird dabei ausgewählt.
    @discardableResult
    func openMenu(page: Int, point: CGPoint, tolerance: CGFloat, location: CGPoint, zoom: CGFloat = 1) -> Bool {
        let hit =
            shapeHit(page: page, point: point, tolerance: tolerance)
            ?? markups.last { $0.page == page && $0.geometry == nil && $0.contains(point, tolerance: tolerance) }
        guard let hit else {
            return false
        }
        selection = nil
        selectedShape = hit.geometry != nil || hit.ink != nil ? hit.id : nil
        menuTap = (page, point, location, zoom)
        menu = Menu(target: .markup(hit.id), location: location)
        return true
    }

    /// Die oberste Notiz, das oberste Textfeld, die oberste Form oder Freihand an `point`;
    /// die ausgewählte zählt auch innen.
    private func shapeHit(page: Int, point: CGPoint, tolerance: CGFloat) -> MarkupItem? {
        markups.last {
            $0.page == page && ($0.geometry != nil || $0.ink != nil)
                && $0.contains(point, tolerance: tolerance, selected: $0.id == selectedShape)
        }
    }

    /// Die Markierung, für die das Menü steht; nil für eine Auswahl.
    var menuMarkup: MarkupItem? {
        guard case .markup(let id) = menu?.target else { return nil }
        return markups.first { $0.id == id }
    }

    // MARK: Ändern

    /// Farbe gewählt: eine Auswahl wird markiert (in der zuletzt gewählten Art), eine
    /// Markierung bekommt die Farbe.
    func choose(color: MarkupColor) async {
        toolBox.color = color.hex
        switch menu?.target {
        case .selection: _ = await create(type: lastType, color: color.hex)
        case .markup(let id): await restyle(id, type: nil, color: color.hex)
        case nil: break
        }
    }

    /// Art gewählt: wie bei der Farbe.
    func choose(type: MarkupType) async {
        if !type.isShape { lastType = type }
        switch menu?.target {
        case .selection: _ = await create(type: type, color: lastColor)
        case .markup(let id): await restyle(id, type: type, color: nil)
        case nil: break
        }
    }

    /// „Notiz“: eine Auswahl wird erst markiert, dann öffnet die Notiz.
    func openNote() async {
        guard let menu else { return }
        let id: String
        switch menu.target {
        case .selection:
            guard let created = await create(type: lastType, color: lastColor) else { return }
            id = created.id
        case .markup(let markup): id = markup
        }
        openNote(for: id, at: menu.location)
    }

    /// Öffnet die Notiz der Markierung `id` an `location`; `keepingMenu` lässt das Menü
    /// darüber stehen (Pop-up-Notiz).
    func openNote(for id: String, at location: CGPoint, keepingMenu: Bool = false) {
        guard let item = markups.first(where: { $0.id == id }) else { return }
        saveNoteNow(closing: true)
        if !keepingMenu { menu = nil }
        note = NoteEditor(markup: id, text: item.note ?? "", location: location, editing: item.note == nil)
    }

    /// „Kopieren“: der Text der Auswahl oder der Markierung. Verbietet das PDF das Kopieren,
    /// geschieht nichts (auch per Tastenkürzel, #284).
    func copy() async {
        guard canCopy else { return }
        if case .markup = menu?.target, let item = menuMarkup {
            copyText(item.quote)
            menu = nil
            return
        }
        guard let selection, !selection.isEmpty, let text = document as? TextSelecting else { return }
        let copied = await text.selectionText(page: selection.page, range: selection.range)
        guard !copied.isEmpty else { return }
        copyText(copied)
    }

    /// „Löschen“ im Menü einer Markierung: sie geht in den Papierkorb.
    func deleteMarkup() async {
        guard let item = menuMarkup else { return }
        await delete(item.id)
    }

    /// Rückschritt oder Entf: die ausgewählte Notiz, das Textfeld oder die Form geht in den
    /// Papierkorb, ebenso eine Markierung, deren Menü offen ist. false ohne beides.
    @discardableResult
    func deleteSelectedShape() -> Bool {
        guard let id = selectedShape ?? menuMarkup?.id, textBox == nil, note == nil else { return false }
        startDeletion(id)
        return true
    }

    private func delete(_ id: String) async {
        await startDeletion(id)?.value
    }

    @discardableResult
    private func startDeletion(_ id: String) -> Task<Void, Never>? {
        let generation = generation
        guard markups.first(where: { $0.id == id })?.type == .ink else {
            guard let store else { return nil }
            return trackDeletion { await self.delete(id, in: store, generation: generation) }
        }
        // Ein Strich erst nach seinem Schreiben und nach den Änderungen davor, im Store des
        // Dokuments, in dem er entstand; beim ersten Strich legt das Schreiben den Store erst an.
        let changes = inkChanges
        let locate = locateInk(id)
        return trackDeletion {
            await changes?.value
            guard let target = await locate() else { return }
            await self.delete(target.id, in: target.store, generation: generation)
        }
    }

    /// Startet `work` und zählt es bis zum Ende zu `pendingWrites`. Mehrere laufen
    /// nebeneinander: Ein Löschen, das auf einen Strich wartet, hält kein anderes auf.
    private func trackDeletion(_ work: @escaping @MainActor () async -> Void) -> Task<Void, Never> {
        let previous = deletions
        let task = Task { await work() }
        deletions = Task {
            await previous?.value
            await task.value
        }
        return task
    }

    /// Löscht `id` in `store`, auch wenn das Dokument der Hälfte inzwischen ein anderes ist. Ist
    /// es ein anderes als zu `generation` (ohne: als jetzt), bleibt das neue, wie es ist, und ein
    /// Fehler zeigt nur seine Meldung (#337).
    private func delete(_ id: String, in store: any MarkupStore, generation: Int? = nil) async {
        let generation = generation ?? self.generation
        guard generation == self.generation else {
            do throws(MarkupFailure) {
                let step = try await store.delete(id)
                register(step, String(localized: "Löschen"), store: store)
                libraries?.markupsChanged()
            } catch {
                reportLate(error, "Löschen")
            }
            return
        }
        menu = nil
        if note?.markup == id {
            noteTask?.cancel()
            noteTask = nil
            note = nil
        }
        if textBox?.markup == id {
            textTask?.cancel()
            textTask = nil
            textDirty = false
            textBox = nil
        }
        if selectedShape == id { selectedShape = nil }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.delete(id)
            localChanges += 1
            let bookmark = bookmarks.contains { $0.id == id }
            markups.removeAll { $0.id == id }
            bookmarks.removeAll { $0.id == id }
            // Eine gelöschte Verwaiste verschwindet aus Liste und Hinweis; Rückgängig lädt neu.
            dropOrphan(id)
            register(
                step, bookmark ? String(localized: "Lesezeichen entfernen") : String(localized: "Löschen"),
                store: store)
        } catch {
            guard generation == self.generation else { return reportLate(error, "Löschen") }
            fail(error, store: store, since: returns)
        }
    }

    /// Store und Datei zum Schreiben; die erste Annotation der Bibliothek legt den
    /// Begleitordner an. nil, wenn das Dokument dazwischen wechselte oder die Datei keine
    /// Markierungen bekommen kann. Wechselte es, während der Kern die Datei erkannte, steht die
    /// Antwort für die wartenden Striche und Annotationen in `leftTargets`.
    private func writableTarget() async throws(MarkupFailure) -> (store: any MarkupStore, ref: any MarkupDocumentRef)? {
        guard let place, let libraries, canMark else { return nil }
        let generation = generation
        if store == nil {
            let opened = try await libraries.markupStore(for: place, create: true)
            guard generation == self.generation else { return nil }
            if store == nil { store = opened }
        }
        guard let store, generation == self.generation else { return nil }
        if ref == nil {
            let identified = try await Self.identify(place, with: store)
            guard generation == self.generation else {
                // Für die wartenden Striche und Annotationen: Nach dem Schließen ist eine
                // Einzeldatei auf dem iPad vielleicht nicht mehr lesbar.
                if let left = leftTargets[generation], left.ref == nil {
                    leftTargets[generation]?.store = store
                    leftTargets[generation]?.ref = identified
                }
                return nil
            }
            if ref == nil { ref = identified }
        }
        guard let ref, generation == self.generation else { return nil }
        guard ref.state == .document || ref.state == .unknown else {
            availability = Self.availability(of: ref.state)
            menu = nil
            return nil
        }
        return (store, ref)
    }

    /// Schreibt die Auswahl als Markierung und misst die Zeit bis zum Eintrag im Log.
    private func create(type: MarkupType, color: String) async -> MarkupItem? {
        guard let selection, !selection.isEmpty, let document, canMark, !creating else {
            return nil
        }
        creating = true
        defer { creating = false }
        let generation = generation
        let returns = returns
        do throws(MarkupFailure) {
            guard let target = try await writableTarget() else { return nil }
            let (store, ref) = target
            let start = ContinuousClock.now
            localChanges += 1
            let created = try await store.create(
                in: ref, document: document, page: selection.page, range: selection.range, type: type,
                color: color)
            let item = created.item
            localChanges += 1
            register(created.undo, String(localized: "Anlegen"), store: store)
            let elapsed = start.duration(to: .now).components
            let milliseconds = Double(elapsed.seconds) * 1000 + Double(elapsed.attoseconds) / 1e15
            Self.logger.info("Markierung im Log nach \(milliseconds, format: .fixed(precision: 1)) ms")
            guard generation == self.generation else { return nil }
            updateCanEmbed()
            insert(item)
            self.selection = nil
            menu = nil
            let name = [MarkupColor(hex: item.color).name, MarkupMenu.label(of: item.type).0].joined(separator: ", ")
            Announcer.say(String(localized: "Markiert: \(name)"))
            return item
        } catch {
            guard generation == self.generation else { return nil }
            fail(error, since: returns)
            return nil
        }
    }

    /// Nimmt eine neue Annotation auf, nach Seite und oberer Kante geordnet wie im Kern.
    private func insert(_ item: MarkupItem) {
        markups.append(item)
        markups.sort { ($0.page, Self.top(of: $0)) < ($1.page, Self.top(of: $1)) }
    }

    /// Oberkante einer Markierung auf ihrer Seite (Punkte der Seite).
    static func top(of item: MarkupItem) -> CGFloat {
        if let ink = item.ink { return ink.reduce(CGRect.null) { $0.union($1.pathBounds) }.minY }
        return item.geometry?.bounds().minY ?? item.corners.first?.topLeft.y ?? 0
    }

    private func restyle(_ id: String, type: MarkupType?, color: String?) async {
        if let item = markups.first(where: { $0.id == id }), item.type == .ink {
            let name = type.map { $0 != item.type } == true ? String(localized: "Art ändern") : String(localized: "Farbe ändern")
            await changeInk(
                id, name: name,
                skip: { item, _ in (type ?? item.type) == item.type && (color ?? item.color) == item.color },
                write: { target, item throws(MarkupFailure) in
                    try await target.store.setStyle(target.id, type: type ?? item.type, color: color ?? item.color)
                },
                apply: { index in
                    let type = type ?? self.markups[index].type
                    self.markups[index].type = type
                    self.markups[index].color = color ?? self.markups[index].color
                    self.markups[index].opacity = type == .ink ? (self.markups[index].inkTool ?? .pen).opacity : type.opacity
                    self.markups[index].time = Date()
                })
            return
        }
        guard let id = await written(id), let store, let index = markups.firstIndex(where: { $0.id == id }) else { return }
        let item = markups[index]
        let type = type ?? item.type
        let color = color ?? item.color
        guard type != item.type || color != item.color else { return }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.setStyle(id, type: type, color: color)
            localChanges += 1
            register(
                step, type != item.type ? String(localized: "Art ändern") : String(localized: "Farbe ändern"),
                store: store)
            guard let index = markups.firstIndex(where: { $0.id == id }) else { return }
            markups[index].type = type
            markups[index].color = color
            markups[index].opacity = type == .ink ? (markups[index].inkTool ?? .pen).opacity : type.opacity
            markups[index].time = Date()
        } catch {
            fail(error, store: store, since: returns)
        }
    }

    // MARK: Links aus dem Export (#45)

    /// Wartet, bis die Markierungen der offenen Datei gelesen und neu verankert sind,
    /// höchstens `timeout`; danach gilt, was da ist.
    func whenLoaded(timeout: Duration = .seconds(10)) async {
        let deadline = ContinuousClock.now + timeout
        while loading || availability == .loading, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
    }

    // MARK: Export

    /// Ob es etwas nach Markdown zu exportieren gibt (#42): eine Markierung oder eine
    /// verwaiste Annotation mit Zitat oder Notiz, kein Lesezeichen (wie im Kern).
    var canExport: Bool {
        markups.contains { !$0.quote.isEmpty || !($0.note ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            || orphans.contains { $0.type != .other("bookmark") && (!($0.quote ?? "").isEmpty || $0.note) }
    }

    /// Was der Export der offenen Datei zeigt, wenn ihr Store ihn kann; `file` ist ihr Name,
    /// `today` der Tag des Exports (`yyyy-mm-dd`), `now` seine Zeit (`yyyy-mm-ddThh:mm:ssZ`).
    func markdownSource(file: String, today: String, now: String) async throws(MarkupFailure)
        -> (any MarkdownSource)?
    {
        guard let exporter = store as? any MarkdownExporter, let ref, let document else { return nil }
        return try await exporter.markdownSource(of: ref, in: document, file: file, today: today, now: now)
    }

    // MARK: Einbetten (#48)

    /// Der Einbetter der offenen Datei samt Dokument; nil, wenn sie sich nicht einbetten lässt.
    private var embedding: (embedder: any PDFEmbedder, ref: any MarkupDocumentRef, document: any OpenedDocument)? {
        guard canEmbed, let embedder = store as? any PDFEmbedder, let ref, let document else { return nil }
        return (embedder, ref, document)
    }

    /// Was das Einbetten der offenen Datei schreiben würde und was sie erlaubt.
    func embedInfo() async throws(MarkupFailure) -> EmbedInfo {
        guard let embedding, let url else { throw .notMarkable }
        var inLibrary = false
        if case .library = place { inLibrary = true }
        return try await embedding.embedder.embedInfo(
            of: embedding.ref, in: embedding.document, source: url.path, inLibrary: inLibrary)
    }

    /// Schreibt eine Kopie mit den Markierungen nach `target` (voller Pfad).
    func embedCopy(to target: String, allowSigned: Bool) async throws(MarkupFailure) -> Int {
        guard let embedding, let url else { throw .notMarkable }
        return try await embedding.embedder.embedCopy(
            of: embedding.ref, in: embedding.document, source: url.path, target: target, allowSigned: allowSigned)
    }

    /// Schreibt die Markierungen ins Original; danach wird die Datei neu geöffnet.
    func embedOriginal() async throws(MarkupFailure) -> Int {
        guard let embedding else { throw .notMarkable }
        return try await embedding.embedder.embedOriginal(of: embedding.ref, in: embedding.document)
    }

    /// Nimmt die letzte Einbettung zurück; danach wird die Datei neu geöffnet.
    func undoEmbedding() async throws(MarkupFailure) -> EmbedUndone {
        guard let embedding else { throw .notMarkable }
        return try await embedding.embedder.undoEmbedding(of: embedding.ref)
    }

    /// Macht dieses Gerät zum Einbett-Gerät der Bibliothek und liest den Stand neu.
    func becomeEmbedDevice() async throws(MarkupFailure) -> EmbedInfo {
        guard let embedding else { throw .notMarkable }
        try await embedding.embedder.becomeEmbedDevice()
        canUndoEmbedding = await embedding.embedder.canUndoEmbedding(of: embedding.ref)
        return try await embedInfo()
    }

    /// Schaltet das Einbetten beim Schließen für die Bibliothek um (#49).
    func setAutoEmbed(_ on: Bool) async throws(MarkupFailure) {
        guard let embedding else { throw .notMarkable }
        try await embedding.embedder.setAutoEmbed(on)
    }

    /// Was es zum Einbetten nach dem Schließen braucht (#49), zu lesen, bevor ein anderes
    /// Dokument kommt; nil ohne Dokument einer Bibliothek. Fragt den Handle statt `canEmbed`,
    /// weil der erst nachzieht, wenn die erste Annotation ganz geschrieben ist.
    func autoEmbedJob() -> AutoEmbedJob? {
        guard case .library = place, let embedder = store as? any PDFEmbedder, let ref, ref.state == .document,
            let document
        else { return nil }
        return AutoEmbedJob(embedder: embedder, ref: ref, document: document)
    }

    /// Notizen, Textfelder, Formen, Striche, Änderungen an Strichen und Löschungen, die noch auf
    /// dem Weg ins Log sind.
    var pendingWrites: [Task<Void, Never>] {
        [noteWrites, textWrites, shapeWrites, inkWrites, inkChanges, deletions].compactMap { $0 }
    }

    // MARK: Tags und Lesezeichen

    /// Alle Tags der Datei, für die Vorschläge: jeder einmal, alphabetisch.
    var documentTags: [String] {
        var seen = Set<String>()
        let all = (markups.flatMap(\.tags) + bookmarks.flatMap(\.tags)).filter { seen.insert($0).inserted }
        return all.sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }
    }

    /// Die Tags der Annotation `id`, Markierung oder Lesezeichen.
    func tags(of id: String) -> [String] {
        markups.first { $0.id == id }?.tags ?? bookmarks.first { $0.id == id }?.tags ?? []
    }

    /// Das Lesezeichen der Seite `page`, wenn sie eins hat.
    func bookmark(onPage page: Int) -> BookmarkItem? {
        bookmarks.first { $0.page == page }
    }

    /// Gibt der Annotation `id` den Tag aus `input`: ohne führendes # und Leerraum am Rand,
    /// in der Schreibung eines vorhandenen Tags, der nur in Groß- und Kleinschreibung abweicht.
    func addTag(_ input: String, to id: String) async {
        if markups.first(where: { $0.id == id })?.type == .ink {
            // Vor dem Warten: Beim ersten Strich gibt es den Store noch nicht, dann bestimmt der
            // Store des Strichs den Tag, mit den Tags von jetzt.
            let known = documentTags
            let normalized = store?.normalizeTag(input, known: known)
            if store != nil, normalized == nil { return }
            let tag = { (target: WrittenInk) in normalized ?? target.store.normalizeTag(input, known: known) }
            await changeInk(
                id, name: String(localized: "Tag hinzufügen"),
                skip: { item, target in tag(target).map { item.tags.contains($0) } ?? true },
                write: { target, _ throws(MarkupFailure) in
                    guard let tag = tag(target) else { return nil }
                    return try await target.store.addTag(target.id, tag: tag)
                },
                applyTarget: { target in
                    guard let tag = tag(target) else { return }
                    self.changeTags(of: target.id) { tags in if !tags.contains(tag) { tags.append(tag) } }
                })
            return
        }
        let generation = generation
        // Nicht im Store eines anderen Dokuments, das während des Wartens kam.
        guard let id = await written(id), generation == self.generation, let store else { return }
        guard let tag = store.normalizeTag(input, known: documentTags) else { return }
        guard !tags(of: id).contains(tag) else { return }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.addTag(id, tag: tag)
            localChanges += 1
            register(step, String(localized: "Tag hinzufügen"), store: store)
            changeTags(of: id) { tags in if !tags.contains(tag) { tags.append(tag) } }
        } catch {
            fail(error, store: store, since: returns)
        }
    }

    /// Nimmt der Annotation `id` den Tag `tag`.
    func removeTag(_ tag: String, from id: String) async {
        if markups.first(where: { $0.id == id })?.type == .ink {
            await changeInk(
                id, name: String(localized: "Tag entfernen"),
                skip: { item, _ in !item.tags.contains(tag) },
                write: { target, _ throws(MarkupFailure) in try await target.store.removeTag(target.id, tag: tag) },
                applyTarget: { target in self.changeTags(of: target.id) { tags in tags.removeAll { $0 == tag } } })
            return
        }
        guard let id = await written(id), let store, tags(of: id).contains(tag) else { return }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.removeTag(id, tag: tag)
            localChanges += 1
            register(step, String(localized: "Tag entfernen"), store: store)
            changeTags(of: id) { tags in tags.removeAll { $0 == tag } }
        } catch {
            fail(error, store: store, since: returns)
        }
    }

    private func changeTags(of id: String, _ change: (inout [String]) -> Void) {
        if let index = markups.firstIndex(where: { $0.id == id }) {
            change(&markups[index].tags)
        } else if let index = bookmarks.firstIndex(where: { $0.id == id }) {
            change(&bookmarks[index].tags)
        }
    }

    /// Setzt ein Lesezeichen namens `name` auf die Seite `page` oder entfernt das, das sie hat.
    /// Gibt das neue Lesezeichen zurück, damit die Ansicht es gleich umbenennen lässt.
    @discardableResult
    func toggleBookmark(page: Int, name: String) async -> BookmarkItem? {
        if let existing = bookmark(onPage: page) {
            await delete(existing.id)
            return nil
        }
        guard !creating else { return nil }
        creating = true
        defer { creating = false }
        let generation = generation
        let returns = returns
        do throws(MarkupFailure) {
            guard let target = try await writableTarget() else { return nil }
            localChanges += 1
            let created = try await target.store.createBookmark(in: target.ref, page: page, name: name)
            localChanges += 1
            register(created.undo, String(localized: "Lesezeichen setzen"), store: target.store)
            guard generation == self.generation else { return nil }
            updateCanEmbed()
            bookmarks.append(created.item)
            // Wie der Kern: nach Seite, dann nach dem Anlegen.
            bookmarks.sort { ($0.page, $0.created ?? .distantPast) < ($1.page, $1.created ?? .distantPast) }
            return created.item
        } catch {
            guard generation == self.generation else { return nil }
            fail(error, since: returns)
            return nil
        }
    }

    /// Benennt das Lesezeichen `id` um; ein leerer Name ändert nichts.
    func renameBookmark(_ id: String, to name: String) async {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let store, !name.isEmpty, let index = bookmarks.firstIndex(where: { $0.id == id }),
            bookmarks[index].name != name
        else { return }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.renameBookmark(id, name: name)
            localChanges += 1
            register(step, String(localized: "Umbenennen"), store: store)
            guard let index = bookmarks.firstIndex(where: { $0.id == id }) else { return }
            bookmarks[index].name = name
            bookmarks[index].time = Date()
        } catch {
            fail(error, store: store, since: returns)
        }
    }

    /// „Löschen“ im Kontextmenü der Liste: die Annotation `id` geht in den Papierkorb.
    func deleteAnnotation(_ id: String) async {
        await delete(id)
    }

    /// Die Annotationen der Datei für die Liste, in der Reihenfolge der Liste: nach Seite,
    /// auf einer Seite das Lesezeichen zuerst, dann die Markierungen von oben nach unten.
    var entries: [AnnotationEntry] {
        let marks = bookmarks.map { item in
            (page: item.page, top: -CGFloat.infinity, entry: AnnotationEntry(
                id: item.id, kind: .bookmark, color: nil, tags: item.tags,
                author: AnnotationAuthor(own: item.own, name: item.author)))
        }
        let items = markups.filter { !$0.id.hasPrefix(MarkupItem.inkDraftPrefix) }.map { item in
            (page: item.page, top: Self.top(of: item), entry: AnnotationEntry(
                id: item.id, kind: AnnotationKind(item.type), color: item.color.uppercased(), tags: item.tags,
                author: AnnotationAuthor(own: item.own, name: item.author)))
        }
        // Stabil nach Seite; innerhalb einer Seite stehen die Markierungen schon nach Kante.
        return (marks + items).enumerated()
            .sorted { ($0.element.page, $0.element.top, $0.offset) < ($1.element.page, $1.element.top, $1.offset) }
            .map(\.element.entry)
    }

    /// Die Liste mit `filter`: ohne Store (noch kein Begleitordner) gibt es keine Annotation.
    func list(filter: AnnotationFilter) -> AnnotationListResult {
        let entries = entries
        guard let store else { return AnnotationListResult(visible: entries.map(\.id)) }
        return store.filterList(entries, filter: filter, palette: colors.map(\.id))
    }

    // MARK: Notiz

    /// Getippt: geschrieben wird `noteDelay` nach dem letzten Tippen und beim Schließen. Eine
    /// neue Pop-up-Notiz entsteht mit dem ersten Zeichen.
    func editNote(_ text: String) {
        guard let current = note, current.text != text else { return }
        note?.text = text
        note?.editing = true
        noteVersion += 1
        if current.place != nil, createdNotes[current.markup] == nil, Self.noteText(text) != nil,
            !creatingNotes.contains(current.markup)
        {
            creatingNotes.insert(current.markup)
            queueNote(note, store: store, version: noteVersion)
        }
        if let store { unwritten = (current.markup, Self.noteText(text), noteVersion, store) }
        noteTask?.cancel()
        noteTask = Task { [weak self] in
            try? await Task.sleep(for: Self.noteDelay)
            guard !Task.isCancelled, let self else { return }
            self.noteTask = nil
            await self.saveNote(self.note, store: self.store)
        }
    }

    /// Wechselt zwischen Tippen und Anzeigen; „Fertig“ schreibt dabei gleich.
    func setNoteEditing(_ editing: Bool) {
        if !editing { saveNoteNow() }
        note?.editing = editing
    }

    /// Die App geht in den Hintergrund oder wird beendet: was getippt, aber noch nicht
    /// geschrieben ist, kommt ins Log; mit `wait` (beim Beenden) im Thread des Aufrufers.
    func flushNote(wait: Bool) {
        guard wait else { return saveNoteNow() }
        noteTask?.cancel()
        noteTask = nil
        // Auch eine geschlossene Notiz, deren Schreiben noch in der Reihe steht.
        flushTextBox()
        guard let pending = unwritten, pending.version > writtenVersion else { return }
        // Eine Pop-up-Notiz, die ihr erstes Zeichen noch nicht angelegt hat, und eine geleerte
        // bleiben, wie sie sind.
        guard let found = createdNotes[pending.markup]?.id ?? (note?.place == nil ? pending.markup : nil) else { return }
        let id = writtenInk[found]?.id ?? found
        guard !id.hasPrefix(MarkupItem.inkDraftPrefix) else { return }
        if pending.text == nil, markups.first(where: { $0.id == id })?.type == .note { return }
        pending.store.setNoteNow(id, text: pending.text)
        writtenVersion = pending.version
        unwritten = nil
        if let index = markups.firstIndex(where: { $0.id == id }) { markups[index].note = pending.text }
    }

    /// Der Text, wie er geschrieben wird: nur Leerraum ist keine Notiz.
    private static func noteText(_ text: String) -> String? {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : text
    }

    /// Schließt die Notiz und schreibt, was noch nicht geschrieben ist; eine leere
    /// Pop-up-Notiz geht in den Papierkorb, eine leere neue entsteht nicht.
    func closeNote() {
        saveNoteNow(closing: true)
        note = nil
        if menu.map({ if case .markup(let id) = $0.target { markups.first { $0.id == id }?.type == .note } else { false } })
            == true
        {
            menu = nil
        }
    }

    /// Ob `editor` eine Pop-up-Notiz ist (auch eine neue).
    private func isPopupNote(_ editor: NoteEditor) -> Bool {
        editor.place != nil || markups.first { $0.id == (createdNotes[editor.markup]?.id ?? editor.markup) }?.type == .note
    }

    /// „Übernehmen“: die andere Fassung gilt, sie steht nicht mehr als andere da.
    func takeVersion(_ version: NoteVersion) async {
        guard note != nil else { return }
        noteTask?.cancel()
        noteTask = nil
        note?.text = version.text ?? ""
        noteVersion += 1
        await saveNote(note, store: store, dropping: [version.version])
    }

    /// „Verwerfen“: die eigene Fassung bleibt, die andere geht.
    func discardVersion(_ version: NoteVersion) async {
        noteTask?.cancel()
        noteTask = nil
        await saveNote(note, store: store, dropping: [version.version])
    }

    /// Schreibt eine Notiz, deren Tippen noch nicht geschrieben ist, gleich; mit Notiz und
    /// Store von jetzt, damit ein Wechsel des Dokuments sie nicht verliert. Mit `closing`
    /// geht eine geleerte Pop-up-Notiz in den Papierkorb.
    private func saveNoteNow(closing: Bool = false) {
        guard let current = note else { return }
        let emptied = closing && Self.noteText(current.text) == nil && isPopupNote(current)
        // Auch ein Text, dessen Schreiben gescheitert ist (etwa bei nicht erreichbarer Bibliothek,
        // #238), wird erneut versucht.
        guard noteTask != nil || emptied || noteVersion > writtenVersion else { return }
        noteTask?.cancel()
        noteTask = nil
        queueNote(current, store: store, version: noteVersion, closing: closing)
    }

    /// Schreibt `note` und wartet darauf.
    private func saveNote(_ note: NoteEditor?, store: (any MarkupStore)?, dropping: [String] = []) async {
        await queueNote(note, store: store, dropping: dropping, version: noteVersion).value
    }

    /// Reiht das Schreiben einer Notiz sofort hinter dem vorigen ein, nie daneben. Ob sie eine
    /// Pop-up-Notiz ist, gilt wie beim Aufruf, auch wenn das Dokument danach wechselt.
    @discardableResult
    private func queueNote(
        _ note: NoteEditor?, store: (any MarkupStore)?, dropping: [String] = [], version: Int, closing: Bool = false
    ) -> Task<Void, Never> {
        let previous = noteWrites
        let popup = note.map(isPopupNote) ?? false
        let generation = generation
        // Zählt, damit ein Wechsel des Dokuments sich merkt, wohin eine neue Notiz gehört (#355).
        waitingWrites += 1
        // Hält das Modell, bis geschrieben ist, auch wenn die Hälfte gleich danach schließt.
        let write = Task {
            await previous?.value
            await self.writeNote(
                note, store: store, dropping: dropping, version: version, closing: closing, popup: popup,
                generation: generation)
            self.writeFinished()
        }
        noteWrites = write
        return write
    }

    private func writeNote(
        _ note: NoteEditor?, store: (any MarkupStore)?, dropping: [String], version: Int, closing: Bool,
        popup: Bool, generation: Int
    ) async {
        guard let note else { return }
        if note.place != nil, createdNotes[note.markup] == nil {
            // Im Dokument, in dem die Notiz begann, auch wenn es inzwischen geschlossen ist (#355).
            await createNote(note, version: version, generation: generation)
            return
        }
        // Die erste Pop-up-Notiz einer Bibliothek legt den Store erst an: dann gilt der, in den sie
        // kam, sonst der des Dokuments, solange es dasselbe ist.
        let created = createdNotes[note.markup]
        guard let store = store ?? created?.store ?? (generation == self.generation ? self.store : nil) else { return }
        var id = created?.id ?? note.markup
        if id.hasPrefix(MarkupItem.inkDraftPrefix) {
            // Notiz an einem Strich, den der Kern noch schreibt: danach unter seiner Kennung.
            guard let written = await written(id) else { return }
            id = written
        }
        // Ein neuerer Text ist schon geschrieben (etwa beim Beenden): dieser ist veraltet.
        guard version > writtenVersion || !dropping.isEmpty || closing else { return }
        let text = Self.noteText(note.text)
        let shown = markups.first { $0.id == id }
        if popup, text == nil {
            // Eine geleerte Pop-up-Notiz geht beim Schließen in den Papierkorb, nicht vorher.
            if closing { await delete(id, in: store, generation: generation) }
            return
        }
        guard version > writtenVersion || !dropping.isEmpty else { return }
        // Unverändert ist nichts zu schreiben; eine Notiz eines anderen Dokuments schreibt
        // immer, weil ihr alter Text nicht mehr hier steht.
        if let shown, text == shown.note, dropping.isEmpty {
            writtenVersion = max(writtenVersion, version)
            if let pending = unwritten, pending.version <= version { unwritten = nil }
            return
        }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            try await store.setNote(id, text: text, dropping: dropping)
            localChanges += 1
            writtenVersion = max(writtenVersion, version)
            if let pending = unwritten, pending.version <= version { unwritten = nil }
            guard let index = markups.firstIndex(where: { $0.id == id }) else { return }
            markups[index].note = text
            markups[index].otherNotes.removeAll { dropping.contains($0.version) }
            markups[index].time = Date()
        } catch {
            guard generation == self.generation else { return reportLate(error, "Notiz") }
            fail(error, store: store, since: returns)
        }
    }

    /// Legt die neue Pop-up-Notiz `note` mit ihrem Text im Dokument `generation` an; ein leerer
    /// Entwurf schreibt nichts.
    private func createNote(_ note: NoteEditor, version: Int, generation: Int) async {
        defer { creatingNotes.remove(note.markup) }
        guard let place = note.place, createdNotes[note.markup] == nil, let text = Self.noteText(note.text) else {
            return
        }
        guard
            let (item, store) = await createShape(
                page: place.page, type: .note, geometry: .point(place.point), color: place.color, text: text,
                generation: generation)
        else { return }
        createdNotes[note.markup] = (item.id, store)
        writtenVersion = max(writtenVersion, version)
        if self.note?.markup == note.markup {
            self.note?.markup = item.id
            self.note?.place = nil
        }
        if let pending = unwritten, pending.markup == note.markup, pending.version <= version { unwritten = nil }
    }

    // MARK: Notizen, Textfelder und Formen

    /// Die Markierungen, wie die Seite sie gerade zeigt: beim Ziehen mit der Lage des
    /// Ziehens, eine neue Pop-up-Notiz schon mit ihrem Symbol, ohne das offene Textfeld
    /// (das Feld zum Tippen steht darüber).
    var displayed: [MarkupItem] {
        var items = markups
        if let drag = shapeDrag {
            switch drag.kind {
            case .create(let type):
                items.append(draftItem(id: "draft-drag", page: drag.page, type: type, geometry: drag.geometry))
            case .move(let id, _), .resize(let id, _, _):
                if let index = items.firstIndex(where: { $0.id == id }) { items[index].geometry = drag.geometry }
            case .moveInk(let id, let original, _):
                if let index = items.firstIndex(where: { $0.id == id }) {
                    items[index].ink = original.map { $0.moved(by: drag.delta) }
                }
            }
        }
        if let note, let place = note.place, createdNotes[note.markup] == nil {
            var item = draftItem(id: note.markup, page: place.page, type: .note, geometry: .point(place.point))
            item.color = place.color
            items.append(item)
        }
        if let id = textBox?.markup { items.removeAll { $0.id == id } }
        if let erasing, !erasing.hits.isEmpty { items.removeAll { erasing.hits.contains($0.id) } }
        return items
    }

    /// Rahmen und Anfasser der ausgewählten Form beim Zoom `zoom`.
    func selectionMark(zoom: CGFloat) -> ShapeSelectionMark? {
        guard let selectedShape, textBox?.markup != selectedShape else { return nil }
        return ShapeSelectionMark(id: selectedShape, handleSize: MarkupLayer.handleScreenSize / max(zoom, 0.01))
    }

    private func draftItem(id: String, page: Int, type: MarkupType, geometry: ShapeGeometry) -> MarkupItem {
        MarkupItem(
            id: id, type: type, color: lastColor, opacity: type.opacity, page: page, corners: [], chars: 0..<0,
            quote: "", note: nil, time: nil, author: nil, own: true, geometry: geometry,
            lineWidth: ToolChoice(shape: type).flatMap(toolBox.width(for:)),
            fontSize: type == .textbox ? 12 : nil)
    }

    /// Ob ein Ziehen an `point` den Formen gilt und nicht der Auswahl im Text: mit Werkzeug,
    /// an der ausgewählten Form und ihren Anfassern, mit `anyShape` (Mac) an jeder.
    func claimsDrag(page: Int, point: CGPoint, tolerance: CGFloat, zoom: CGFloat, anyShape: Bool) -> Bool {
        guard canMark else { return false }
        // Mit der Freihand zeichnet der Stift (iPad) oder die Ansicht selbst (Mac), ebenso
        // radiert der Radierer und schiebt die Hand; ein Finger scrollt weiter.
        if tool?.inkTool != nil || tool == .eraser || tool == .hand { return false }
        if tool?.placedType != nil { return true }
        if handleHit(page: page, point: point, tolerance: tolerance, zoom: zoom) != nil { return true }
        guard let hit = shapeHit(page: page, point: point, tolerance: tolerance) else { return false }
        return anyShape || hit.id == selectedShape
    }

    /// Der Anfasser der ausgewählten Form an `point`.
    private func handleHit(page: Int, point: CGPoint, tolerance: CGFloat, zoom: CGFloat) -> (MarkupItem, Int)? {
        guard let selectedShape, let item = markups.first(where: { $0.id == selectedShape }), item.page == page,
            let geometry = item.geometry
        else { return nil }
        let reach = MarkupLayer.handleScreenSize / max(zoom, 0.01) / 2 + tolerance
        guard let index = geometry.handles.lastIndex(where: { hypot($0.x - point.x, $0.y - point.y) <= reach }) else {
            return nil
        }
        return (item, index)
    }

    /// Ziehen beginnt an `point` der Seite `page`: mit Werkzeug entsteht eine Annotation,
    /// an einem Anfasser ändert sich die Größe, auf einer Form wird sie verschoben.
    func beginShapeDrag(page: Int, point: CGPoint, tolerance: CGFloat, location: CGPoint, zoom: CGFloat) {
        menu = nil
        if textBox != nil { closeTextBox() }
        if let type = tool?.placedType {
            guard canMark else { return }
            let geometry: ShapeGeometry =
                switch type.shapeClass {
                case .point: .point(point)
                case .stroke: .line(from: point, to: point)
                default: .rect(CGRect(origin: point, size: .zero))
                }
            shapeDrag = ShapeDrag(
                kind: .create(type), page: page, start: point, location: location, zoom: zoom, geometry: geometry,
                current: point)
            return
        }
        if let (item, handle) = handleHit(page: page, point: point, tolerance: tolerance, zoom: zoom),
            let geometry = item.geometry
        {
            shapeDrag = ShapeDrag(
                kind: .resize(id: item.id, handle: handle, original: geometry), page: page, start: point,
                location: location, zoom: zoom, geometry: geometry, current: point)
            return
        }
        guard let hit = shapeHit(page: page, point: point, tolerance: tolerance) else { return }
        if let ink = hit.ink {
            clearSelection()
            selectedShape = hit.id
            let bounds = ink.reduce(CGRect.null) { $0.union($1.pathBounds) }
            shapeDrag = ShapeDrag(
                kind: .moveInk(id: hit.id, original: ink, bounds: bounds), page: page, start: point,
                location: location, zoom: zoom, geometry: .point(point), current: point)
            return
        }
        guard let geometry = hit.geometry else { return }
        clearSelection()
        selectedShape = hit.id
        shapeDrag = ShapeDrag(
            kind: .move(id: hit.id, original: geometry), page: page, start: point, location: location, zoom: zoom,
            geometry: geometry, current: point)
    }

    /// Das Ziehen ist an `point` der Seite, auf der es begann; die Lage bleibt auf der Seite.
    func moveShapeDrag(to point: CGPoint) {
        guard var drag = shapeDrag else { return }
        let size = pageSize(drag.page)
        let point = CGPoint(x: min(max(point.x, 0), size.width), y: min(max(point.y, 0), size.height))
        drag.current = point
        switch drag.kind {
        case .create(let type):
            switch type.shapeClass {
            case .point:
                drag.geometry = .point(point)
            case .stroke: drag.geometry = .line(from: drag.start, to: point)
            default:
                drag.geometry = .rect(
                    CGRect(
                        x: min(drag.start.x, point.x), y: min(drag.start.y, point.y), width: abs(point.x - drag.start.x),
                        height: abs(point.y - drag.start.y)))
            }
        case .move(_, let original):
            let bounds = original.bounds()
            // Ganz auf der Seite: der Weg endet an ihrem Rand.
            let dx = min(max(point.x - drag.start.x, -bounds.minX), size.width - bounds.maxX)
            let dy = min(max(point.y - drag.start.y, -bounds.minY), size.height - bounds.maxY)
            drag.geometry = original.moved(by: CGSize(width: dx, height: dy))
        case .resize(_, let handle, let original):
            drag.geometry = original.dragging(handle: handle, to: point)
        case .moveInk(_, _, let bounds):
            // Wie im Kern: die Punkte bleiben auf der Seite.
            let dx = min(max(point.x - drag.start.x, -bounds.minX), size.width - bounds.maxX)
            let dy = min(max(point.y - drag.start.y, -bounds.minY), size.height - bounds.maxY)
            drag.delta = CGSize(width: dx, height: dy)
        }
        shapeDrag = drag
    }

    /// Losgelassen: eine Geste schreibt genau eine Änderung. Unter `clickDistance` Weg gilt
    /// ein Ziehen mit Werkzeug als Klick und legt die Standardgröße an.
    func endShapeDrag() async {
        guard let drag = shapeDrag else { return }
        shapeDrag = nil
        let distance = hypot(drag.current.x - drag.start.x, drag.current.y - drag.start.y) * drag.zoom
        switch drag.kind {
        case .create(let type):
            tool = nil
            let geometry =
                distance < Self.clickDistance ? defaultGeometry(type, at: drag.start, page: drag.page) : drag.geometry
            await start(type, page: drag.page, geometry: geometry, at: drag.start, location: drag.location, zoom: drag.zoom)
        case .move(let id, let original):
            guard distance >= 1, drag.geometry != original else { return }
            await move(id, to: drag.geometry, from: original, name: String(localized: "Verschieben"))
        case .resize(let id, _, let original):
            guard distance >= 1, drag.geometry != original else { return }
            await move(id, to: drag.geometry, from: original, name: String(localized: "Größe ändern"))
        case .moveInk(let id, let original, _):
            guard distance >= 1, drag.delta != .zero else { return }
            await moveInk(id, by: drag.delta, from: original)
        }
    }

    /// Escape oder abgebrochene Geste: Ziehen, Zug des Radierers (ohne Löschen), Werkzeug und
    /// ausgewählte Form weg.
    func cancelShapes() {
        placing = nil
        shapeDrag = nil
        erasing = nil
        tool = nil
        selectedShape = nil
        if textBox != nil { closeTextBox() }
    }

    /// Klick mit Werkzeug: eine Annotation in Standardgröße an `point`.
    private func place(tool: Tool, page: Int, at point: CGPoint, location: CGPoint, zoom: CGFloat) async {
        guard canMark, let type = tool.placedType else { return }
        self.tool = nil
        clearSelection()
        await start(type, page: page, geometry: defaultGeometry(type, at: point, page: page), at: point,
            location: location, zoom: zoom)
    }

    /// Eine neue Form schreibt sofort; eine Pop-up-Notiz und ein Textfeld öffnen zum Tippen
    /// und entstehen mit dem ersten Zeichen.
    private func start(
        _ type: MarkupType, page: Int, geometry: ShapeGeometry, at point: CGPoint, location: CGPoint, zoom: CGFloat
    ) async {
        switch type {
        case .note:
            guard case .point(let middle) = geometry else { return }
            saveNoteNow(closing: true)
            nextDraft += 1
            note = NoteEditor(
                markup: "draft-note-\(nextDraft)", text: "", location: location, editing: true,
                place: NotePlace(page: page, point: middle, color: lastColor))
        case .textbox:
            guard case .rect(var rect) = geometry else { return }
            // Ein offenes Textfeld schreibt erst, bevor ein neues es ersetzt.
            if textBox != nil { closeTextBox() }
            rect.size.height = max(rect.height, TextBoxLayout.defaultSize.height)
            rect.size.width = max(rect.width, 24)
            nextDraft += 1
            textBox = TextBoxEditor(
                key: nextDraft, markup: nil, page: page, rect: rect, text: "", fontSize: 12, color: lastColor,
                minHeight: rect.height,
                origin: CGPoint(x: location.x - (point.x - rect.minX) * zoom, y: location.y - (point.y - rect.minY) * zoom),
                zoom: zoom)
        default:
            let generation = generation
            guard
                let (item, _) = await createShape(
                    page: page, type: type, geometry: geometry, color: lastColor, text: nil, generation: generation),
                generation == self.generation
            else { return }
            selectedShape = item.id
        }
    }

    /// Lage einer Annotation in Standardgröße an `point`, ganz auf der Seite.
    private func defaultGeometry(_ type: MarkupType, at point: CGPoint, page: Int) -> ShapeGeometry {
        let size = pageSize(page)
        func inside(_ rect: CGRect) -> CGRect {
            CGRect(
                x: min(max(rect.minX, 0), max(0, size.width - rect.width)),
                y: min(max(rect.minY, 0), max(0, size.height - rect.height)), width: min(rect.width, size.width),
                height: min(rect.height, size.height))
        }
        switch type.shapeClass {
        case .point:
            let side = MarkupLayer.noteSymbolSize
            let symbol = inside(CGRect(x: point.x - side / 2, y: point.y - side / 2, width: side, height: side))
            return .point(CGPoint(x: symbol.midX, y: symbol.midY))
        case .textbox: return .rect(inside(CGRect(origin: point, size: TextBoxLayout.defaultSize)))
        case .stroke:
            let line = inside(CGRect(x: point.x, y: point.y, width: Self.defaultLength, height: 0))
            return .line(from: line.origin, to: CGPoint(x: line.maxX, y: line.minY))
        default: return .rect(inside(CGRect(origin: point, size: Self.defaultArea)))
        }
    }

    private func pageSize(_ page: Int) -> CGSize {
        guard let document, document.pageSizes.indices.contains(page) else {
            return CGSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
        }
        return document.pageSizes[page]
    }

    /// Legt eine Notiz, ein Textfeld oder eine Form im Dokument `generation` an, auch wenn es
    /// inzwischen geschlossen ist (#355); der erste Eintrag der Bibliothek legt den
    /// Begleitordner an. Liefert die Annotation und den Store, in den sie kam.
    private func createShape(
        page: Int, type: MarkupType, geometry: ShapeGeometry, color: String, text: String?, generation: Int
    ) async -> (item: MarkupItem, store: any MarkupStore)? {
        let previous = shapeWrites
        // Vor dem ersten Warten, damit ein Wechsel des Dokuments sich ihr Ziel merkt.
        waitingWrites += 1
        // Wie die Farbe: die Breite von jetzt, nicht die nach dem Warten.
        let width = ToolChoice(shape: type).flatMap(toolBox.width(for:))
        let write = Task {
            await previous?.value
            return await self.writeShape(
                page: page, type: type, geometry: geometry, color: color, text: text, width: width, generation: generation)
        }
        shapeWrites = Task { _ = await write.value }
        return await write.value
    }

    private func writeShape(
        page: Int, type: MarkupType, geometry: ShapeGeometry, color: String, text: String?, width: CGFloat?,
        generation: Int
    ) async -> (item: MarkupItem, store: any MarkupStore)? {
        defer { writeFinished() }
        let returns = returns
        do throws(MarkupFailure) {
            // Wechselte das Dokument, solange sie wartete, kommt sie in das, in dem sie begann.
            guard let target = try await leftTarget(generation) else { return nil }
            localChanges += 1
            let created = try await target.store.createShape(
                in: target.ref, document: target.document, page: page, type: type, geometry: geometry, color: color,
                text: text, width: width)
            let item = created.item
            localChanges += 1
            register(created.undo, String(localized: "Anlegen"), store: target.store)
            // Angelegt ist sie auch, wenn das Dokument inzwischen wechselte: dann schreibt
            // das folgende Schreiben mit der Kennung weiter, gezeigt wird sie hier nicht.
            if generation == self.generation {
                updateCanEmbed()
                insert(item)
            }
            return (item, target.store)
        } catch {
            // Nur die Meldung: Das Dokument der Hälfte ist inzwischen ein anderes.
            guard generation == self.generation else {
                reportLate(error, type == .textbox ? "Textfeld" : type == .note ? "Notiz" : "Form")
                return nil
            }
            fail(error, since: returns)
            return nil
        }
    }

    /// Schreibt die neue Lage nach einem Ziehen; scheitert es, gilt die alte wieder.
    private func move(_ id: String, to geometry: ShapeGeometry, from original: ShapeGeometry, name: String) async {
        guard let store, let document else { return }
        // Erst nach dem Text eines gerade geschlossenen Textfelds, sonst gewänne dessen ältere Lage.
        await textWrites?.value
        guard let index = markups.firstIndex(where: { $0.id == id }) else { return }
        markups[index].geometry = geometry
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.setGeometry(id, document: document, geometry: geometry)
            localChanges += 1
            register(step, name, store: store)
            if let index = markups.firstIndex(where: { $0.id == id }) { markups[index].time = Date() }
        } catch {
            if let index = markups.firstIndex(where: { $0.id == id }) { markups[index].geometry = original }
            fail(error, store: store, since: returns)
        }
    }

    // MARK: Freihand

    /// Ein Strich mit dem Freihand-Werkzeug auf der Seite `page` (Punkte der Seite): er steht
    /// sofort da und wird geschrieben, jeder Strich als eigene Annotation; scheitert das
    /// Schreiben, verschwindet er mit einer Meldung. Das Werkzeug bleibt aktiv.
    func addInk(page: Int, stroke: InkStroke) {
        guard let style = inkStyle, document != nil, !stroke.points.isEmpty else { return }
        menu = nil
        selectedShape = nil
        nextInk += 1
        let draft = MarkupItem(
            id: "\(MarkupItem.inkDraftPrefix)\(nextInk)", type: .ink, color: style.color, opacity: style.tool.opacity, page: page,
            corners: [], chars: 0..<0, quote: "", note: nil, time: nil, author: nil, own: true, ink: [stroke],
            inkTool: style.tool)
        insert(draft)
        localChanges += 1
        waitingWrites += 1
        let previous = inkWrites
        let generation = generation
        // Hält das Modell, bis geschrieben ist, wie bei der Notiz.
        inkWrites = Task {
            await previous?.value
            await self.writeInk(draft, generation: generation)
        }
    }

    /// Merkt vor einem Wechsel des Dokuments, wohin die noch wartenden Striche (#328) und
    /// neuen Formen, Textfelder und Pop-up-Notizen (#355) gehören.
    private func leaveDocument() {
        guard waitingWrites > 0, let place, let document else { return }
        leftTargets[generation] = LeftTarget(place: place, document: document, store: store, ref: ref)
    }

    /// Ein Schreiben aus `waitingWrites` ist fertig; nach dem letzten gilt kein gemerktes Ziel
    /// mehr.
    private func writeFinished() {
        waitingWrites -= 1
        guard waitingWrites == 0, !leftTargets.isEmpty else { return }
        leftTargets = [:]
        // Ist die Datei wieder offen, hier oder in einer anderen Hälfte, zeigt sie das
        // Geschriebene erst nach einem Laden.
        libraries?.markupsChanged()
    }

    /// Wohin ein Strich oder eine neue Annotation des Dokuments `generation` geschrieben wird,
    /// auch wenn die Hälfte inzwischen ein anderes oder keins mehr zeigt; nil, wenn die Datei
    /// keine Markierungen bekommen kann.
    private func leftTarget(_ generation: Int) async throws(MarkupFailure)
        -> (store: any MarkupStore, ref: any MarkupDocumentRef, document: any OpenedDocument)?
    {
        if generation == self.generation {
            guard let document else { return nil }
            // Ist die Datei erkannt, gilt sie weiter, auch wenn ein erneutes Laden inzwischen
            // scheiterte: Der Strich wird geschrieben oder sein Fehler gemeldet.
            if !canMark, let store, let ref, ref.state == .document || ref.state == .unknown {
                return (store, ref, document)
            }
            if let target = try await writableTarget() { return (target.store, target.ref, document) }
            // Wechselte das Dokument währenddessen, gilt der gemerkte Ort.
            guard generation != self.generation else { return nil }
        }
        guard var left = leftTargets[generation] else { return nil }
        // Striche und Formen kommen aus zwei Reihen: Was die andere während des Wartens gemerkt
        // hat, gilt, wie bei `writableTarget`.
        if left.store == nil {
            let opened = try await libraries?.markupStore(for: left.place, create: true)
            left.store = leftTargets[generation]?.store ?? opened
            leftTargets[generation]?.store = left.store
        }
        guard let store = left.store else { return nil }
        if left.ref == nil {
            // Gemerkt, damit nur die erste Annotation eine neue Datei anmeldet.
            let identified = try await Self.identify(left.place, with: store)
            left.ref = leftTargets[generation]?.ref ?? identified
            leftTargets[generation]?.ref = left.ref
        }
        guard let ref = left.ref, ref.state == .document || ref.state == .unknown else { return nil }
        return (store, ref, left.document)
    }

    private func writeInk(_ draft: MarkupItem, generation: Int) async {
        defer {
            localChanges += 1
            writeFinished()
        }
        guard let tool = draft.inkTool, let strokes = draft.ink else { return }
        let returns = returns
        do throws(MarkupFailure) {
            guard let target = try await leftTarget(generation) else {
                markups.removeAll { $0.id == draft.id }
                return
            }
            let created = try await target.store.createInk(
                in: target.ref, document: target.document, page: draft.page, tool: tool, color: draft.color,
                strokes: strokes)
            let item = created.item
            writtenInk[draft.id] = (item.id, target.store)
            register(created.undo, String(localized: "Anlegen"), store: target.store)
            guard generation == self.generation else { return }
            updateCanEmbed()
            // Der Strich bleibt, wo er ist; nur die Kennung und die Werte des Kerns kommen dazu.
            if let index = markups.firstIndex(where: { $0.id == draft.id }) {
                markups[index] = item
            } else {
                insert(item)
            }
            // Was den Entwurf schon meint (Auswahl, Menü, Ziehen, Notiz), meint jetzt den Strich.
            if selectedShape == draft.id { selectedShape = item.id }
            if let menu, menu.target == .markup(draft.id) { self.menu = Menu(target: .markup(item.id), location: menu.location) }
            if note?.markup == draft.id { note?.markup = item.id }
            if let drag = shapeDrag, case .moveInk(draft.id, let original, let bounds) = drag.kind {
                shapeDrag = ShapeDrag(
                    kind: .moveInk(id: item.id, original: original, bounds: bounds), page: drag.page, start: drag.start,
                    location: drag.location, zoom: drag.zoom, geometry: drag.geometry, current: drag.current,
                    delta: drag.delta)
            }
        } catch {
            markups.removeAll { $0.id == draft.id }
            guard generation == self.generation else {
                // Nur die Meldung: Das Dokument der Hälfte ist inzwischen ein anderes.
                return reportLate(error, "Strich")
            }
            if selectedShape == draft.id { selectedShape = nil }
            fail(error, since: returns)
        }
    }

    /// Die Kennung, unter der der Kern einen Strich kennt: ein Entwurf wartet, bis er
    /// geschrieben ist; nil, wenn er nie geschrieben wurde (gescheitert, oder die Datei kann
    /// keine Markierungen bekommen). Gilt auch nach einem Wechsel des Dokuments; wer danach das
    /// offene Dokument ändert, prüft selbst, ob es noch dasselbe ist.
    private func written(_ id: String) async -> String? {
        guard id.hasPrefix(MarkupItem.inkDraftPrefix) else { return id }
        await inkWrites?.value
        return writtenInk[id]?.id
    }

    /// Wo der Strich `id` geschrieben steht, aufzurufen vor jedem Warten, solange er im offenen
    /// Dokument steht: Eine Kennung aus dem Kern gilt im Store von jetzt, ein Entwurf in dem, in
    /// den er geschrieben wird. Die Funktion liefert nil, wenn der Strich nie geschrieben wurde.
    private func locateInk(_ id: String) -> @MainActor () async -> WrittenInk? {
        guard let document else { return { nil } }
        guard id.hasPrefix(MarkupItem.inkDraftPrefix) else {
            guard let store else { return { nil } }
            let found = WrittenInk(id: id, store: store, document: document)
            return { found }
        }
        return {
            await self.inkWrites?.value
            return self.writtenInk[id].map { WrittenInk(id: $0.id, store: $0.store, document: document) }
        }
    }

    /// Ein Fehler, der erst nach einem Wechsel des Dokuments kommt: nur ins Log und als Meldung,
    /// nie über `fail`, sonst sperrte er das neue Dokument derselben Bibliothek (#337).
    private func reportLate(_ error: MarkupFailure, _ what: String) {
        Self.logger.error("\(what, privacy: .public) nach dem Schließen gescheitert: \(error.message, privacy: .private)")
        message = error.message
    }

    /// Schreibt eine Änderung am Strich `id` über die Reihe `inkChanges` (#337): nach dem
    /// Schreiben des Strichs und nach den Änderungen davor, in den Store, in den er kam, auch
    /// wenn das Dokument inzwischen ein anderes ist. `skip` sagt, ob die Änderung schon gilt,
    /// geprüft am Strich in `markups`; nach einem Wechsel wird immer geschrieben, weil sein
    /// Stand beim Aufruf die Änderungen davor in der Reihe nicht kennt. `write`
    /// schreibt, `apply` zieht die Ansicht nach und `revert` nimmt sie bei einem Fehler zurück,
    /// beide nur, solange das Dokument dasselbe ist. Scheitert die Änderung danach, bleibt das
    /// neue Dokument, wie es ist, und eine Meldung sagt es.
    private func changeInk(
        _ id: String, name: String,
        skip: @escaping @MainActor (MarkupItem, WrittenInk) -> Bool,
        write: @escaping @MainActor (WrittenInk, MarkupItem) async throws(MarkupFailure) -> (any MarkupUndoStep)?,
        apply: @escaping @MainActor (Int) -> Void = { _ in },
        applyTarget: @escaping @MainActor (WrittenInk) -> Void = { _ in },
        revert: @escaping @MainActor (Int) -> Void = { _ in }
    ) async {
        // Alles vor dem ersten Warten, damit das Schließen die Änderung schon in der Reihe findet.
        let locate = locateInk(id)
        let generation = generation
        let before = markups.first { $0.id == id }
        let previous = inkChanges
        let task = Task {
            await previous?.value
            guard let target = await locate() else { return }
            let current = generation == self.generation
            let item: MarkupItem
            if current {
                // Gelöscht oder gescheitert: Die Änderung entfällt ohne Meldung.
                guard let found = self.markups.first(where: { $0.id == target.id }) else { return }
                item = found
            } else {
                guard let before else { return }
                item = before
            }
            guard !current || !skip(item, target) else { return }
            self.localChanges += 1
            let returns = self.returns
            do throws(MarkupFailure) {
                let step = try await write(target, item)
                self.localChanges += 1
                self.register(step, name, store: target.store)
                if generation == self.generation {
                    if let index = self.markups.firstIndex(where: { $0.id == target.id }) { apply(index) }
                    applyTarget(target)
                } else {
                    // Das Schreiben des Strichs hat das schon vor der Änderung gemeldet.
                    self.libraries?.markupsChanged()
                }
            } catch {
                guard generation == self.generation else { return self.reportLate(error, "Änderung am Strich") }
                if let index = self.markups.firstIndex(where: { $0.id == target.id }) { revert(index) }
                self.fail(error, store: target.store, since: returns)
            }
        }
        inkChanges = task
        await task.value
    }

    /// Stiftart im Menü einer Freihand gewählt.
    func choose(inkTool: InkTool) async {
        guard let item = menuMarkup, item.type == .ink, item.inkTool != inkTool else { return }
        await changeInk(
            item.id, name: String(localized: "Stiftart ändern"),
            skip: { item, _ in item.inkTool == inkTool },
            write: { target, _ throws(MarkupFailure) in try await target.store.setInkTool(target.id, tool: inkTool) },
            apply: { index in
                self.markups[index].inkTool = inkTool
                self.markups[index].opacity = inkTool.opacity
                self.markups[index].time = Date()
            })
    }

    /// Schreibt den Weg nach dem Verschieben einer Freihand; scheitert es, gilt die alte Lage.
    private func moveInk(_ id: String, by delta: CGSize, from original: [InkStroke]) async {
        let moved = original.map { $0.moved(by: delta) }
        // Gleich an der neuen Stelle, auch ein Entwurf, der noch auf das Schreiben wartet.
        if let index = markups.firstIndex(where: { $0.id == id }) { markups[index].ink = moved }
        let generation = generation
        await changeInk(
            id, name: String(localized: "Verschieben"),
            skip: { _, _ in false },
            write: { target, _ throws(MarkupFailure) in
                // Der geschriebene Strich kam mit der alten Lage aus dem Kern.
                if generation == self.generation, let index = self.markups.firstIndex(where: { $0.id == target.id }) {
                    self.markups[index].ink = moved
                }
                return try await target.store.moveInk(target.id, document: target.document, by: delta)
            },
            apply: { index in self.markups[index].time = Date() },
            revert: { index in self.markups[index].ink = original })
    }

    // MARK: Breite

    /// Breite im Menü einer Form gewählt: Faktor auf die Grundbreite 2.
    func choose(weight: LineWeight) async {
        guard let item = menuMarkup, let choice = ToolChoice(shape: item.type), let base = choice.baseWidth,
            let store
        else { return }
        let width = base * weight.factor
        guard item.lineWidth != width else { return }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.setWidth(item.id, width: width)
            localChanges += 1
            register(step, String(localized: "Breite ändern"), store: store)
            guard let index = markups.firstIndex(where: { $0.id == item.id }) else { return }
            markups[index].lineWidth = width
            markups[index].time = Date()
        } catch {
            fail(error, store: store, since: returns)
        }
    }

    // MARK: Radierer

    /// Der Radierer setzt an `point` der Seite `page` auf; `zoom` rechnet die Reichweite in
    /// Punkte der Seite um.
    func beginErase(page: Int, point: CGPoint, zoom: CGFloat) {
        guard tool == .eraser, canMark else { return }
        menu = nil
        selectedShape = nil
        nextErasing += 1
        erasing = Erasing(serial: nextErasing, page: page, reach: Self.eraserReach / max(zoom, 0.01), last: point)
        erase(at: point)
    }

    /// Der Radierer ist an `point` der Seite, auf der er aufsetzte; dazwischen trifft er alles
    /// auf dem Weg, auch bei einem schnellen Zug.
    func moveErase(to point: CGPoint) {
        guard let current = erasing else { return }
        let distance = hypot(point.x - current.last.x, point.y - current.last.y)
        let steps = max(1, Int((distance / max(current.reach, 0.5)).rounded(.up)))
        for step in 1...steps {
            let share = CGFloat(step) / CGFloat(steps)
            erase(
                at: CGPoint(
                    x: current.last.x + (point.x - current.last.x) * share,
                    y: current.last.y + (point.y - current.last.y) * share))
        }
        erasing?.last = point
    }

    private func erase(at point: CGPoint) {
        guard let current = erasing else { return }
        for item in markups where item.page == current.page && item.ink != nil && !current.hits.contains(item.id) {
            if item.contains(point, tolerance: current.reach) { erasing?.hits.append(item.id) }
        }
    }

    /// Der Radierer hebt ab: alle getroffenen Striche gehen in einem Schritt in den Papierkorb.
    /// Scheitert das, kommen sie mit einer Meldung zurück.
    func endErase() async {
        guard let current = erasing, !current.hits.isEmpty else {
            erasing = nil
            return
        }
        // Vor dem Warten: Kennungen aus dem Kern im Store von jetzt, Entwürfe in dem, in den sie
        // kommen, auch beim ersten Strich ohne Store; nach den Änderungen, die schon in der Reihe
        // stehen (#337).
        let changes = inkChanges
        let locates = current.hits.map { locateInk($0) }
        let generation = generation
        await trackDeletion {
            await changes?.value
            var targets: [WrittenInk] = []
            for locate in locates {
                if let target = await locate() { targets.append(target) }
            }
            await self.erase(current, targets: targets, generation: generation)
        }.value
    }

    private func erase(_ current: Erasing, targets: [WrittenInk], generation: Int) async {
        // Ein Zug, der in der Zeit begann, läuft weiter; dieser löscht trotzdem.
        if erasing?.serial == current.serial { erasing = nil }
        // Nach einem Wechsel bleibt die Ansicht des neuen Dokuments, wie sie ist.
        let shown = generation == self.generation
        // Alle in einem Schritt, im Store des ersten; die Striche eines Zugs stehen in einem Dokument.
        guard let store = targets.first?.store else {
            if shown { markups.removeAll { current.hits.contains($0.id) } }
            return
        }
        let ids = targets.filter { $0.store === store }.map(\.id)
        let removed = shown ? markups.filter { ids.contains($0.id) || current.hits.contains($0.id) } : []
        if shown { markups.removeAll { ids.contains($0.id) || current.hits.contains($0.id) } }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            let step = try await store.deleteAll(ids)
            localChanges += 1
            register(step, String(localized: "Radieren"), store: store)
            // Das Schreiben der Striche hat sie den anderen Ansichten schon gemeldet.
            if generation != self.generation { libraries?.markupsChanged() }
        } catch {
            guard generation == self.generation else { return reportLate(error, "Radieren") }
            // Was vor dem Fehler gelöscht ist, bleibt gelöscht: das nächste Laden zeigt den
            // Stand des Logs, bis dahin stehen alle wieder da.
            for item in removed where !markups.contains(where: { $0.id == item.id }) { insert(item) }
            fail(error, store: store, since: returns)
            reload()
        }
    }

    /// Escape oder abgebrochene Geste: der Zug endet ohne Löschen.
    func cancelErase() {
        erasing = nil
    }

    // MARK: Favoriten und Pencil

    /// Ein Favorit gewählt: Werkzeug, Farbe und Breite gelten in dieser Hälfte; nur, wo
    /// Markieren geht.
    func apply(_ preset: ToolPreset) {
        guard canMark else { return }
        toolBox.color = preset.color
        toolBox.setWeight(preset.weight, for: preset.tool)
        tool = preset.tool.tool
    }

    /// Doppeltipp auf den Pencil mit „Zum Radierer wechseln“: zum Radierer und zurück.
    func toggleEraser() {
        tool = tool == .eraser ? (previousTool == .eraser ? nil : previousTool) : .eraser
    }

    /// Doppeltipp mit „Zum letzten Werkzeug wechseln“.
    func switchToPrevious() {
        tool = previousTool
    }

    // MARK: Textfeld

    /// „Text bearbeiten“ im Menü eines Textfelds: das Feld zum Tippen öffnet über ihm.
    func editTextBox() {
        guard let item = menuMarkup, item.type == .textbox, case .rect(var rect) = item.geometry else { return }
        if textBox != nil { closeTextBox() }
        var text = item.note ?? ""
        // Steht das Schreiben dieses Felds noch in der Reihe, gilt der zuletzt getippte Stand,
        // nicht der in der Liste (#298).
        if let pending = unwrittenText?.editor,
            markupID(of: pending) == item.id,
            Self.noteText(pending.text) != nil
        {
            text = pending.text
            rect = pending.rect
        }
        let tap = menuTap
        menu = nil
        let zoom = tap?.zoom ?? 1
        let origin =
            tap.map { CGPoint(x: $0.location.x - ($0.point.x - rect.minX) * zoom, y: $0.location.y - ($0.point.y - rect.minY) * zoom) }
            ?? .zero
        selectedShape = nil
        nextDraft += 1
        textBox = TextBoxEditor(
            key: nextDraft, markup: item.id, page: item.page, rect: rect, text: text, fontSize: item.fontSize ?? 12,
            color: item.color, minHeight: rect.height, origin: origin, zoom: zoom)
    }

    /// Getippt im Textfeld: es wächst mit dem Text, entsteht mit dem ersten Zeichen und
    /// schreibt `noteDelay` nach dem letzten Tippen und beim Schließen.
    func editText(_ text: String) {
        guard var editor = textBox, editor.text != text else { return }
        editor.text = text
        editor.rect.size.height = max(
            editor.minHeight, TextBoxLayout.height(text: text, width: editor.rect.width, fontSize: editor.fontSize))
        textBox = editor
        textDirty = true
        textTask?.cancel()
        textTask = nil
        if editor.markup == nil, !creatingTextBoxes.contains(editor.key) {
            guard Self.noteText(text) != nil else { return }
            creatingTextBoxes.insert(editor.key)
            queueTextWrite(editor, closing: false)
            return
        }
        textTask = Task { [weak self] in
            try? await Task.sleep(for: Self.noteDelay)
            guard !Task.isCancelled, let self, let editor = self.textBox else { return }
            self.textTask = nil
            self.queueTextWrite(editor, closing: false)
        }
    }

    /// Schließt das Textfeld und schreibt; leer geht es in den Papierkorb, ein leeres neues
    /// entsteht nicht.
    func closeTextBox() {
        guard let editor = textBox else { return }
        textTask?.cancel()
        textTask = nil
        textBox = nil
        queueTextWrite(editor, closing: true)
    }

    /// Beim Beenden: was getippt ist, sofort ins Log, auch ein gerade geschlossenes Textfeld,
    /// dessen Schreiben noch in der Reihe steht.
    private func flushTextBox() {
        textTask?.cancel()
        textTask = nil
        let open = textDirty ? textBox.map { (editor: $0, store: store, document: document) } : nil
        guard let pending = open ?? unwrittenText,
            let id = markupID(of: pending.editor),
            let store = pending.store ?? createdTextBoxes[pending.editor.key]?.store,
            let document = pending.document, Self.noteText(pending.editor.text) != nil
        else { return }
        store.setTextNow(id, document: document, text: pending.editor.text, geometry: .rect(pending.editor.rect))
        textDirty = false
        unwrittenText = nil
    }

    /// Stellt das Schreiben von `editor` in die Reihe, mit Store und Dokument von jetzt,
    /// damit ein Wechsel des Dokuments es nicht verliert.
    private func queueTextWrite(_ editor: TextBoxEditor, closing: Bool) {
        let previous = textWrites
        let store = store
        let document = document
        let generation = generation
        unwrittenText = (editor, store, document)
        // Zählt, damit ein Wechsel des Dokuments sich merkt, wohin ein neues Textfeld gehört (#355).
        waitingWrites += 1
        // Hält das Modell, bis geschrieben ist, wie bei der Notiz.
        textWrites = Task {
            await previous?.value
            await self.writeText(editor, closing: closing, store: store, document: document, generation: generation)
            self.writeFinished()
        }
    }

    /// Schreibt den Stand `editor` des Textfelds: legt es mit dem ersten Zeichen an, setzt
    /// danach Text und Lage, geleert beim Schließen in den Papierkorb.
    private func writeText(
        _ editor: TextBoxEditor, closing: Bool, store: (any MarkupStore)?, document: (any OpenedDocument)?,
        generation: Int
    ) async {
        defer {
            if let pending = unwrittenText, pending.editor == editor { unwrittenText = nil }
        }
        let text = Self.noteText(editor.text)
        guard let id = markupID(of: editor) else {
            defer { creatingTextBoxes.remove(editor.key) }
            // Im Dokument, in dem das Textfeld begann, auch wenn es inzwischen geschlossen ist (#355).
            guard let text else { return }
            guard
                let (item, store) = await createShape(
                    page: editor.page, type: .textbox, geometry: .rect(editor.rect), color: editor.color, text: text,
                    generation: generation)
            else { return }
            createdTextBoxes[editor.key] = (item.id, store)
            if textBox?.key == editor.key {
                textBox?.markup = item.id
                if textBox?.text == editor.text { textDirty = false }
            }
            return
        }
        // Das erste Textfeld einer Bibliothek legt den Store erst an: dann gilt der, in den es kam.
        guard
            let store = store ?? createdTextBoxes[editor.key]?.store ?? (generation == self.generation ? self.store : nil),
            let document
        else { return }
        guard let text else {
            if closing { await delete(id, in: store, generation: generation) }
            return
        }
        let shown = markups.first { $0.id == id }
        guard shown?.note != text || shown?.geometry != .rect(editor.rect) else {
            if textBox?.key == editor.key, textBox?.text == editor.text { textDirty = false }
            return
        }
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            try await store.setText(id, document: document, text: text, geometry: .rect(editor.rect))
            localChanges += 1
            if textBox?.key == editor.key, textBox?.text == editor.text { textDirty = false }
            guard let index = markups.firstIndex(where: { $0.id == id }) else { return }
            markups[index].note = text
            markups[index].geometry = .rect(editor.rect)
            markups[index].time = Date()
        } catch {
            guard generation == self.generation else { return reportLate(error, "Textfeld") }
            fail(error, store: store, since: returns)
        }
    }

    /// Kennung der Annotation zu `editor`, auch wenn erst sein erstes Zeichen sie angelegt hat.
    private func markupID(of editor: TextBoxEditor) -> String? {
        editor.markup ?? createdTextBoxes[editor.key]?.id
    }

    /// Textfelder, die ihr erstes Zeichen angelegt hat (Nummer des Felds zu Kennung und Store, in
    /// den es kam), und solche, deren Anlegen gerade läuft.
    @ObservationIgnored private var createdTextBoxes: [Int: (id: String, store: any MarkupStore)] = [:]
    /// Zuletzt in die Reihe gestellter Stand des Textfelds, bis er geschrieben ist.
    @ObservationIgnored private var unwrittenText: (editor: TextBoxEditor, store: (any MarkupStore)?, document: (any OpenedDocument)?)?
    @ObservationIgnored private var creatingTextBoxes: Set<Int> = []

    // MARK: Bibliothek

    /// Ändert die Bedeutung einer Farbe für alle Geräte der Bibliothek; leer entfernt sie.
    func setMeaning(_ meaning: String, for color: MarkupColor) async {
        guard let store else {
            message = String(localized: "Bedeutungen lassen sich erst nach der ersten Markierung der Bibliothek ändern.")
            return
        }
        let returns = returns
        do throws(MarkupFailure) {
            guard let changed = try await store.changeMeaning(meaning, of: color.id) else { return }
            colors = changed
        } catch {
            fail(error, store: store, since: returns)
        }
    }

    /// „Als eigenes Dokument übernehmen“ für eine Kopie.
    func adoptCopy() async {
        guard availability == .copy, let store, let place, let document, !adopting else { return }
        adopting = true
        defer { adopting = false }
        let generation = generation
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            // Vielleicht hat die andere Hälfte oder ein anderes Gerät sie schon übernommen;
            // dann gilt deren Dokument, sonst entstünde ein zweites mit denselben Markierungen.
            var fresh = try await Self.identify(place, with: store)
            guard generation == self.generation else { return }
            // Eine Kopie aus „Dokument wählen…“ erkennt der Kern wieder als mehrdeutig (#164).
            if fresh.state == .ambiguous, let ref, ref.state == .copy { fresh = ref }
            ref = fresh
            if fresh.state == .copy { try await store.adoptCopy(fresh) }
            localChanges += 1
            let shown = try await store.markups(of: fresh, in: document)
            guard generation == self.generation else { return }
            markups = shown
            updateCanEmbed()
            availability = Self.availability(of: fresh.state)
        } catch {
            fail(error, store: store, since: returns)
        }
    }

    // MARK: Mehrdeutige Datei

    /// „Dokument wählen…“: liest die Dokumente, die die Datei sein kann, und öffnet das Blatt.
    func showCandidates() async {
        guard availability == .ambiguous, let store, let ref else { return }
        let generation = generation
        let returns = returns
        do throws(MarkupFailure) {
            let found = try await store.candidates(of: ref)
            guard generation == self.generation else { return }
            candidates = found
            // Auch ohne Kandidaten (etwa alle inzwischen im Papierkorb): „Neues Dokument“ geht.
            showsCandidates = true
        } catch {
            guard generation == self.generation else { return }
            fail(error, store: store, since: returns)
        }
    }

    /// „Übernehmen“ im Blatt: Die Datei wird das Dokument `candidate` (Kennung), mit nil ein
    /// neues ohne Annotationen. Ein fehlendes Dokument bekommt die Datei als neue Fassung, ein
    /// vorhandenes macht sie zur Kopie (#164, docs/app.md, Abschnitt „Kopien und andere Fälle“).
    func chooseCandidate(_ candidate: String?) async {
        guard availability == .ambiguous, let store, let ref, !choosing else { return }
        choosing = true
        defer { choosing = false }
        let generation = generation
        localChanges += 1
        let returns = returns
        do throws(MarkupFailure) {
            try await store.choose(candidate, in: ref)
            localChanges += 1
            guard generation == self.generation else { return }
            showsCandidates = false
            candidates = []
            availability = Self.availability(of: ref.state)
            reload()
        } catch {
            guard generation == self.generation else { return }
            fail(error, store: store, since: returns)
        }
    }
}

// MARK: Tastatur und Hilfstechnik

extension MarkupModel {
    /// ⇧ und Pfeil: erweitert die Auswahl um `step`, ohne Auswahl ab der Einfügestelle, solange
    /// ihre Seite zu sehen ist, sonst ab der ersten sichtbaren Zeile. Schnelle Schritte laufen nacheinander; Escape verwirft wartende.
    func extendSelection(_ step: CaretStep) { self.step(step, selecting: true) }

    /// ⌥ und Pfeil: versetzt die Einfügestelle, an der die nächste Auswahl beginnt; ohne
    /// Auswahl erscheint sie zuerst an der ersten sichtbaren Zeile.
    func moveInsertion(_ step: CaretStep) { self.step(step, selecting: false) }

    private func step(_ step: CaretStep, selecting: Bool) {
        guard textBox == nil, let text = document as? TextSelecting else { return }
        let previous = caretSteps
        let generation = generation
        let round = beginQuery
        pendingSteps += 1
        caretSteps = Task {
            defer { self.pendingSteps -= 1 }
            await previous?.value
            guard generation == self.generation, round == self.beginQuery else { return }
            await self.extend(step, selecting: selecting, in: text)
        }
    }

    /// Weitergeblättert auf `pages`: Auswahl und wartende Schritte einer Seite, die nicht mehr zu
    /// sehen ist, fallen weg, damit keine Taste und kein Befehl ihr gilt.
    func flipped(to pages: Set<Int>, changed: Bool) {
        if pendingSteps > 0 && changed || selection.map({ !pages.contains($0.page) }) == true { clearSelection() }
    }

    /// Wartet auf die Schritte der Tastatur (Tests).
    func finishCaretSteps() async { await caretSteps?.value }

    /// Laufen noch Schritte der Auswahl, kommt `action` danach und gilt so der ganzen
    /// Auswahl; Escape dazwischen verwirft auch sie. false ohne laufende Schritte.
    private func afterSteps(_ action: @escaping @MainActor () -> Void) -> Bool {
        guard pendingSteps > 0, let steps = caretSteps else { return false }
        let generation = generation
        let round = beginQuery
        Task {
            await steps.value
            guard generation == self.generation, round == self.beginQuery else { return }
            action()
        }
        return true
    }

    /// Die Liste hat zur Annotation `id` gesprungen; die Eingabetaste gilt jetzt ihr, nicht
    /// mehr einer Auswahl oder Form von vorher.
    func shown(fromList id: String) {
        clearSelection()
        selectedShape = nil
        shownFromList = id
    }

    private func extend(_ step: CaretStep, selecting: Bool, in text: any TextSelecting) async {
        moveQuery += 1
        let query = moveQuery
        let generation = generation
        let start: TextCaret?
        /// Noch keine Stelle: Die Einfügestelle erscheint erst einmal dort.
        var appears = false
        if let selection {
            if let lastCaret, lastCaret.page == selection.page, lastCaret.anchor == selection.anchor,
                lastCaret.focus == selection.focus
            {
                start = lastCaret
            } else {
                start = TextCaret(page: selection.page, anchor: selection.anchor, focus: selection.focus)
            }
        } else {
            let part = canvas.source?.visiblePart ?? (0, .zero)
            if let insertion, canvas.source?.isVisible(insertion.page) ?? readingPages.contains(insertion.page) {
                start = insertion
            } else {
                appears = !selecting
                let lines = await text.pageLines(page: part.page)
                var found = TextCaret.start(page: part.page, top: part.rect.minY, lines: lines)
                // Doppelseite: ohne Text auf der linken Seite die daneben.
                for page in readingPages.sorted() where found == nil && page != part.page {
                    found = TextCaret.start(page: page, top: 0, lines: await text.pageLines(page: page))
                }
                start = found
            }
        }
        guard let start, let document else { return }
        var caret = appears ? start : await start.moved(step, in: text)
        if !selecting { caret.anchor = caret.focus }
        let range = min(caret.anchor, caret.focus)..<max(caret.anchor, caret.focus)
        let rects =
            range.isEmpty
            ? [ReadablePage(lines: await text.pageLines(page: caret.page)).rect(range)].compactMap { $0 }
            : await document.textRects(page: caret.page, start: range.lowerBound, count: range.count)
        guard query == moveQuery, generation == self.generation else { return }
        menu = nil
        selectedShape = nil
        shownFromList = nil
        lastCaret = caret
        selection = TextSelection(page: caret.page, anchor: caret.anchor, focus: caret.focus, rects: rects)
        // Das bewegliche Ende bleibt im Ausschnitt.
        if let end = caret.focus >= caret.anchor ? rects.last : rects.first {
            let x = caret.focus >= caret.anchor ? end.maxX : end.minX
            canvas.source?.reveal(page: caret.page, rect: CGRect(x: x, y: end.minY, width: 1, height: end.height))
        }
    }

    /// Eingabetaste: ein Werkzeug für Notiz, Textfeld oder Form setzt es in die Mitte der
    /// sichtbaren Seite, eine Auswahl bekommt ihr Menü (mit einem Werkzeug zum Markieren gleich
    /// die Markierung), sonst öffnet das Menü der ausgewählten oder zuletzt aus der Liste
    /// gezeigten Annotation. false ohne Ziel.
    func confirm() -> Bool {
        if afterSteps({ _ = self.confirm() }) { return true }
        if let tool, tool.placedType != nil { return placeInMiddle(tool) }
        if let selection, !selection.isEmpty {
            let end = selection.rects.last ?? .zero
            let location = canvas.source?.location(page: selection.page, point: CGPoint(x: end.midX, y: end.minY))
            endSelection(at: location ?? .zero)
            menu?.fromKeyboard = true
            return true
        }
        guard let id = selectedShape ?? shownFromList, markups.contains(where: { $0.id == id }) else { return false }
        openMenu(for: id, fromKeyboard: true)
        return true
    }

    /// Setzt `tool` in die Mitte des sichtbaren Teils der aktuellen Seite.
    @discardableResult
    private func placeInMiddle(_ tool: Tool) -> Bool {
        guard canMark, let source = canvas.source, let part = source.visiblePart else { return false }
        let middle = CGPoint(x: part.rect.midX, y: part.rect.midY)
        guard let location = source.location(page: part.page, point: middle) else { return false }
        let zoom = source.currentZoom
        Task { await place(tool: tool, page: part.page, at: middle, location: location, zoom: zoom) }
        return true
    }

    /// Öffnet das Menü der Annotation `id` an ihrer Stelle, ohne Klick.
    func openMenu(for id: String, fromKeyboard: Bool = false) {
        guard let item = markups.first(where: { $0.id == id }), let source = canvas.source else { return }
        let bounds = MarkupSpeech.bounds(item)
        source.reveal(page: item.page, rect: bounds)
        let point = CGPoint(x: bounds.midX, y: bounds.minY)
        guard let location = source.location(page: item.page, point: point) else { return }
        selection = nil
        selectedShape = item.geometry != nil || item.ink != nil ? item.id : nil
        menuTap = (item.page, point, location, source.currentZoom)
        menu = Menu(target: .markup(id), location: location, fromKeyboard: fromKeyboard)
    }

    /// „Hervorheben“ und die übrigen Arten im Menü „Markieren“: markiert die Auswahl oder
    /// ändert die Annotation mit offenem Menü; ohne beides schaltet es das Werkzeug.
    func mark(_ type: MarkupType) {
        if afterSteps({ self.mark(type) }) { return }
        if menuMarkup.map({ !$0.type.isShape && $0.type != .ink }) ?? false {
            Task { await choose(type: type) }
        } else if let selection, !selection.isEmpty {
            lastType = type
            let color = lastColor
            Task { _ = await create(type: type, color: color) }
        } else {
            tool = tool == .text(type) ? nil : .text(type)
        }
    }

    /// Farbe Nummer `index` der Bibliothek: für das nächste Werkzeug, dazu markiert sie die
    /// Auswahl oder färbt die Annotation mit offenem Menü.
    func chooseColor(at index: Int) {
        if afterSteps({ self.chooseColor(at: index) }) { return }
        guard colors.indices.contains(index) else { return }
        let color = colors[index]
        if menu == nil, let selection, !selection.isEmpty {
            toolBox.color = color.hex
            let type = lastType
            Task { _ = await create(type: type, color: color.hex) }
        } else {
            Task { await choose(color: color) }
        }
    }

    /// „Notiz“ im Menü „Markieren“: an der Auswahl oder der Annotation mit offenem Menü, sonst
    /// eine Pop-up-Notiz auf der Seite.
    func writeNote() {
        if afterSteps({ self.writeNote() }) { return }
        if let item = menuMarkup {
            editNote(of: item.id)
        } else if let selection, !selection.isEmpty {
            let color = lastColor
            mark(page: selection.page, range: selection.range, color: color, note: true)
        } else {
            placeInMiddle(.note)
        }
    }

    /// „Textfeld auf der Seite“.
    func writeTextBox() { placeInMiddle(.textbox) }

    /// Ob Menü, Notiz oder Textfeld über der Seite offen ist.
    var hasOverlay: Bool { menu != nil || note != nil || textBox != nil }

    /// Ob es etwas gibt, dem „Notiz“ gilt: „Notiz zur Auswahl“ statt „Notiz auf der Seite“.
    var hasNoteTarget: Bool { menuMarkup != nil || selection?.isEmpty == false }

    /// Öffnet die Notiz einer Annotation, an einem Textfeld das Feld zum Tippen.
    func editNote(of id: String) {
        openMenu(for: id)
        guard let item = menuMarkup, let location = menu?.location else { return }
        if item.type == .textbox {
            editTextBox()
        } else {
            openNote(for: id, at: location)
            note?.editing = true
        }
    }

    /// Hebt `range` der Seite in `color` hervor, mit `note` öffnet danach die Notiz.
    private func mark(page: Int, range: Range<Int>, color: String, note: Bool) {
        guard canMark, !range.isEmpty else { return }
        clearSelection()
        selection = TextSelection(page: page, anchor: range.lowerBound, focus: range.upperBound)
        toolBox.color = color
        Task {
            guard let item = await create(type: .highlight, color: color) else { return }
            if note { editNote(of: item.id) }
        }
    }

    /// Was VoiceOver auf der Seite auslöst.
    func perform(_ event: CanvasAccessibilityEvent) {
        switch event {
        case .select(let page, let range): select(page: page, range: range)
        case .mark(let page, let range, let color, let note): mark(page: page, range: range, color: color, note: note)
        case .openMenu(let id): openMenu(for: id, fromKeyboard: true)
        case .editNote(let id): editNote(of: id)
        case .delete(let id):
            Task {
                await delete(id)
                if !markups.contains(where: { $0.id == id }) { Announcer.say(String(localized: "Gelöscht")) }
            }
        }
    }

    /// Escape bei einer offenen Notiz schließt sie; false ohne Notiz.
    func escapeNote() -> Bool {
        guard note != nil else { return false }
        closeNote()
        return true
    }

    /// Auswahl von VoiceOver, leer die Einfügestelle; ihre Rechtecke kommen nach.
    private func select(page: Int, range: Range<Int>) {
        clearSelection()
        guard !range.isEmpty else {
            insertion = TextCaret(page: page, anchor: range.lowerBound, focus: range.lowerBound)
            return
        }
        guard let document else { return }
        let query = moveQuery
        let generation = generation
        selection = TextSelection(page: page, anchor: range.lowerBound, focus: range.upperBound)
        Task {
            let rects = await document.textRects(page: page, start: range.lowerBound, count: range.count)
            guard query == moveQuery, generation == self.generation, selection?.range == range else { return }
            selection?.rects = rects
        }
    }
}
