# Amiscara Annotate: Prüfbericht zu Konzept 0.1

Stand 2026-11-21. Geprüft wurden das fachliche Konzept, die Funktionsliste, das
Datenkonzept und der Umsetzungsplan in Version 0.1, dazu der Bericht des
Engine-Spikes. Zwei unabhängige Prüfungen: technische Machbarkeit und Logik der
Abläufe, Recht in Deutschland und der EU mit Lektorat. Die Befunde sind in
Version 0.2 eingearbeitet. Die rechtlichen Punkte sind eine fachliche
Einschätzung und ersetzen keine anwaltliche Prüfung.

## Entscheidungen nach der Prüfung

1. **Sichtbarer Ordner für die Begleitdaten.** Der Ordner heißt `Amiscara Annotate` statt `.amiscara-annotate`. Versteckte Ordner synchronisiert der Nextcloud-Client je nach Einstellung nicht, und die Dateien-App blendet sie aus. Dazu kommt eine Sync-Prüfung, die fehlende Geräte meldet.
2. **Ein Einbett-Gerät je Bibliothek.** Nur ein Gerät schreibt Annotationen ins Original. „Automatisch einbetten“ ist standardmäßig aus und wirkt nur beim Schließen eines Dokuments. Andere Geräte exportieren als Kopie.
3. **Claude Code wie in Amiscara Edit.** Nur als Build-Option, nie in Store-Builds, nur Aufruf des vom Nutzer installierten, unveränderten Programms. Im Release aus, bis Anthropic die Einbindung bestätigt.
4. **Lizenz MIT.** Einheitlich mit den anderen Amiscara-Apps. Alle gewählten Bibliotheken passen dazu.
5. **Dateizugriff auf Apple-Geräten über die Swift-Hülle.** Der Kern greift über ein Trait auf Dateien zu, auf Apple implementiert es die Swift-Hülle mit `NSFileCoordinator`, `NSFilePresenter` und dem Download ausgelagerter Dateien.
6. **KI-Regel sperrt Agenten.** „Nur lokal“ und „keine KI“ sperren Agentenrechte. Eine geteilte Bibliothek kann eine KI-Obergrenze tragen, die nur einschränkt.
7. **Endgültig gelöscht heißt entfernt.** Beim Verdichten verschwinden Inhalte endgültig gelöschter Objekte aus den Dateien der App. Versionen beim Sync-Dienst bleiben, das steht so in der Oberfläche.
8. **Datenschutz und Store-Formalien in M6**, nicht erst in V1.6.

## Technik und Logik

