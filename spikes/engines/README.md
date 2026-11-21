# Engine-Spike: PDF-Engine für Amiscara Annotate

Stand: 20.11.2026. Gemessen auf einem Mac mit Apple M4 Max (16 Kerne, 128 GB), macOS 27.2, rustc 1.99.1, Swift 6.4.2. Alle Zahlen stammen aus `./run.sh` in diesem Ordner, Rohdaten liegen nach einem Lauf in `out/results/` (nicht eingecheckt).

## Ziel

Welche PDF-Engine trägt die App auf Mac, iPad, iPhone, Windows, Linux und Android? Gefragt ist eine Engine, die aus Rust nutzbar ist, schnell rendert, Text mit Positionen liefert (Markieren, Auswahl, Suche), Annotationen und Formulare lesen kann und deren Lizenz zu einer kostenlosen App passt. Dazu: Womit schreiben wir Annotationen und Formularwerte in PDFs, inkrementell und ohne die Datei umzubauen?

## Kandidaten

| Engine | Version | Lizenz | Anbindung im Spike |
|---|---|---|---|
| PDFium | Binary `chromium/8165` (PDFium 160.0.8165.0) von github.com/bblanchon/pdfium-binaries | BSD-3 (PDFium) plus freizügige Drittlizenzen (FreeType, ICU, lcms, libjpeg-turbo, OpenJPEG, zlib u. a.), Binaries MIT | `pdfium-render` 0.9.5 (MIT OR Apache-2.0), dynamisch geladen; API-Stand `pdfium_8125`, läuft mit 8165 |
| MuPDF | 1.27.2 (im Crate gebündelt) | AGPL-3.0 oder kommerziell | `mupdf` 0.8.0 / `mupdf-sys` 0.8.0, aus Quellen gebaut, ohne JS/HTML/OCR |
| hayro | 0.9.0 (hayro, hayro-interpret, hayro-syntax) | Apache-2.0 OR MIT, reines Rust, `forbid(unsafe_code)` | direkt; Textextraktion selbst gebaut (eigenes `Device`, rund 60 Zeilen) |
| Apple PDFKit | macOS 27.2 | Systembibliothek, nur Apple | Swift-CLI `pdfkit/bench-pdfkit.swift` |
| Poppler | 26.11.0 (Homebrew) | GPL-2.0 oder GPL-3.0 | `poppler-rs` 0.26.0 (MIT) über poppler-glib und Cairo |
| pdf_oxide | 0.3.78, Feature `rendering` | MIT OR Apache-2.0, reines Rust (mit `unsafe` in Teilen) | direkt (Zusatzkandidat) |
| lopdf | 0.47.0 | MIT, reines Rust | Schreiben: Annotationen und Formularwert als inkrementelles Update |

Nur angesehen, nicht gemessen:

- **pdf.js** (Apache-2.0, JavaScript): kein Rust. Für die Tauri-Hülle denkbar, würde aber eine zweite Engine neben dem Rust-Kern bedeuten (andere Textpositionen, andere Darstellung). Seine Testdateien sind Teil unseres Korpus.
- **pdf-writer** 0.15 und **krilla** 0.8 (MIT OR Apache-2.0): erzeugen neue PDFs, bearbeiten keine bestehenden. Gut für einen späteren Export (z. B. Notizen als PDF), nicht für Annotationen in fremden Dateien.
- **hayro-write** 0.9: schreibt Seiten bestehender PDFs in neue Dateien um (Grundlage für krilla). Kein Annotations- oder Inkrementell-Werkzeug. Weitere hayro-Geschwister: hayro-svg (SVG-Export), hayro-jpeg2000, hayro-jbig2, hayro-ccitt, hayro-font, hayro-cmap. Eine Textextraktions- oder Annotations-Crate gibt es im hayro-Projekt nicht.
- **qpdf** (Apache-2.0) mit Crate `qpdf` 0.3.7: strukturelle Umbauten, Prüfen, Reparieren. qpdf schreibt die Datei immer neu und kann keine inkrementellen Updates anhängen. Im Spike nur als Prüfwerkzeug (`qpdf --check`).
- **`pdfium`** 0.10.4 (Crate von newinnovations): andere PDFium-Hülle, aber **GPL-3.0**. Kommt deshalb nicht in Frage. **`pdfium-auto`** 0.3.1 lädt nur Binaries für pdfium-render nach.
- **`pdf`** 0.10 (pdf-rs, MIT): Parser ohne Renderer. **stet-pdf-reader** 0.11 (reines Rust, Renderer mit Druckvorstufen-Fokus): sehr jung, kaum verbreitet. Diverse Forks von hayro und mupdf-sys auf crates.io bringen nichts Grundsätzliches.

