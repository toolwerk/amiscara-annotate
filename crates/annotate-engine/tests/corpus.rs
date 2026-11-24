//! Corpus tests: real PDFs of `tests/corpus/pdf` against `tests/corpus/expected.txt`
//! (text, search, page sizes, outline) and against the reference images in `tests/corpus/reference`.
//!
//! The tests are ignored in a plain `cargo test` because they need the corpus (about 80 MB,
//! not in the repository). `scripts/check.sh` loads it with `scripts/fetch-corpus.sh` and runs
//! `cargo test -p annotate-engine --test corpus -- --ignored`.
//!
//! `AMISCARA_CORPUS_BLESS=1` writes the reference images instead of comparing against them.
//! A rendered page may differ from its reference by at most 0.05 % of the pixels, where a
//! pixel counts as different if one colour channel is off by more than 48.

use std::collections::HashMap;
use std::error::Error;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use annotate_engine::{DocumentId, PdfEngine, PdfiumEngine, SearchOptions, TileRequest};

type TestResult = Result<(), Box<dyn Error>>;

/// A pixel differs if a colour channel is off by more than this.
const CHANNEL_TOLERANCE: u8 = 48;
/// Allowed share of differing pixels: 5 in 10000.
const BAD_PIXELS_PER_10000: u64 = 5;
/// Allowed deviation of a page size in points.
const SIZE_TOLERANCE: f32 = 0.1;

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

/// One line of `expected.txt`.
#[derive(Debug)]
enum Check {
    Pages {
        file: String,
        count: u32,
    },
    Size {
        file: String,
        page: u32,
        width: f32,
        height: f32,
    },
    NonSpace {
        file: String,
        count: usize,
    },
    Search {
        file: String,
        hits: usize,
        query: String,
    },
    Contains {
        file: String,
        page: u32,
        text: String,
    },
    Render {
        file: String,
        page: u32,
        scale: f32,
    },
    Outline {
        file: String,
        entries: usize,
    },
    OutlineEntry {
        file: String,
        page: u32,
        title: String,
    },
    Annots {
        file: String,
        page: u32,
        /// Number of annotations by kind (`/Subtype`), sorted by kind.
        counts: Vec<(String, usize)>,
    },
}

impl Check {
    fn file(&self) -> &str {
        match self {
            Check::Pages { file, .. }
            | Check::Size { file, .. }
            | Check::NonSpace { file, .. }
            | Check::Search { file, .. }
            | Check::Contains { file, .. }
            | Check::Render { file, .. }
            | Check::Outline { file, .. }
            | Check::OutlineEntry { file, .. }
            | Check::Annots { file, .. } => file,
        }
    }
}

fn parse_expected() -> Result<Vec<Check>, Box<dyn Error>> {
    let path = corpus_dir().join("expected.txt");
    let content =
        std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let mut checks = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let at = |message: &str| format!("expected.txt:{}: {message}", index + 1);
        let check = match tokens.as_slice() {
            ["pages", file, count] => Check::Pages {
                file: file.to_string(),
                count: count.parse().map_err(|_| at("bad page count"))?,
            },
            ["size", file, page, width, height] => Check::Size {
                file: file.to_string(),
                page: page.parse().map_err(|_| at("bad page"))?,
                width: width.parse().map_err(|_| at("bad width"))?,
                height: height.parse().map_err(|_| at("bad height"))?,
            },
            ["nonspace", file, count] => Check::NonSpace {
                file: file.to_string(),
                count: count.parse().map_err(|_| at("bad count"))?,
            },
            ["search", file, hits, query @ ..] if !query.is_empty() => Check::Search {
                file: file.to_string(),
                hits: hits.parse().map_err(|_| at("bad hit count"))?,
                query: query.join(" "),
            },
            ["contains", file, page, text @ ..] if !text.is_empty() => Check::Contains {
                file: file.to_string(),
                page: page.parse().map_err(|_| at("bad page"))?,
                text: text.concat(),
            },
            ["render", file, page, scale] => Check::Render {
                file: file.to_string(),
                page: page.parse().map_err(|_| at("bad page"))?,
                scale: scale.parse().map_err(|_| at("bad scale"))?,
            },
            ["outline", file, entries] => Check::Outline {
                file: file.to_string(),
                entries: entries.parse().map_err(|_| at("bad entry count"))?,
            },
            ["outline-entry", file, page, title @ ..] if !title.is_empty() => Check::OutlineEntry {
                file: file.to_string(),
                page: page.parse().map_err(|_| at("bad page"))?,
                title: title.join(" "),
            },
            ["annots", file, page, counts] => Check::Annots {
                file: file.to_string(),
                page: page.parse().map_err(|_| at("bad page"))?,
                counts: parse_counts(counts).ok_or_else(|| at("bad annotation counts"))?,
            },
            _ => return Err(at(&format!("unknown or incomplete line '{}'", line.trim())).into()),
        };
        checks.push(check);
    }
    if checks.is_empty() {
        return Err("expected.txt has no checks".into());
    }
    Ok(checks)
}