| Nr. | Schwere | Befund | Änderung in 0.2 |
|---|---|---|---|
| T1 | hoch | Regeln zum Zusammenführen unvollständig: `put` gegen Feld-HLC, `del` gegen gleichzeitiges `patch`, wiederbelebte Objekte nach `purge` | Tabelle in Datenkonzept 6.3 mit HLC je Feld, `restore`, dauerhaftem Grabstein, Mengen als OR-Set; als Eigenschaftstests in M3 |
| T2 | hoch | Zwei Geräte vergeben offline zwei Kennungen für dasselbe PDF | `document.alias`, die kleinere Kennung gewinnt (Datenkonzept 4); Dokumente erkennen schon in M3 |
| T3 | hoch | `NSMetadataQuery` meldet für vom Nutzer gewählte Ordner nicht zuverlässig, Dateien sind auf dem iPad ausgelagert, Schreiben braucht Dateikoordination | Dateizugriff über die Swift-Hülle (Datenkonzept 6.4), Spike iCloud in M1 |
| T4 | hoch | Versteckter Ordner wird von Nextcloud je nach Einstellung nicht synchronisiert | Sichtbarer Ordner `Amiscara Annotate`, Sync-Prüfung (Datenkonzept 3 und 6.6) |
| T5 | hoch | Wiederhergestellte Geräte übernehmen die Gerätekennung, zwei Schreiber je Log | Kennung von Sicherungen ausgeschlossen, fortlaufende Nummer je Zeile, neue Kennung bei Widerspruch (Datenkonzept 6.1) |
| T6 | hoch | Einbetten erzeugt auf anderen Geräten eine „neue Fassung“, gleichzeitiges Einbetten erzeugt Konfliktkopien | Einbett-Gerät, `document.version`, bekannte Fassungen, Kopie als eigener Status (Datenkonzept 4 und 5.4) |
| T7 | mittel | Neu-Verankerung läuft je Gerät und je Engine-Version | Anker als eigene Objekte je Annotation und Fassung, mit Engine-Version (Datenkonzept 5.2) |
| T8 | mittel | Lesen ab Position überspringt fehlerhafte Zeilen endgültig | Position rückt nur bis zur ersten ungültigen Zeile, danach Quarantäne mit Anzeige (Datenkonzept 6.5) |
| T9 | mittel | `library.json` hat mehrere Schreiber | Nach dem Anlegen unveränderlich, Vorgaben nur in den Änderungsdateien |
| T10 | mittel | Tags und Leinwandpositionen verlieren Änderungen bei Feld-LWW | Tags als Menge, Position und Größe als ein Feld, Verbindungen zu gelöschten Elementen gelten als gelöscht |
| T11 | mittel | HLC als Text mit Gerätenamen, Uhr in der Zukunft | HLC als Zahlen mit Gerätekennung, Zeilen über 24 Stunden in der Zukunft in Quarantäne |
| T12 | mittel | Text-Fingerabdruck leer bei Scans, gleiche `/ID` bei Vorlagen, Arbeitskopien bekommen keine Daten | Mindestens 500 Zeichen, Nachfrage bei mehrdeutiger ID, Kopie als eigenes Dokument übernehmbar |
| T13 | mittel | Live-Export: zwei Beschreibungen, zwei Geräte schreiben in denselben Vault | Ein verwalteter Bereich, ein Exportziel je Gerät mit Warnung (Datenkonzept 12, Konzept 6.4) |
| T14 | mittel | PencilKit über eigener Kachelansicht ist der schwierigste Teil der Oberfläche | Spike Stift in M1, nur Stiftarten ohne Textur, Zielwert für Latenz als Zahl |
| T15 | mittel | Meilensteine mit falschen Abhängigkeiten | Dokumente erkennen in M3, Fassungsregel und verdichteter Stand in M4, M1 verlangt nur Anzeigen |
| T16 | mittel | PDFium auf iOS braucht ein XCFramework mit Simulator-Slice; Index und Rendern teilen einen Mutex; XPC später | XCFramework in M1, Vorrang im Render-Worker, Trait über Prozessgrenze schneidbar |
| T17 | mittel | Zielwerte setzen lokale Dateien voraus, Index auf dem iPad würde alle PDFs laden | Zielwerte „Datei lokal vorhanden“, Index nur für vorhandene Dateien mit Anzeige, kein erweitertes Speicherlimit |
| T18 | mittel | Hintergrundausführung auf dem iPad fehlt | Abschnitt Lebenszyklus (Datenkonzept 6.7), `fsync` vor Rückmeldung |
| T19 | mittel | iPadOS kennt kein Standard-Programm für PDF | Nur auf dem Mac |
| T20 | mittel | MCP-Transport offen, Befehl umgeht Rechte, Vorschläge unbegrenzt | Streamable HTTP auf 127.0.0.1 mit Token, Befehl über die laufende App, Grenzen für Vorschläge, Export nur als Antwort |
| T21 | mittel | Apple-Modelle erst ab iPadOS 26 und mit kleinem Kontextfenster, keine Embeddings | Nur bei Verfügbarkeit, Abruf auf Token-Budget, Embeddings über `NLContextualEmbedding` |
| T22 | niedrig | Crate `fsrs` ist zum Trainieren gedacht, Lerntag und Tageslimit über Geräte ungeregelt | Planung mit `rs-fsrs`, Lerntag ab 4 Uhr, Tageslimit je Gerät |
| T23 | niedrig | Häufigster Schaden ist ein gelöschter Begleitordner, der sich verteilt | Tägliche Sicherung des zusammengeführten Stands aller Geräte |
| T24 | mittel | Widersprüche zwischen den Dokumenten (Lizenz, Lernprojekt, Dokumentstatus, Rücksprung-Link, Stufen) | Angeglichen |

## Recht