## Testkorpus

Liegt in `corpus/` (gitignored), `./run.sh fetch` lädt alles nach. Keine privaten Dateien.

| Zweck | Datei | Quelle |
|---|---|---|
| (a) langes Textdokument, 756 Seiten, 21 MB | `iso32000.pdf` | Adobe, öffentliche Kopie von ISO 32000-1:2008, opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf |
| (b) Scan, 536 Seiten, JPEG 2000 plus JBIG2 (MRC) mit OCR-Textlage | `scan_cu31924028972333.pdf` | Internet Archive, Cornell-Scan „A student's history of philosophy“ (1913), archive.org/details/cu31924028972333 |
| (c) große Vektorkarte, 1 Seite 1728 x 2088 pt, 38 MB, mit Ebenen (OCG) | `usgs_sf_north.pdf` | USGS US Topo „San Francisco North“ 2021, prd-tnm.s3.amazonaws.com |
| (d) AcroForm, 199 Felder | `f1040.pdf`, `fw9.pdf` | IRS, www.irs.gov/pub/irs-pdf/ |
| (e) Annotationen vieler Typen | `annots/*.pdf` (16 Dateien) und `generated/annots_many.pdf` | pdf.js-Testsuite (github.com/mozilla/pdf.js, `test/pdfs`); `annots_many.pdf` erzeugt `pdfkit/gen-corpus.swift` aus drei Seiten von (a) mit Highlight, Underline, StrikeOut, Text, FreeText, Square, Circle, Line, Ink, Stamp, Link |
| (f) knifflige Dateien | `tricky/*.pdf` (9 Dateien): Transparenz (`alphatrans`, `blendmode`), Type3 (`Type3WordSpacing`, `issue18768_type3`), CID/CFF (`cid_cff`, `ArabicCIDTrueType`, `arial_unicode_ab_cidfont`), JPX und CCITT (`bug_jpx`, `ccitt_EndOfBlock_false`) | pdf.js-Testsuite |
| (f) CJK, horizontal und vertikal, Teilschriften ohne ToUnicode | `generated/cjk.pdf` | erzeugt mit CoreText (Hiragino, PingFang, Apple SD Gothic Neo) |

## Messmethode

- Jede Engine steckt hinter demselben Rust-Trait (`crates/common`): Öffnen, Seitengröße, Rendern in eine vorgegebene Pixelgröße, Zeichen mit Box, Suche. PDFKit ist als Swift-CLI mit gleichen Befehlen und gleicher JSON-Ausgabe nachgebaut.
- Release-Builds (`lto = "thin"`, `codegen-units = 1`). Zeiten als Median über 5 bis 7 Läufe (Karte: 3), in einem Prozess. Die Datei liegt dabei im Dateisystem-Cache, „Öffnen“ ist also warm gemessen. Öffnen schließt das Laden der ersten Seite ein.
- Rendern: 1x = 72 dpi (1 Punkt = 1 Pixel), 2x = 144 dpi, 3x = 216 dpi, weißer Hintergrund, mit Annotationen. Die „schwere Seite“ im Textdokument ist S. 748 (Gitter-Shading, Typ 6), die langsamste Seite unter PDFium.
- Miniaturen: alle Seiten auf 200 px Breite. Mit 8 Threads öffnet jeder Thread das Dokument selbst und holt sich die nächste Seite.
- Text: alle Seiten, Zeichen mit Box. Suche: Groß- und Kleinschreibung egal, native Suche der Engine; bei hayro Textextraktion plus einfache Suche.
- Speicher: maximaler RSS des ganzen Prozesses (`/usr/bin/time -l`).
- Korrektheit: Pixelvergleich jeder Testseite gegen PDFium (`crates/pixdiff`, Anteil Pixel mit Kanaldifferenz > 48). Zahlen über etwa 1 % habe ich mir als Bild angesehen (Karte, Scan, Gitter-Shading, Blend Modes, Formular, Annotationen).
- Schreiben: Highlight, Ink und Notiz auf S. 11 von (a), Textfeld in (d) ausfüllen. Geprüft wird, ob die Originalbytes unverändert vorne stehen (inkrementell), ob `qpdf --check` die Datei annimmt, ob PDFium die neuen Objekte wieder liest und wie die Datei in den anderen Engines aussieht.

