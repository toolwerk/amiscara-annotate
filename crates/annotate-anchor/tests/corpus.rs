//! Anchor tests on the corpus: real PDFs of `tests/corpus/pdf`, cases in
//! `tests/corpus/anchors.txt`, fixed results in `tests/corpus/anchors.json`.
//!
//! Every case marks a text on a page with [`annotate_anchor::mark`] and checks that the
//! anchor finds the place again ([`annotate_anchor::resolve`] gives `Exact`), that the
//! quote alone finds the same characters with the same quads, and that the quads lie on
//! the page. For the files with a checksum the anchor is compared with `anchors.json`: the
//! same file gives the same anchor on every device with the same PDFium version. The files
//! in `generated/` (made by PDFKit on macOS, without a checksum) only take the way there
//! and back.
//!
//! Ignored in a plain `cargo test` because they need the corpus; `scripts/check.sh` runs
//! them after `scripts/fetch-corpus.sh`. `AMISCARA_CORPUS_BLESS=1` writes `anchors.json`
//! instead of comparing against it.

use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use annotate_anchor::{Marked, Normalized, Resolution, mark, normalize, resolve};
use annotate_engine::{PDFIUM_VERSION, PageText, PdfEngine, PdfiumEngine};
use annotate_model::ObjectId;
use serde_json::{Map, Value, json};

type TestResult = Result<(), Box<dyn Error>>;

/// Allowed overhang of a quad beyond the visible box, in points.
const PAGE_TOLERANCE: f64 = 0.5;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus_dir() -> PathBuf {
    repo_root().join("tests/corpus")
}

/// The PDFium library: `AMISCARA_PDFIUM_DIR`, else the package of `scripts/fetch-pdfium.sh`.
fn library() -> Result<PathBuf, Box<dyn Error>> {
    let (package, file) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", _) => ("mac-univ", "libpdfium.dylib"),
        ("linux", "aarch64") => ("linux-arm64", "libpdfium.so"),
        ("linux", "x86_64") => ("linux-x64", "libpdfium.so"),
        (os, arch) => return Err(format!("no PDFium package for {os}/{arch}").into()),
    };
    let dir = match std::env::var_os("AMISCARA_PDFIUM_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => repo_root()
            .join("vendor")
            .join(format!("pdfium-{package}"))
            .join("lib"),
    };
    let library = dir.join(file);
    if !library.is_file() {
        return Err(format!(
            "PDFium missing at {}: run scripts/fetch-pdfium.sh or set AMISCARA_PDFIUM_DIR",
            library.display()
        )
        .into());
    }
    Ok(library)
}

/// One line `anchor <file> <page> <n> <text>` of `anchors.txt`: the `n`-th place (from 1)
/// of `text` on the page, white space ignored.
#[derive(Debug)]
struct Case {
    file: String,
    page: u32,
    nth: usize,
    text: String,
}

impl Case {
    fn key(&self) -> String {
        format!("{}#{}#{}#{}", self.file, self.page, self.nth, self.text)
    }

    fn generated(&self) -> bool {
        self.file.starts_with("generated/")
    }
}

fn parse_cases() -> Result<Vec<Case>, Box<dyn Error>> {
    let path = corpus_dir().join("anchors.txt");
    let content = std::fs::read_to_string(&path)?;
    let mut cases = Vec::new();
    for (number, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || format!("anchors.txt:{}: {line}", number + 1);
        let mut parts = line.splitn(5, ' ');
        if parts.next() != Some("anchor") {
            return Err(bad().into());
        }
        let (Some(file), Some(page), Some(nth), Some(text)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(bad().into());
        };
        cases.push(Case {
            file: file.to_string(),
            page: page.parse().map_err(|_| bad())?,
            nth: nth.parse().map_err(|_| bad())?,
            text: text.to_string(),
        });
    }
    Ok(cases)
}

/// The `nth` place (from 1) of `needle` in the page text, white space ignored, as a range
/// of characters of the page text.
fn find_nth(text: &PageText, needle: &str, nth: usize) -> Option<(u32, u32)> {
    let normalized = Normalized::of_page(text);
    let (content, source): (Vec<char>, Vec<usize>) = normalized
        .chars
        .iter()
        .zip(&normalized.source)
        .filter(|(c, _)| **c != ' ')
        .map(|(c, s)| (*c, *s))
        .unzip();
    let needle: Vec<char> = normalize(needle).chars().filter(|c| *c != ' ').collect();
    if needle.is_empty() || needle.len() > content.len() {
        return None;
    }
    let at = (0..=content.len() - needle.len())
        .filter(|&at| content[at..at + needle.len()] == needle[..])
        .nth(nth.checked_sub(1)?)?;
    let start = source[at];
    let end = source[at + needle.len() - 1] + 1;
    Some((u32::try_from(start).ok()?, u32::try_from(end).ok()?))
}

/// The fixed results of a case as stored in `anchors.json`.
fn expected_value(marked: &Marked) -> Value {
    json!({
        "page": marked.anchor.page,
        "chars": marked.anchor.chars,
        "quads": marked.anchor.quads,
        "exact": marked.quote.exact,
        "prefix": marked.quote.prefix,
        "suffix": marked.quote.suffix,
    })
}

