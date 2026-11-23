# Testdateien der Engine

Kleine PDFs für die Engine-Tests in `src/pdfium.rs`. Sie liegen im Repo statt im
Testkorpus (`tests/corpus/`), damit die Tests ohne Netz und unter Linux laufen.

Alle Dateien haben eine Seite von 200 x 100 pt, die linke Hälfte ist schwarz
gefüllt (wie `sample_pdf` in `crates/annotate-core/src/session.rs`).

| Datei | Schutz | Benutzerpasswort | Besitzerpasswort |
|---|---|---|---|
| `plain.pdf` | keiner | - | - |
| `aes256.pdf` | AES-256 (R6) | `geheim` | `besitzer` |
| `rc4-128.pdf` | RC4 128 Bit (R3) | `Schlüssel` | `besitzer` |
| `owner-only.pdf` | AES-128 (R4), nur Rechte eingeschränkt | leer | `besitzer` |

`rc4-128.pdf` prüft mit dem Umlaut, dass PDFium das Passwort selbst zwischen UTF-8
und Latin-1 umwandelt.

## Neu erzeugen

`plain.pdf` ist von Hand geschrieben (Inhaltsstrom `0 0 0 rg 0 0 100 100 re f`).
Die geschützten Dateien entstehen daraus mit qpdf 12:

```sh
qpdf --static-id plain.pdf --encrypt --user-password=geheim --owner-password=besitzer \
  --bits=256 -- aes256.pdf
qpdf --static-id --allow-weak-crypto plain.pdf --encrypt --user-password='Schlüssel' \
  --owner-password=besitzer --bits=128 --use-aes=n -- rc4-128.pdf
qpdf --static-id plain.pdf --encrypt --user-password= --owner-password=besitzer \
  --bits=128 --use-aes=y --print=none --modify=none --extract=n -- owner-only.pdf
```