## Ergebnisse

### Öffnen (Median ms)

| Datei | PDFium | MuPDF | hayro | Poppler | PDFKit | pdf_oxide |
|---|---|---|---|---|---|---|
| Text (756 S.) | 17 | 7.8 | 4.3 | 23 | 5.8 | 28 |
| Scan (536 S.) | 0.5 | 2.4 | 1.8 | 1.6 | 0.7 | 2.3 |
| Karte (1 S.) | 183 | 0.6 | 2.3 | 1.1 | 0.6 | 3.2 |

### Rendern einer Seite (Median ms)

| Seite | PDFium | MuPDF | hayro | Poppler | PDFKit | pdf_oxide |
|---|---|---|---|---|---|---|
| Text S.1 1x (595x842) | 0.3 | 0.5 | 0.5 | 0.7 | 0.2 | 0.6 |
| Text S.1 2x | 0.4 | 1.7 | 0.8 | 2.2 | 0.7 | 1.2 |
| Text S.1 3x | 0.9 | 3.9 | 1.7 | 4.7 | 1.6 | 1.6 |
| Text S.748 (Shading) 1x | 16.7 | 0.8 | 5.1 | 2.0 | 1.2 | 3.4 (falsch) |
| Text S.748 2x | 20 | 2.5 | 22 | 5.9 | 2.4 | 5.7 (falsch) |
| Text S.748 3x | 23 | 5.5 | 62 | 9.8 | 4.6 | 9.8 (falsch) |
| Scan S.11 1x (336x552) | 13 | 3.5 | 7.6 | 46 | 0.5 | 16 |
| Scan S.11 2x | 17 | 11.5 | 10.4 | 49 | 3.9 | 43 |
| Scan S.11 3x | 30 | 29 | 20 | 56 | 8.0 | 88 |
| Karte 1x (1728x2088) | 485 | 912 * | 117 | 1117 | 1459 * | 5333 |
| Karte 2x (3456x4176) | 1248 | 2471 * | 158 | 1261 | 2046 * | 21106 |
| Karte 3x (5184x6264) | 1957 | 7152 * | 201 | 1381 | 2905 * | 46804 |

\* MuPDF und PDFKit zeigen die Orthofoto-Ebene, die laut `/OCProperties` ausgeschaltet ist, und dekodieren dafür ein großes Bild. Das Ergebnis ist falsch (siehe Korrektheit), die Zeit nicht direkt vergleichbar.

### Alle Seiten als Miniatur (200 px breit), Gesamtzeit in s

| Lauf | PDFium | MuPDF | hayro | Poppler | PDFKit | pdf_oxide |
|---|---|---|---|---|---|---|
| Text, 756 S., 1 Thread | 1.23 | 1.06 | 1.02 | 1.96 | 1.05 | 10.3 |
| Text, 756 S., 8 Threads | 1.54 | 5.76 | **0.18** | 2.68 | 0.25 | 3.16 |
| Scan, 536 S., 1 Thread | 6.66 | 19.4 | 4.28 | 25.1 | 29.3 | 9.23 |
| Scan, 536 S., 8 Threads | 6.83 | 10.5 | **0.59** | 5.15 | 3.96 | 1.88 |