/// `<kind>=<n>,...` sorted by kind; `-` for none.
fn parse_counts(text: &str) -> Option<Vec<(String, usize)>> {
    if text == "-" {
        return Some(Vec::new());
    }
    let mut counts = text
        .split(',')
        .map(|pair| {
            let (kind, count) = pair.split_once('=')?;
            Some((kind.to_string(), count.parse().ok()?))
        })
        .collect::<Option<Vec<(String, usize)>>>()?;
    counts.sort();
    Some(counts)
}

/// The engine and the documents opened so far.
struct Corpus {
    engine: PdfiumEngine,
    documents: HashMap<String, DocumentId>,
}

impl Corpus {
    fn new() -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            engine: PdfiumEngine::new(&library()?)?,
            documents: HashMap::new(),
        })
    }

    /// Opens `file` below `tests/corpus/pdf`. `None` if the file is generated by PDFKit and
    /// this is not macOS: it is skipped there.
    fn open(&mut self, file: &str) -> Result<Option<DocumentId>, String> {
        if let Some(id) = self.documents.get(file) {
            return Ok(Some(*id));
        }
        let path = corpus_dir().join("pdf").join(file);
        if !path.is_file() {
            if file.starts_with("generated/") && !cfg!(target_os = "macos") {
                return Ok(None);
            }
            return Err(format!(
                "{} is missing: run scripts/fetch-corpus.sh",
                path.display()
            ));
        }
        let id = self
            .engine
            .open_file(&path, None)
            .map_err(|err| format!("open failed: {err}"))?;
        self.documents.insert(file.to_string(), id);
        Ok(Some(id))
    }
}

/// Runs `check` on every line `select` accepts and fails with all problems at once.
fn run(
    select: fn(&Check) -> bool,
    check: fn(&mut Corpus, DocumentId, &Check) -> Result<(), String>,
) -> TestResult {
    let checks = parse_expected()?;
    let mut corpus = Corpus::new()?;
    let mut problems = Vec::new();
    let mut ran = 0;
    for expected in checks.iter().filter(|c| select(c)) {
        match corpus.open(expected.file()) {
            Ok(Some(document)) => {
                ran += 1;
                if let Err(problem) = check(&mut corpus, document, expected) {
                    problems.push(format!("{}: {problem}", expected.file()));
                }
            }
            Ok(None) => println!("skipped (macOS only): {}", expected.file()),
            Err(problem) => problems.push(format!("{}: {problem}", expected.file())),
        }
    }
    println!("{ran} checks run");
    if !problems.is_empty() {
        return Err(format!("{} problems:\n{}", problems.len(), problems.join("\n")).into());
    }
    Ok(())
}

