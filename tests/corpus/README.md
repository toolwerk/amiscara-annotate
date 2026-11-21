# Testkorpus

Öffentliche PDFs aus dem Engine-Spike, gegen die `scripts/check.sh` die Engine prüft: gerenderte Seiten gegen Referenzbilder, Text, Suche und Seitengrößen gegen feste Erwartungen. Die PDFs liegen nicht in Git, sie werden mit Prüfsummen geladen.

## Inhalt

| Pfad | Zweck |
|---|---|
| `corpus.lock` | Liste der PDFs: Pfad, sha256, Quelle |
| `expected.txt` | Erwartungen, Format im Kopf der Datei |
| `reference/*.png` | Referenzbilder (RGB, 72 dpi, die Karte mit halber Auflösung), `<name>_p<seite>.png` |
| `gen-corpus.swift` | erzeugt auf dem Mac `generated/cjk.pdf` (japanisch, chinesisch, koreanisch, vertikal) und `generated/annots_many.pdf` (viele Annotationstypen) |
| `pdf/` | die geladenen PDFs, in `.gitignore` |

Die zwei erzeugten Dateien haben keine Prüfsumme und keinen Bildvergleich (Schriften und PDFKit hängen vom System ab), nur Text-Erwartungen. Unter Linux fehlen sie, die Tests überspringen sie.

Quellen: ISO 32000-1 (Adobe), ein gescanntes Buch (Internet Archive), eine Karte (USGS), die Formulare 1040 und W-9 (IRS) sowie Testdateien von pdf.js. Die Formulare und die pdf.js-Dateien kommen aus festen Ständen (Webarchiv-Schnappschuss, fester Commit), weil die Quellen sie sonst ändern und die Prüfsumme brechen würde.

## Ablauf

- `scripts/fetch-corpus.sh` lädt fehlende oder abweichende Dateien (rund 80 MB beim ersten Lauf), bricht bei falscher Prüfsumme mit Exit 1 ab und erzeugt auf dem Mac die zwei Dateien in `generated/`.
- `scripts/check.sh` ruft es auf und führt danach `cargo test -p annotate-engine --test corpus -- --ignored` aus. Ein einfaches `cargo test` und `scripts/test-linux.sh` lassen die Korpustests aus (`#[ignore]`) und bleiben offline.
- Bildvergleich: höchstens 0,05 % der Pixel dürfen um mehr als 48 je Farbkanal abweichen. Bei einer Abweichung liegen die gerenderte Seite und ein Diff-Bild (Unterschiede rot) in `target/corpus-diff/`.

## Referenzbilder neu schreiben

Wenn sich das Aussehen absichtlich ändert (zum Beispiel neue PDFium-Version):

```sh
AMISCARA_CORPUS_BLESS=1 cargo test -p annotate-engine --test corpus corpus_render -- --ignored
```

Die Referenzen stammen vom Mac. Rendert ein anderes System Seiten mit nicht eingebetteten Schriften anders, kann `Korpus` rot werden, ohne dass die Engine schlechter ist. Die neuen Bilder auf dem Mac erzeugen, neben den PDFs in Vorschau ansehen und mit dem Grund der Änderung einchecken. Ohne `AMISCARA_CORPUS_BLESS=1` ist ein fehlendes Referenzbild ein Fehler.

## Korpus ändern

1. Neue Datei: Zeile in `corpus.lock` (Pfad, `shasum -a 256`, https-Quelle, fest und nicht "latest"), Zeilen in `expected.txt`, dann Referenzbild wie oben schreiben.
2. Neue Version einer Quelle: neue sha256 und URL in `corpus.lock`, Erwartungen und Referenzen prüfen.