### Text mit Positionen und Suche

| Messung | PDFium | MuPDF | hayro | Poppler | PDFKit | pdf_oxide |
|---|---|---|---|---|---|---|
| Text aller 756 Seiten, ms | 594 | 636 | 541 | 1135 ** | 1020 | 437 |
| Zeichen ohne Leerraum | 1 673 659 | 1 673 699 | 1 673 553 | 1 673 645 | 1 643 326 | 1 673 594 |
| OCR-Text aller 536 Scan-Seiten, ms | 382 | 234 | 257 | 776 ** | 563 | 212 |
| Suche „annotation“ (Text), ms erster / weitere Läufe | 584 / 524 | 805 / 559 | 556 / 527 | 955 / 935 | 818 / 12 | 1207 / 1.0 |
| Treffer | 1241 | 1241 | 1241 | 1241 | 1227 | 1241 |
| Suche „philosophy“ (Scan), ms erster / weitere | 378 / 360 | 335 / 291 | 262 / 242 | 798 / 784 | 441 / 5.8 | 918 / 1.2 |
| Treffer | 694 | 694 | 694 | 694 | 694 | 694 |

\** Poppler nur Text ohne Positionen: `poppler-rs` bietet `poppler_page_get_text_layout` nicht sicher an.
PDFKit und pdf_oxide puffern den Text nach der ersten Suche, deshalb sind die Folgeläufe so schnell. Vergleichbar ist der erste Lauf. Die Zeichenboxen von PDFium, MuPDF, hayro und PDFKit stimmen auf S. 11 bis auf Bruchteile eines Punktes überein (Stichprobe der ersten Zeichen).

### Speicher-Spitze (RSS des Prozesses, MB)

| Lauf | PDFium | MuPDF | hayro | Poppler | PDFKit | pdf_oxide |
|---|---|---|---|---|---|---|
| Text-PDF öffnen | 25 | 15 | 43 | 21 | 26 | 115 |
| Karte 3x rendern (Bild allein 130 MB) | 504 | 1440 | 543 | 423 | 730 | 754 |
| Scan-Seite 3x | 61 | 60 | 95 | 70 | 78 | 138 |
| 756 Miniaturen, 1 Thread | 54 | 67 | 63 | 77 | 83 | 128 |
| 536 Scan-Miniaturen, 8 Threads | 80 | 513 | 273 | 421 | 541 | 520 |
| Text aller Seiten | 47 | 65 | 58 | 31 | 394 | 110 |

### Korrektheit (Pixel mit Kanaldifferenz > 48 gegenüber PDFium, in %)

Auswahl aus 37 Testseiten, vollständige Liste nach einem Lauf in `out/results/tables.md`.

| Seite | MuPDF | hayro | Poppler | PDFKit | pdf_oxide |
|---|---|---|---|---|---|
| Karte (OCG) | **50.4** | 0.6 | 3.2 | **48.1** | 10.2 |
| ISO S.748 Gitter-Shading | 0.5 | 0.6 | 0.6 | 0.6 | **10.8** |
| blendmode | 0.1 | 0.8 | 0.6 | 0.4 | **4.2** |
| Type3WordSpacing | 2.0 | 0.4 | 0.4 | 2.1 | **7.8** |
| ccitt_EndOfBlock_false | 0.2 | 0.6 | 0.9 | 3.6 | **5.3** |
| bug_jpx | **Absturz** | 0.0 | 0.0 | 1.7 | 0.0 |
| Scan S.11 | 3.4 | 4.7 | 0.0 | 0.2 | 6.7 |
| f1040 S.1 | 1.7 | 4.0 | 6.4 | 4.0 | 3.9 |
| annots_many (11 Typen) | 2.8 | 3.8 | 4.4 | 4.7 | 4.1 |
| 16 pdf.js-Annotationsdateien | 0.0 bis 0.3 | 0.0 bis 0.6 | 0.0 bis 0.4 | 0.0 bis 1.9 | 0.0 bis 0.4 |
| übrige knifflige Dateien und CJK | unter 0.8 | unter 0.8 | unter 0.9 | unter 0.8 | unter 1.0 |