fn text_check(corpus: &mut Corpus, document: DocumentId, check: &Check) -> Result<(), String> {
    let engine = &corpus.engine;
    let err = |e: annotate_engine::EngineError| e.to_string();
    match check {
        Check::Pages { count, .. } => {
            let got = engine.page_count(document).map_err(err)?;
            if got != *count {
                return Err(format!("{got} pages, expected {count}"));
            }
        }
        Check::Size {
            page,
            width,
            height,
            ..
        } => {
            let got = engine.page_size(document, *page).map_err(err)?;
            if (got.width - width).abs() > SIZE_TOLERANCE
                || (got.height - height).abs() > SIZE_TOLERANCE
            {
                return Err(format!(
                    "page {page} is {}x{} pt, expected {width}x{height}",
                    got.width, got.height
                ));
            }
        }
        Check::NonSpace { count, .. } => {
            let mut got = 0;
            for page in 0..engine.page_count(document).map_err(err)? {
                let text = engine.page_text(document, page).map_err(err)?;
                got += text.chars.iter().filter(|c| !c.ch.is_whitespace()).count();
            }
            if got != *count {
                return Err(format!(
                    "{got} characters without whitespace, expected {count}"
                ));
            }
        }
        Check::Search { hits, query, .. } => {
            let got = engine
                .search_document(document, query, SearchOptions::default())
                .map_err(err)?
                .len();
            if got != *hits {
                return Err(format!("{got} hits for '{query}', expected {hits}"));
            }
        }
        Check::Contains { page, text, .. } => {
            let got: String = engine
                .page_text(document, *page)
                .map_err(err)?
                .text()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if !got.contains(text.as_str()) {
                return Err(format!("page {page} does not contain '{text}'"));
            }
        }
        Check::Outline { entries, .. } => {
            let got = engine.outline(document).map_err(err)?.len();
            if got != *entries {
                return Err(format!("{got} outline entries, expected {entries}"));
            }
        }
        Check::OutlineEntry { page, title, .. } => {
            let outline = engine.outline(document).map_err(err)?;
            let Some(entry) = outline.iter().find(|e| e.title == *title) else {
                return Err(format!("no outline entry '{title}'"));
            };
            let got = entry.target.map(|t| t.page);
            if got != Some(*page) {
                return Err(format!(
                    "outline entry '{title}' leads to page {got:?}, expected {page}"
                ));
            }
        }
        Check::Annots { page, counts, .. } => {
            let mut got: Vec<(String, usize)> = Vec::new();
            for annotation in engine.page_annotations(document, *page).map_err(err)? {
                let kind = annotation.subtype.name();
                match got.iter_mut().find(|(k, _)| k == kind) {
                    Some((_, n)) => *n += 1,
                    None => got.push((kind.to_string(), 1)),
                }
            }
            got.sort();
            if got != *counts {
                let list: Vec<String> = got.iter().map(|(k, n)| format!("{k}={n}")).collect();
                return Err(format!(
                    "page {page} has annotations {}, expected otherwise",
                    list.join(",")
                ));
            }
        }
        Check::Render { .. } => {}
    }
    Ok(())
}

/// Page sizes, character counts, text and search.
#[test]
#[ignore = "needs the corpus: run scripts/check.sh"]
fn corpus_text() {
    report(run(|c| !matches!(c, Check::Render { .. }), text_check));
}

/// Rendered pages against the reference images.
#[test]
#[ignore = "needs the corpus: run scripts/check.sh"]
fn corpus_render() {
    report(run(|c| matches!(c, Check::Render { .. }), render_check));
}

/// Fails the test with the problems as plain text (a returned error would print escaped).
fn report(result: TestResult) {
    if let Err(problems) = result {
        panic!("{problems}");
    }
}