/// Marks and resolves one case; the anchor values for `anchors.json` on success.
fn check_case(text: &PageText, case: &Case) -> Result<Marked, String> {
    let (start, end) = find_nth(text, &case.text, case.nth)
        .ok_or_else(|| format!("place {} of the text not on the page", case.nth))?;
    let annotation: ObjectId = "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f"
        .parse()
        .map_err(|err| format!("{err:?}"))?;
    let sha256 = "0".repeat(64);
    let marked = mark(
        text,
        case.page,
        start,
        end,
        annotation,
        &sha256,
        PDFIUM_VERSION,
    )
    .map_err(|err| format!("mark: {err}"))?;
    let wanted: String = normalize(&case.text)
        .chars()
        .filter(|c| *c != ' ')
        .collect();
    let got: String = marked.quote.exact.chars().filter(|c| *c != ' ').collect();
    if got != wanted {
        return Err(format!("quote {:?} is not the text", marked.quote.exact));
    }

    let exact = resolve(
        text,
        case.page,
        &marked.quote,
        Some(&marked.anchor),
        PDFIUM_VERSION,
    );
    if exact
        != (Resolution::Exact {
            chars: marked.anchor.chars,
        })
    {
        return Err(format!("with the anchor: {exact:?}"));
    }
    // Read by another engine version, the range must still carry its quote on the real text.
    let quoted = resolve(
        text,
        case.page,
        &marked.quote,
        Some(&marked.anchor),
        "other/1",
    );
    if quoted
        != (Resolution::Exact {
            chars: marked.anchor.chars,
        })
    {
        return Err(format!("with the anchor of another engine: {quoted:?}"));
    }
    let found = resolve(text, case.page, &marked.quote, None, PDFIUM_VERSION);
    let again = Resolution::Found {
        chars: marked.anchor.chars,
        quads: marked.anchor.quads.clone(),
    };
    if found != again {
        return Err(format!(
            "by the quote: {found:?}, anchor at {:?}",
            marked.anchor.chars
        ));
    }

    let frame = text.frame;
    let (left, bottom) = (f64::from(frame.origin_x), f64::from(frame.origin_y));
    let (right, top) = (
        left + f64::from(frame.width),
        bottom + f64::from(frame.height),
    );
    for quad in &marked.anchor.quads {
        for point in quad.chunks(2) {
            let (x, y) = (point[0], point[1]);
            let on_page = x >= left - PAGE_TOLERANCE
                && x <= right + PAGE_TOLERANCE
                && y >= bottom - PAGE_TOLERANCE
                && y <= top + PAGE_TOLERANCE;
            if !on_page {
                return Err(format!("quad {quad:?} beyond the page {frame:?}"));
            }
        }
    }
    // The two-column paper: the case lies in the right column.
    if case.file.starts_with("columns/") {
        let middle = left + (right - left) / 2.0;
        let left_of_middle = |q: &[f64; 8]| q.iter().step_by(2).any(|x| *x <= middle);
        if marked.anchor.quads.iter().any(left_of_middle) {
            return Err(format!(
                "quads {:?} not right of the middle {middle}",
                marked.anchor.quads
            ));
        }
    }
    Ok(marked)
}

#[test]
#[ignore = "needs the corpus: run scripts/check.sh"]
fn corpus_anchors() -> TestResult {
    let cases = parse_cases()?;
    let bless = std::env::var_os("AMISCARA_CORPUS_BLESS").is_some_and(|v| v == "1");
    let json_path = corpus_dir().join("anchors.json");
    let stored: Map<String, Value> = if bless {
        Map::new()
    } else {
        serde_json::from_str(&std::fs::read_to_string(&json_path)?)?
    };

    let mut engine = PdfiumEngine::new(&library()?)?;
    let mut documents = HashMap::new();
    let mut written = Map::new();
    let mut problems = Vec::new();
    for case in &cases {
        let path = corpus_dir().join("pdf").join(&case.file);
        if !path.is_file() {
            if case.generated() && !cfg!(target_os = "macos") {
                println!("skipped (macOS only): {}", case.file);
            } else {
                problems.push(format!(
                    "{}: {} is missing: run scripts/fetch-corpus.sh",
                    case.key(),
                    path.display()
                ));
            }
            continue;
        }
        let document = match documents.get(&case.file) {
            Some(id) => *id,
            None => match engine.open_file(&path, None) {
                Ok(id) => {
                    documents.insert(case.file.clone(), id);
                    id
                }
                Err(err) => {
                    problems.push(format!("{}: open failed: {err}", case.key()));
                    continue;
                }
            },
        };
        let text = match engine.page_text(document, case.page) {
            Ok(text) => text,
            Err(err) => {
                problems.push(format!("{}: page text: {err}", case.key()));
                continue;
            }
        };
        let marked = match check_case(&text, case) {
            Ok(marked) => marked,
            Err(problem) => {
                problems.push(format!("{}: {problem}", case.key()));
                continue;
            }
        };
        if case.generated() {
            continue;
        }
        let value = expected_value(&marked);
        if bless {
            written.insert(case.key(), value);
        } else {
            match stored.get(&case.key()) {
                Some(expected) if *expected == value => {}
                Some(expected) => problems.push(format!(
                    "{}: anchor differs from anchors.json\n  expected {expected}\n  got      {value}",
                    case.key()
                )),
                None => problems.push(format!(
                    "{}: missing in anchors.json (AMISCARA_CORPUS_BLESS=1 writes it)",
                    case.key()
                )),
            }
        }
    }
    if bless {
        std::fs::write(&json_path, serde_json::to_string_pretty(&written)? + "\n")?;
    } else {
        let keys: Vec<String> = cases.iter().map(Case::key).collect();
        for key in stored.keys().filter(|k| !keys.contains(k)) {
            problems.push(format!("{key}: in anchors.json but not in anchors.txt"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n").into())
    }
}