Angesehen: Werte zwischen 1 und 7 % bei Scan, Formularen und dünnem Text sind Kantenglättung und Skalierfilter, inhaltlich sind die Bilder gleich. Echte Fehler: MuPDF und PDFKit zeigen die ausgeschaltete Orthofoto-Ebene der Karte; pdf_oxide zeichnet Gitter-Shadings nicht und einige Blend Modes falsch; MuPDF (über das Crate) stürzt beim Rendern von `bug_jpx.pdf` mit SIGSEGV ab (6 von 6 Läufen über `render`, ein `pngs`-Lauf kam durch).

Text in CJK-Teilschriften ohne ToUnicode (`cjk.pdf`): PDFium, MuPDF, Poppler und PDFKit liefern Japanisch, Chinesisch, Koreanisch und den vertikalen Satz. **hayro liefert nur das Chinesische** (die einzige Schrift mit ToUnicode) und gibt dort teils Kangxi-Radikale statt der normalen Zeichen aus. pdf_oxide verstümmelt einige chinesische Zeichen.

### Annotationen und Formulare

| | PDFium (pdfium-render) | MuPDF | lopdf | PDFKit | hayro |
|---|---|---|---|---|---|
| Vorhandene Annotationen lesen | ja, alle 12 Typen in `annots_many` | ja (Crate listet Link und Popup nicht) | roh (Dictionaries) | ja | rendert nur deren Appearance |
| Highlight, Ink, Notiz anlegen | ja; erzeugt Appearance selbst | ja; erzeugt Appearance | ja, Appearance selbst geschrieben | ja | nein |
| Inkrementell speichern | **PDFium ja (`FPDF_INCREMENTAL`, +28 KB, 58 ms), aber nicht über pdfium-render**: dort ist das Flag fest 0 und das Dokument-Handle intern. Im Spike über die rohen Bindings mit `unsafe`. pdfium-render selbst schreibt komplett neu (1,1 s, f1040 wächst von 220 auf 447 KB) | ja (+2,8 KB, f1040 +4 KB) | ja (+2,6 KB, 2,6 ms ohne Laden) | **nein**, schreibt immer neu; f1040 wächst auf 480 KB und `qpdf --check` meldet Fehler („stream dictionary lacks /Length key“) | nein |
| Formularfeld lesen / ausfüllen | ja / ja inkl. Appearance | ja / ja inkl. Appearance | roh / nur `/V` plus `NeedAppearances`, Aussehen erzeugt der Viewer | ja / ja | nein |
| Gegenprobe in anderen Engines | ok | ok in PDFium; PDFKit zeichnet die MuPDF-Ink schwarz und die Notiz als schwarzes Kästchen (PDFKit baut das Aussehen aus `/C` und Icon neu statt den Appearance-Stream zu nehmen) | in PDFium, MuPDF, hayro und PDFKit gleich | ok | |

Alle inkrementellen Dateien bestehen `qpdf --check`, die Originalbytes stehen unverändert vorne.

### Nebenläufigkeit

- **PDFium** ist nicht threadsicher. pdfium-render serialisiert jeden Aufruf über einen globalen Mutex (`thread_safe`, Standard). 8 Threads bringen nichts (1,23 s zu 1,54 s). Parallelität ginge nur über mehrere Prozesse, das ist auf iOS keine Option.
- **MuPDF**: ein Kontext pro Thread (Crate macht das selbst). Mit 8 Threads wird es beim Textdokument deutlich langsamer (1,06 s zu 5,76 s), beim Scan schneller. Vermutlich Sperren im gemeinsamen Speicher-Cache, nicht weiter untersucht.
- **hayro**: `Pdf` ist `Send + Sync`, Rendern skaliert fast linear (5,7- bis 7,3-fach mit 8 Threads). Der Render-Cache ist pro Aufruf und nicht teilbar (`Rc`).
- **PDFKit**: ein `PDFDocument` pro Thread skaliert gut (4- bis 7-fach).
- **Poppler** und **pdf_oxide**: skalieren beim Scan, beim Textdokument kaum.

