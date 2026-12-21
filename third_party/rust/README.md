# Lizenztexte für Rust

Texte, die `cargo about` nicht liefern kann, von Hand hinterlegt. `scripts/licenses.sh` baut sie in die Liste unter „Über“ ein (`docs/app.md`, Abschnitt „Lizenzen“), `index.json` ordnet sie zu.

## `crates/`: Bibliotheken ohne verwertbaren Text im Paket

`cargo about` setzt dort still einen Mustertext mit „Copyright (c) <year> <copyright holders>“ ein. `tools/licenses/build.py` bricht deshalb ab, wenn eine solche Bibliothek nicht in `index.json` steht, ebenso bei einem Eintrag, den es nicht mehr braucht.

| Datei | Für | Herkunft |
|---|---|---|
| `tantivy.txt` | `ownedbytes`, `tantivy-*` | `LICENSE` aus dem Paket `tantivy` 0.27.0 |
| `alloc-stdlib.txt` | `alloc-stdlib` | `LICENSE` aus dem Paket `alloc-no-stdlib` 2.0.4 (gleicher Autor, gleiches Repo) |
| `htmlescape.txt` | `htmlescape` | nirgends ein Text: MIT (SPDX) mit dem Autor aus `Cargo.toml` |
| `pdfium-render.txt` | `pdfium-render` | das Paket verweist nur auf MIT und Apache-2.0: MIT (SPDX) mit dem Autor aus `Cargo.toml` |

Neuer Fall: zuerst im Repo der Bibliothek nach dem Text suchen, sonst wie bei `htmlescape` vorgehen, und die Herkunft hier eintragen.

## `std/`: Rust-Standardbibliothek

Sie steckt in der App, `cargo about` kennt sie nicht. Stand: Rust 1.99.1. Quelle ist `COPYRIGHT-library.html` der Rust-Installation (`$(rustc --print sysroot)/share/doc/rust/`), eingeschränkt auf das, was für macOS und iOS eingebaut wird.

- `rust.txt`: `LICENSE-MIT` aus `rust-lang/rust`, Tag 1.99.1.
- `unicode.txt`: `share/doc/rust/licenses/Unicode-3.0.txt`, für die Tabellen in `library/core/src/unicode`.
- `crossbeam.txt`: MIT (SPDX) mit dem Rechteinhaber aus `COPYRIGHT-library.html`, für `library/std/src/sync/mpmc`.
- `compiler-builtins.txt`, `libm.txt`: `LICENSE.txt` aus `library/compiler-builtins` und `library/compiler-builtins/libm`.
- `backtrace.txt`, `portable-simd.txt`, `stdarch.txt`: `LICENSE-MIT` aus dem gleichnamigen Ordner in `library/`.
- alle übrigen: `LICENSE-MIT` (`miniz_oxide`: `LICENSE-MIT.md`) aus `library/vendor/<name>-<version>/`.

`library/` liegt nach `rustup component add rust-src` in `$(rustc --print sysroot)/lib/rustlib/src/rust/`.

Bei einem Wechsel der Rust-Version von Hand prüfen, ob in `COPYRIGHT-library.html` etwas dazugekommen ist; das prüft kein Skript.