/// An RGB image with 8 bits per channel.
struct Rgb {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

fn render_check(corpus: &mut Corpus, document: DocumentId, check: &Check) -> Result<(), String> {
    let Check::Render {
        file, page, scale, ..
    } = check
    else {
        return Ok(());
    };
    let err = |e: annotate_engine::EngineError| e.to_string();
    let size = corpus.engine.page_size(document, *page).map_err(err)?;
    let width = (size.width * scale).round() as u32;
    let height = (size.height * scale).round() as u32;
    let tile = corpus
        .engine
        .render_tile(
            document,
            &TileRequest {
                page: *page,
                x: 0,
                y: 0,
                width,
                height,
                scale: *scale,
            },
        )
        .map_err(err)?;
    let actual = Rgb {
        width: tile.width,
        height: tile.height,
        pixels: tile
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
    };

    let stem = Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("bad file name")?;
    let name = format!("{stem}_p{page}");
    let reference = corpus_dir().join("reference").join(format!("{name}.png"));

    if std::env::var_os("AMISCARA_CORPUS_BLESS").is_some_and(|v| v == "1") {
        write_png(&reference, &actual).map_err(|e| format!("{}: {e}", reference.display()))?;
        println!("blessed {}", reference.display());
        return Ok(());
    }
    if !reference.is_file() {
        return Err(format!(
            "page {page}: reference {} is missing (AMISCARA_CORPUS_BLESS=1 writes it)",
            reference.display()
        ));
    }
    let expected = read_png(&reference).map_err(|e| format!("{}: {e}", reference.display()))?;
    match compare(&expected, &actual) {
        Ok(()) => Ok(()),
        Err(problem) => {
            let dir = repo_root().join("target/corpus-diff");
            let saved = save_diff(&dir, &name, &expected, &actual);
            Err(format!(
                "page {page}: {problem} ({})",
                match saved {
                    Ok(()) => format!("images in {}", dir.canonicalize().unwrap_or(dir).display()),
                    Err(e) => format!("images not saved: {e}"),
                }
            ))
        }
    }
}

/// Checks that `actual` matches `expected` within the tolerance.
fn compare(expected: &Rgb, actual: &Rgb) -> Result<(), String> {
    if (expected.width, expected.height) != (actual.width, actual.height) {
        return Err(format!(
            "size {}x{} px, reference {}x{} px",
            actual.width, actual.height, expected.width, expected.height
        ));
    }
    let bad = differing_pixels(expected, actual);
    let total = u64::from(actual.width) * u64::from(actual.height);
    if bad * 10_000 > total * BAD_PIXELS_PER_10000 {
        return Err(format!(
            "{bad} of {total} px differ ({:.3} %, allowed {:.3} %)",
            bad as f64 * 100.0 / total as f64,
            BAD_PIXELS_PER_10000 as f64 / 100.0
        ));
    }
    Ok(())
}

fn is_bad(a: &[u8], b: &[u8]) -> bool {
    a.iter()
        .zip(b)
        .any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE)
}

fn differing_pixels(expected: &Rgb, actual: &Rgb) -> u64 {
    let (expected, _) = expected.pixels.as_chunks::<3>();
    let (actual, _) = actual.pixels.as_chunks::<3>();
    expected
        .iter()
        .zip(actual)
        .filter(|(a, b)| is_bad(*a, *b))
        .count() as u64
}

/// Writes the rendered page and, if the sizes match, a diff image (differences red, the
/// rest the faded page) to `dir`.
fn save_diff(dir: &Path, name: &str, expected: &Rgb, actual: &Rgb) -> Result<(), Box<dyn Error>> {
    std::fs::create_dir_all(dir)?;
    write_png(&dir.join(format!("{name}.png")), actual)?;
    if (expected.width, expected.height) == (actual.width, actual.height) {
        let mut pixels = Vec::with_capacity(actual.pixels.len());
        let (want, _) = expected.pixels.as_chunks::<3>();
        let (got, _) = actual.pixels.as_chunks::<3>();
        for (a, b) in want.iter().zip(got) {
            if is_bad(a, b) {
                pixels.extend_from_slice(&[255, 0, 0]);
            } else {
                pixels.extend(b.iter().map(|v| 128 + v / 2));
            }
        }
        let diff = Rgb {
            width: actual.width,
            height: actual.height,
            pixels,
        };
        write_png(&dir.join(format!("{name}_diff.png")), &diff)?;
    }
    Ok(())
}

fn write_png(path: &Path, image: &Rgb) -> Result<(), Box<dyn Error>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        image.width,
        image.height,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder.write_header()?.write_image_data(&image.pixels)?;
    Ok(())
}

fn read_png(path: &Path) -> Result<Rgb, Box<dyn Error>> {
    let mut reader = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
    let (color, depth) = reader.output_color_type();
    if (color, depth) != (png::ColorType::Rgb, png::BitDepth::Eight) {
        return Err(format!("expected RGB with 8 bits, found {color:?} with {depth:?}").into());
    }
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut pixels)?;
    pixels.truncate(info.buffer_size());
    Ok(Rgb {
        width: info.width,
        height: info.height,
        pixels,
    })
}