### Binärgröße (Profil `minsize`, gestrippt, macOS arm64)

| | Größe | Zuwachs gegenüber Basis (484 KB) |
|---|---|---|
| hayro-Bench | 3,8 MB | rund 3,3 MB |
| MuPDF-Bench (ohne JS, HTML, OCR, ohne Zusatzschriften) | 4,4 MB | rund 3,9 MB |
| pdf_oxide-Bench | 6,3 MB | rund 5,8 MB |
| PDFium-Bench (Hülle) | 0,9 MB | rund 0,4 MB **plus libpdfium**: macOS 7,6 MB, iOS 7,2 MB, Android 6,8 MB |
| lopdf-Schreib-Spike | 1,0 MB | rund 0,5 MB |

### Cross-Compile (nur Bauen, nicht auf Gerät gestartet)

| Ziel | hayro | lopdf | pdfium-render | mupdf |
|---|---|---|---|---|
| aarch64-apple-ios | ok | ok | ok (PDFium-Binary für iOS-Gerät vorhanden, als dylib und Framework) | ok, aber erst mit `IPHONEOS_DEPLOYMENT_TARGET=17.0`, sonst fehlt beim Linken `___chkstk_darwin` |
| aarch64-linux-android (NDK 29) | ok | ok | ok (PDFium-Binary für Android arm64 vorhanden) | **Fehler**: braucht CXX und Bindgen-Sysroot, danach fehlen beim Linken alle `fz_*`-Symbole; nicht gelöst |

## Befunde je Engine

**PDFium (pdfium-render).** Funktional am vollständigsten: korrekt bei Karte (Ebenen), Shadings, Transparenz, CJK, Formularen und allen Annotationstypen, erzeugt Appearance-Streams für neue Annotationen und ausgefüllte Felder. Text mit Leerzeichen-Erkennung, native Suche, Zeichenboxen genau. Einzelseiten schnell bis sehr schnell, außer Gitter-Shading (17 ms bei 1x) und das Öffnen der Karte (183 ms). Schwächen: keine Parallelität, rund 7 MB C++-Binary pro Plattform aus fremder Quelle (bblanchon), pdfium-render ist ein Ein-Personen-Projekt und kann nicht inkrementell speichern. Das lässt sich mit einer kleinen FFI-Hilfsfunktion lösen (im Spike rund 40 Zeilen mit `unsafe`) oder mit einem Patch an pdfium-render. Zeichen-API von pdfium-render ist pro Zeichen mehrere FFI-Aufrufe durch den Mutex, für alle 756 Seiten trotzdem nur 0,6 s.

**MuPDF.** Schnell bei Text und Scans, gute Textextraktion, kann Annotationen anlegen und inkrementell speichern. Aber: AGPL, ignoriert in der Crate-Standardanbindung die Ebenen der Karte, braucht 1,4 GB für die Karte in 3x, stürzt bei `bug_jpx.pdf` ab, wird mit Threads beim Textdokument langsamer, Android-Build im Spike nicht hinbekommen. Für eine freie App unter freizügiger Lizenz ausgeschlossen.

**hayro.** Reines Rust ohne `unsafe`, beim Rendern auf Augenhöhe mit PDFium, bei der Karte fast zehnmal schneller (ausgeschaltete Ebene wird gar nicht erst dekodiert), skaliert mit Threads am besten, kleinstes Risiko bei Speichersicherheit und Build (cross-compiliert ohne Zutun). Schwächen: keine fertige Textextraktion (wir haben eine einfache gebaut: keine Wortabstände, Boxen aus Vorschubbreite geschätzt), CID-Schriften ohne ToUnicode bleiben stumm, keine Formulare, kein Schreiben, langsam bei Gitter-Shadings in hoher Auflösung, Version 0.x mit wöchentlich wechselnder API. Für Text, Auswahl und Formulare müssten wir viel selbst bauen.