| Nr. | Schwere | Befund | Änderung in 0.2 |
|---|---|---|---|
| R1 | hoch | „Endgültig gelöscht“ ließ Inhalte in Logs und Sicherungen stehen (Art. 17 DSGVO in geteilten Bibliotheken) | Entfernen beim Verdichten, ehrliche Beschreibung (Datenkonzept 7 und 15) |
| R2 | hoch | Agentenrechte umgehen die KI-Regel „nur lokal“ | Sperre der Agentenrechte (Konzept 4.2) |
| R3 | mittel | Autorname und Gerätenamen in geteilten Bibliotheken | Autorname leer ab Werk, keine Namen in `devices/`, nur Datum, Hinweis beim ersten Öffnen |
| R4 | mittel | KI-Regel gilt nur je Gerät, Abos ohne Vertrag zur Auftragsverarbeitung | KI-Obergrenze als Vorgabe der Bibliothek, Hinweis bei Annotationen anderer Personen |
| R5 | mittel | Datenschutzerklärung erst in V1.6, obwohl Update-Prüfung und Download-Server Daten berühren | Datenschutzerklärung, Privacy Manifest und Datenschutzangaben in M6 |
| R6 | mittel | Apple Guideline 5.1.2(i) verlangt Zustimmung zur Weitergabe an KI von Dritten | Zustimmung je Anbieter vor der ersten Weitergabe |
| R7 | mittel | EU AI Act Art. 50: Kennzeichnung KI-erzeugter Inhalte | Herkunft (`generator`) bleibt nach dem Annehmen, Export und Einbetten kennzeichnen |
| R8 | mittel | Bedingungen von Claude Code und Sign in with ChatGPT | Entscheidung 3, Sign in with ChatGPT mit PKCE nach dessen Bedingungen |
| R9 | mittel | Urheberrecht: Rechte-Flags im PDF, Weitergabe geteilter Bibliotheken | `FPDF_GetDocPermissions` für Export, KI und MCP; Quellenangabe in der Standardvorlage; Zielgruppe Vereine auf eigene Vorlagen beschränkt |
| R10 | mittel | Lizenzpflichten unvollständig (UniFFI MPL-2.0, Drittlizenzen von PDFium) | Erlaubnisliste in `cargo deny`, Lizenzanzeige mit `cargo about` (Umsetzungsplan 2.2) |
| R11 | niedrig | Barrierefreiheitsstärkungsgesetz | Gilt nach Einschätzung nicht für eine kostenlose App einer Privatperson; Barrierefreiheit bleibt im MVP |
| R12 | niedrig | Haftung bei Datenverlust, absolute Zusagen | Zusagen abgeschwächt („ohne Konfliktkopien“, „Andere Fassung“) |
| R13 | niedrig | Store-Formalien (DSA-Händlerstatus, Impressum, Verschlüsselung, Google-Play-Regeln) | In M6 aufgenommen, Begründung zur Verschlüsselung im Repo |

## Lektorat

- Begriffe ergänzt und festgelegt: Fassung, Änderungsdatei, Lesestelle, Rücksprung-Link, Rücklink, Kommentar-Thread, Lerndaten, Einbett-Gerät, Agentenrecht, Agenten-Protokoll.
- „Karte“ heißt überall „Karteikarte“, „Signieren“ heißt „Unterschrift“, Signieren bleibt für digitale Signaturen (Stufe Später).
- Live-Export, Lernprojekt, Ort des MCP-Servers, Stufenlisten und Rücksprung-Link in allen Dokumenten angeglichen.
- Werbende Formulierungen entfernt, Verweise auf Amiscara Edit erklärt, Tippfehler und Grammatik korrigiert.

## Quellen

- Apple, Metadata Query Search Scopes: https://developer.apple.com/documentation/foundation/metadata-query-search-scopes
- Apple Developer Forums, Scopes außerhalb des Containers: https://developer.apple.com/forums/thread/689468
- Apple TN3193, Kontextfenster des On-Device-Modells: https://developer.apple.com/documentation/technotes/tn3193-managing-the-on-device-foundation-model-s-context-window
- Apple, Increased Memory Limit: https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.kernel.increased-memory-limit
- Apple App Review Guidelines: https://developer.apple.com/app-store/review/guidelines/
- Nextcloud, versteckte Dateien: https://help.nextcloud.com/t/adding-hidden-files-for-sync/96938
- rs-fsrs: https://docs.rs/rs-fsrs/latest/rs_fsrs/
- Anthropic, Claude Code Legal and compliance: https://code.claude.com/docs/en/legal-and-compliance
- OpenAI, Sign in with ChatGPT Terms: https://openai.com/policies/sign-in-with-chatgpt-terms/
- EU AI Act, Omnibus zu Fristen: https://www.gibsondunn.com/eu-ai-act-omnibus-agreement-postponed-high-risk-deadlines-and-other-key-changes/
- BFSG § 1: https://www.gesetze-im-internet.de/bfsg/__1.html
