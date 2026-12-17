# Testdateien der Engine

Kleine PDFs für die Engine-Tests in `src/pdfium.rs`. Sie liegen im Repo statt im
Testkorpus (`tests/corpus/`), damit die Tests ohne Netz und unter Linux laufen.

Alle Dateien außer `annots.pdf` und `annots-locked.pdf` haben eine Seite von
200 x 100 pt, die linke Hälfte ist schwarz gefüllt (wie `sample_pdf` in
`crates/annotate-core/src/session.rs`).

| Datei | Schutz | Benutzerpasswort | Besitzerpasswort |
|---|---|---|---|
| `plain.pdf` | keiner | - | - |
| `aes256.pdf` | AES-256 (R6) | `geheim` | `besitzer` |
| `rc4-128.pdf` | RC4 128 Bit (R3) | `Schlüssel` | `besitzer` |
| `owner-only.pdf` | AES-128 (R4), nur Rechte eingeschränkt | leer | `besitzer` |
| `ids.pdf` | keiner | - | - |
| `annots-locked.pdf` | AES-128 (R4), Kopieren verboten | leer | `besitzer` |
| `copy-locked.pdf` | AES-256 (R6), Kopieren verboten | `geheim` | `besitzer` |

`ids.pdf` hat zusätzlich eine PDF-Dokument-ID (`/ID [<a1b2c3d400e5f6> <0f0e0d0c0b0a0908>]`,
mit einem Null-Byte im ersten Teil) und ein Info-Wörterbuch mit `/AmiscaraDocID
(urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b)` und `/Title` als UTF-16 („Über“).
`plain.pdf` hat beides nicht.

`annots.pdf` hat eine Seite von 300 x 200 pt mit dem Text „Hallo Welt“ (Helvetica 20)
und 15 Annotationen, in dieser Reihenfolge in `/Annots`: eine Textmarkierung über
„Hallo“ mit `/NM`, Notiz, Autor, Zeit, Deckkraft, Pop-up und eigener Darstellung, das
Pop-up dazu, eine Notiz ohne `/NM`, zwei Rechtecke mit demselben `/NM` (das zweite nur
mit Darstellung, blau gefüllt), eine Ellipse, Freihand, eine Linie, ein Vieleck, ein
Linienzug, ein Textfeld, ein Stempel, ein verstecktes Textfeld (`/F 2`), ein Link und
eine Textmarkierung ohne Text darunter. Die Engine-Tests und die Tests des Einlesens in
`crates/annotate-core` nutzen sie.

`annots-locked.pdf` ist `annots.pdf` mit verbotenem Kopieren (Bit 5 von `/P` aus,
Bit 10 für die Barrierefreiheit an). Die Engine-Tests prüfen damit `copy_allowed`, die
Tests in `crates/annotate-core`, dass ein Export keine Zitate herausgibt.

`copy-locked.pdf` ist `plain.pdf` mit beiden Passwörtern und verbotenem Kopieren. Die
Engine-Tests prüfen damit, dass das Besitzerpasswort das Kopieren freigibt und das
Benutzerpasswort nicht; von Hand prüft man damit „Kopieren“ in der App (#284).

`rc4-128.pdf` prüft mit dem Umlaut, dass PDFium das Passwort selbst zwischen UTF-8
und Latin-1 umwandelt.

## Neu erzeugen

`plain.pdf` ist von Hand geschrieben (Inhaltsstrom `0 0 0 rg 0 0 100 100 re f`),
`ids.pdf` ebenso, mit dem Info-Wörterbuch als Objekt 5 und `/Info` und `/ID` im Trailer.
`annots.pdf` schreibt `python3 annots.py` in diesem Ordner.
Die geschützten Dateien entstehen daraus mit qpdf 12:

```sh
qpdf --static-id plain.pdf --encrypt --user-password=geheim --owner-password=besitzer \
  --bits=256 -- aes256.pdf
qpdf --static-id --allow-weak-crypto plain.pdf --encrypt --user-password='Schlüssel' \
  --owner-password=besitzer --bits=128 --use-aes=n -- rc4-128.pdf
qpdf --static-id plain.pdf --encrypt --user-password= --owner-password=besitzer \
  --bits=128 --use-aes=y --print=none --modify=none --extract=n -- owner-only.pdf
qpdf --static-id annots.pdf --encrypt --user-password= --owner-password=besitzer \
  --bits=128 --use-aes=y --extract=n -- annots-locked.pdf
qpdf --static-id plain.pdf --encrypt --user-password=geheim --owner-password=besitzer \
  --bits=256 --extract=n -- copy-locked.pdf
```