**PDFKit.** Auf dem Mac schnell und parallel, aber: zeigt die ausgeschaltete Kartenebene, findet weniger Text (1227 statt 1241 Treffer, 30 000 Zeichen weniger), schreibt PDFs immer komplett neu und hat dabei die Formulardatei beschädigt, baut fremde Annotationen nach eigenen Regeln neu. Nur Apple. Als Engine für den Rust-Kern ungeeignet, weil Textpositionen und Zeichenindizes zwischen Apple und den anderen Plattformen auseinanderlaufen würden.

**Poppler.** Korrekt, aber bei Scans und Text am langsamsten, `poppler-rs` ohne Zeichenpositionen, GPL. Ausgeschlossen.

**pdf_oxide.** Schnelle Textextraktion und gepufferte Suche, aber Rendering mit sichtbaren Fehlern (Shadings, Blend Modes, Type3), Karte 25-mal langsamer als PDFium, hoher Speicherbedarf. Als Renderer nicht geeignet.

**lopdf.** Ideal für das, was wir schreiben müssen: inkrementelles Update anhängen, 2,6 ms, kleine Zuwächse, `qpdf --check` sauber, in allen Engines gleich dargestellt. Appearance-Streams müssen wir selbst erzeugen (Highlight mit Multiply, Ink als Pfad, Notiz-Symbol). Formularfelder füllt es nur roh (`/V`), das Aussehen setzt dann der Viewer neu. Laden der 21-MB-Datei dauert 0,2 bis 0,26 s, weil lopdf alle Objekte parst.

## Empfehlung

1. **Rendern, Text, Suche, Formulare lesen: PDFium über pdfium-render, auf allen Plattformen, auch auf Apple.** Begründung: die korrekteste Engine im Test, vollständig in Text (inkl. CJK ohne ToUnicode), Formularen und Annotationen, gleiche Ergebnisse auf jeder Plattform. Gleiche Zeichenindizes und Boxen überall sind für uns wichtig, weil Annotationen in einer Begleitdatei an Textstellen verankert werden und auf jedem Gerät gleich auflösen müssen. Geschwindigkeit pro Seite reicht deutlich; fehlende Parallelität fangen wir mit einem Render-Worker (eine Warteschlange, Abbruch veralteter Aufträge, Kacheln für große Seiten, Cache) ab.
2. **Engine hinter einem eigenen Trait im Kern kapseln** (wie `crates/common` im Spike) und **hayro als zweiten Renderer im Blick behalten**. Wenn hayro Textextraktion und CID-Fallbacks bekommt, wäre es der bessere Renderer: reines Rust, threadsicher, kein C++-Binary. Ein Wechsel nur für Miniaturen ist denkbar, mischt aber zwei Darstellungen.
3. **Schreiben: lopdf für Annotationen beim Einbetten** (eigene Appearance-Streams, immer `/C`, `/AP`, `/NM` setzen), **PDFium für das Ausfüllen von Formularen** mit `FPDF_INCREMENTAL` über eine kleine FFI-Funktion in der Engine-Anbindung (die einzige Stelle mit `unsafe`), oder vorher ein Patch an pdfium-render, der das Flag durchreicht.
4. **Lizenz des Repos: MIT oder MIT OR Apache-2.0.** Entschieden ist MIT (siehe `docs/umsetzungsplan.md`, Abschnitt 2.2). PDFium (BSD-3 plus freizügige Drittlizenzen), pdfium-render, hayro und lopdf passen dazu. Pflicht: Lizenztexte von PDFium und den Drittbibliotheken (`vendor/pdfium-*/licenses/`) in der App unter „Über“ ausliefern. MuPDF und Poppler würden die ganze App unter AGPL/GPL stellen, mit Quelltextpflicht auch für den Sync- und Netzwerkteil und dem bekannten Konflikt zwischen GPL und den App-Store-Bedingungen. Beides deshalb nicht verwenden.

## Risiken und offene Punkte

- **Gemessen** wurde nur auf einem M4 Max unter macOS. iPad, iPhone, Android, Windows und Linux sind nicht gemessen; iOS und Android nur gebaut, nicht gestartet. Tauri nicht getestet.
- Öffnen ist warm gemessen (Datei im Cache). Kaltstart von iCloud- oder Netzlaufwerken nicht gemessen.
- PDFium-Binaries stammen von bblanchon. Für Releases wollen wir sie reproduzierbar selbst bauen oder mindestens Version und Prüfsumme festhalten. iOS-Binary als dynamisches Framework, App wächst um rund 7 MB.
- pdfium-render: Ein-Personen-Projekt, keine Unterstützung für inkrementelles Speichern; API-Stand `pdfium_8125` gegen Binary 8165 lief, ist aber nicht garantiert.
- PDFium ist nicht threadsicher: Ein falscher Zugriff an pdfium-render vorbei (rohe FFI) muss denselben Mutex respektieren. XFA-Formulare gehen nur mit dem V8/XFA-Build (rund 25 MB), nicht geprüft.
- Speicher: Karte in 3x braucht 0,4 bis 1,4 GB. Große Seiten in Kacheln rendern.
- Interop: PDFKit baut fremde Annotationen nach eigenen Regeln. Was wir schreiben, muss vollständige Properties und Appearance-Streams haben.
- hayro-Zahlen gelten für Version 0.9.0; Annotationen werden gerendert, Verschlüsselung laut Doku nur eingeschränkt, nicht getestet.
- MuPDF-Android-Build und der MuPDF-Absturz bei `bug_jpx.pdf` sind nicht weiter untersucht, weil MuPDF wegen der Lizenz ausscheidet.
- Die hayro-Textextraktion im Spike ist ein Behelf; ihre Geschwindigkeit sagt wenig über eine vollständige Lösung mit Wortabständen und Lesereihenfolge.

## Reproduzieren

Voraussetzungen: Rust (stabil, Edition 2024), Xcode-Kommandozeilenwerkzeuge (swiftc), Homebrew mit `poppler` und `qpdf`, für den Android-Check das NDK unter `~/Library/Android/sdk/ndk`, Rust-Ziele `aarch64-apple-ios` und `aarch64-linux-android`.

```sh
cd spikes/engines
./run.sh fetch    # Korpus und PDFium-Binaries (corpus/, vendor/)
./run.sh build    # Rust-Benches und PDFKit-CLI
./run.sh bench    # Zeiten und Speicher -> out/results/bench_<engine>.jsonl
./run.sh render   # Bilder und Pixeldiff -> out/render/, out/results/diff.jsonl
./run.sh annot    # Schreiben und Gegenproben -> out/annot/, out/results/annot.jsonl
./run.sh size     # Binärgrößen -> out/results/size.txt
./run.sh cross    # iOS- und Android-Build -> out/results/cross.txt
./run.sh table    # Tabellen aus out/results
```

Einzelne Engines: `ENGINES="hayro pdfium" ./run.sh bench`. Ein voller Lauf dauert rund 20 Minuten.

Aufbau:

- `crates/common`: gemeinsamer Trait und Messbefehle (`open`, `render`, `thumbs`, `text`, `search`, `pngs`).
- `crates/bench-pdfium`, `bench-mupdf`, `bench-hayro`, `bench-poppler`, `bench-oxide`: je eine Engine. `bench-pdfium/src/bin/pdfium-annot.rs` und `bench-mupdf/src/bin/mupdf-annot.rs` lesen und schreiben Annotationen und Felder.
- `crates/annot-lopdf`: inkrementelles Schreiben mit lopdf.
- `crates/pixdiff`: Pixelvergleich und `montage` (Bilder untereinander).
- `pdfkit/`: PDFKit-CLI und Generator für `cjk.pdf` und `annots_many.pdf`.
- `tools/`: Prüfung gespeicherter Dateien (`check_save.py`) und Tabellen (`tables.py`).

Lints: Workspace mit `unsafe_code = "forbid"`. Ausnahme `bench-pdfium` (`deny`, einzige Freigabe im Modul `raw` von `pdfium-annot` für das inkrementelle Speichern). `bench-mupdf` ist als AGPL-3.0 markiert und nur Messwerkzeug.
