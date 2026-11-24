//! Markups with real PDFium and the store on the file system (`FsFiles`).

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use annotate_model::Hlc;
use annotate_store::FsFiles;

use super::*;
use crate::testing::{pdfium_library, text_pdf_with};

type TestResult = Result<(), Box<dyn Error>>;

/// A folder of its own, removed again when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "amiscara-annotate-core-markups-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn color(color: &str, meaning: Option<&str>) -> ColorMeaning {
    ColorMeaning {
        color: color.into(),
        meaning: meaning.map(Into::into),
        extra: Map::new(),
    }
}

/// The colors of a new library, as the app passes them.
fn defaults() -> Vec<ColorMeaning> {
    vec![
        color("#FFD60A", Some("Wichtig")),
        color("#30D158", Some("Definition")),
        color("#0A84FF", Some("Frage")),
        color("#FF453A", Some("Widerspruch")),
        color("#BF5AF2", None),
    ]
}

/// "Ein Wort hier": `Wort` are the characters 4..8.
const WORD: Selection = Selection {
    page: 0,
    start: 4,
    end: 8,
};

/// One library folder, the session and the PDF `Skript.pdf` in it.
struct Fixture {
    dir: TempDir,
    root: PathBuf,
    session: Session,
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        let dir = TempDir::new();
        let root = dir.0.join("library");
        fs::create_dir_all(&root)?;
        fs::write(
            root.join("Skript.pdf"),
            text_pdf_with(&["Ein Wort hier"], Some(&[0xa1, 0x07]), None),
        )?;
        Ok(Self {
            dir,
            root,
            session: Session::new(&pdfium_library()?)?,
        })
    }

    /// A device of its own: data folder `name`, cache folder `name-cache`.
    fn device(&self, name: &str) -> Result<Annotator, Box<dyn Error>> {
        Ok(Annotator::open(&self.dir.0.join(name))?)
    }

    fn open(
        &self,
        annotator: &Annotator,
        cache: &str,
        create: bool,
    ) -> Result<Option<LibraryMarkups>, Box<dyn Error>> {
        let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&self.root));
        Ok(annotator.open_library(files, &self.dir.0.join(cache), create, &defaults())?)
    }

    fn document(&self, path: &str) -> Result<Document, Box<dyn Error>> {
        Ok(self.session.open(&self.root.join(path), None)?)
    }

    /// The text of every own log of `device`, in one string.
    fn logs_of(&self, device: DeviceId) -> String {
        let folder = self.root.join(format!("Amiscara Annotate/log/{device}"));
        let mut text = String::new();
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            text.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
        }
        text
    }

    /// Size of every file below the companion folder.
    fn sizes(&self) -> Vec<(PathBuf, u64)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if let Ok(meta) = entry.metadata() {
                    out.push((path, meta.len()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root.join("Amiscara Annotate"), &mut out);
        out.sort();
        out
    }
}

fn library(markups: Option<LibraryMarkups>) -> Result<LibraryMarkups, Box<dyn Error>> {
    markups.ok_or_else(|| "library not opened".into())
}

#[test]
fn no_companion_folder_without_create() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    assert!(fixture.open(&device, "a-cache", false)?.is_none());
    assert!(!fixture.root.join("Amiscara Annotate").exists());
    // Once created, opening without create finds the library.
    library(fixture.open(&device, "a-cache", true)?)?;
    assert!(
        fixture
            .root
            .join("Amiscara Annotate/library.json")
            .is_file()
    );
    assert!(fixture.open(&device, "a-cache-2", false)?.is_some());
    Ok(())
}

#[test]
fn only_the_creating_device_writes_the_colors() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    assert_eq!(first.colors()?, defaults());
    assert_eq!(
        fixture
            .logs_of(a.device())
            .matches("\"t\":\"library\"")
            .count(),
        1
    );

    // Another device finds library.json and writes no colors of its own.
    let b = fixture.device("b")?;
    let mut other = defaults();
    other[0].meaning = Some("Anders".into());
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&fixture.root));
    let second = library(b.open_library(files, &fixture.dir.0.join("b-cache"), true, &other)?)?;
    assert_eq!(
        second.colors()?,
        defaults(),
        "the colors of the library count"
    );
    assert!(!fixture.logs_of(b.device()).contains("\"t\":\"library\""));
    // Reopening on the first device writes nothing either.
    library(fixture.open(&a, "a-cache", true)?)?;
    assert_eq!(
        fixture
            .logs_of(a.device())
            .matches("\"t\":\"library\"")
            .count(),
        1
    );

    // A change of the meanings reaches the other device with its next refresh.
    let mut changed = defaults();
    changed[2].meaning = Some("Prüfung".into());
    second.set_colors(&changed)?;
    assert_eq!(second.colors()?, changed);
    assert!(first.refresh()? > 0);
    assert_eq!(first.colors()?, changed);
    assert!(matches!(
        first.set_colors(&[]),
        Err(MarkupError::Invalid(_))
    ));
    Ok(())
}

#[test]
fn create_change_and_delete_a_markup() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Unknown);
    let document = fixture.document("Skript.pdf")?;
    assert!(markups.markups(&handle, &document)?.is_empty());

    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    assert!(!created.written.device_changed);
    let DocumentStatus::Document(doc) = handle.status() else {
        return Err("no document after the first markup".into());
    };
    let shown = markups.markups(&handle, &document)?;
    assert_eq!(shown, vec![created.markup.clone()]);
    let markup = &shown[0];
    assert_eq!(markup.quote, "Wort");
    assert_eq!(markup.chars, [4, 8]);
    assert_eq!(
        (markup.kind.clone(), markup.opacity),
        (StyleKind::Highlight, 0.4)
    );
    assert!(markup.own);
    assert_eq!((markup.note.clone(), markup.author.clone()), (None, None));
    // The quad covers the word as the page shows it.
    let word = document.text_rects(0, 4, 4)?[0];
    let quad = markup.quads[0];
    assert!((quad[0] - word.left).abs() < 0.02 && (quad[1] - word.top).abs() < 0.02);
    assert!((quad[6] - word.right).abs() < 0.02 && (quad[7] - word.bottom).abs() < 0.02);
    // The annotation carries no author name, the anchor follows it.
    let log = fixture.logs_of(device.device());
    assert!(!log.contains("\"name\""), "{log}");
    assert!(log.contains("\"t\":\"anchor\""));
    assert!(log.contains(&format!("\"nm\":\"{}\"", pdf_nm(markup.id))));

    markups.set_style(markup.id, StyleKind::Underline, "#FF453A")?;
    markups.set_note(markup.id, Some("Gilt **nur** hier."), &[])?;
    let changed = markups.markups(&handle, &document)?;
    assert_eq!(changed[0].kind, StyleKind::Underline);
    assert_eq!(
        (changed[0].color.as_str(), changed[0].opacity),
        ("#FF453A", 1.0)
    );
    assert_eq!(changed[0].note.as_deref(), Some("Gilt **nur** hier."));

    // A new start of the app (new store, new cache) finds everything again.
    drop(markups);
    let again = library(fixture.open(&fixture.device("a")?, "a-cache-new", false)?)?;
    let handle = again.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Document(doc));
    let reopened = again.markups(&handle, &document)?;
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0].note.as_deref(), Some("Gilt **nur** hier."));
    assert_eq!(reopened[0].kind, StyleKind::Underline);

    // An empty note removes it; deleting moves the markup to the trash.
    again.set_note(markup.id, Some("  "), &[])?;
    assert_eq!(again.markups(&handle, &document)?[0].note, None);
    again.delete(markup.id)?;
    assert!(again.markups(&handle, &document)?.is_empty());
    assert_eq!(
        again.set_style(markup.id, StyleKind::Strikeout, "#FFD60A"),
        Err(MarkupError::UnknownMarkup)
    );
    let later = library(fixture.open(&fixture.device("a")?, "a-cache-later", false)?)?;
    let handle = later.identify(&fixture.session, "Skript.pdf")?;
    assert!(later.markups(&handle, &document)?.is_empty());
    Ok(())
}

#[test]
fn an_empty_selection_writes_nothing() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let space = Selection {
        page: 0,
        start: 3,
        end: 4,
    };
    assert!(matches!(
        markups.create(&handle, &document, space, StyleKind::Highlight, "#FFD60A"),
        Err(MarkupError::Anchor(AnchorError::EmptySelection))
    ));
    assert_eq!(handle.status(), DocumentStatus::Unknown, "not registered");
    assert!(
        !fixture
            .logs_of(device.device())
            .contains("\"t\":\"document\"")
    );
    // A color that is no #RRGGBB is refused before anything is written.
    assert!(
        markups
            .create(&handle, &document, WORD, StyleKind::Highlight, "gelb")
            .is_err()
    );
    assert!(
        !fixture
            .logs_of(device.device())
            .contains("\"t\":\"annotation\"")
    );
    Ok(())
}

#[test]
fn notes_written_in_parallel_offer_the_other_version() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = first
        .create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?
        .markup
        .id;
    first.set_note(id, Some("Anfang"), &[])?;

    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let other = second.identify(&fixture.session, "Skript.pdf")?;
    second.set_note(id, Some("Vom iPad"), &[])?;
    // The first device changes the note without having read the other change.
    first.set_note(id, Some("Vom Mac"), &[])?;
    first.refresh()?;
    let shown = first.markups(&handle, &document)?;
    assert_eq!(
        shown[0].note.as_deref(),
        Some("Vom Mac"),
        "the later one counts"
    );
    let versions: Vec<Option<String>> = shown[0]
        .other_notes
        .iter()
        .map(|other| other.text.clone())
        .collect();
    assert_eq!(versions, [Some("Vom iPad".to_owned())]);
    let dropped: Vec<Hlc> = shown[0]
        .other_notes
        .iter()
        .map(|other| parse_version(&other.key()))
        .collect::<Option<_>>()
        .ok_or("version key not read back")?;
    assert_eq!(dropped[0], shown[0].other_notes[0].version);
    assert_eq!(parse_version("1-2"), None);
    assert_eq!(
        parse_version("x-0-01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e"),
        None
    );
    first.set_note(id, Some("Vom Mac"), &dropped)?;
    assert!(first.markups(&handle, &document)?[0].other_notes.is_empty());
    second.refresh()?;
    let seen = second.markups(&other, &document)?;
    assert_eq!(seen[0].note.as_deref(), Some("Vom Mac"));
    assert!(seen[0].other_notes.is_empty());
    assert!(!seen[0].own, "made on the other device");
    Ok(())
}

#[test]
fn a_new_version_shows_the_markups_by_their_quote_and_writes_nothing() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Strikeout, "#0A84FF")?;
    drop(document);

    // Another program writes the file anew, with the same PDF id and more text before.
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(&["Noch ein Wort hier"], Some(&[0xa1, 0x07]), None),
    )?;
    let before = fixture.sizes();
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(matches!(handle.status(), DocumentStatus::Document(_)));
    let document = fixture.document("Skript.pdf")?;
    let shown = markups.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].quote.as_str(), shown[0].chars), ("Wort", [9, 13]));
    assert_eq!(fixture.sizes(), before, "nothing written");
    Ok(())
}

#[test]
fn a_copy_gets_markups_once_it_is_taken_over() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#30D158")?;
    let DocumentStatus::Document(original) = handle.status() else {
        return Err("no document".into());
    };

    fs::copy(
        fixture.root.join("Skript.pdf"),
        fixture.root.join("Kopie.pdf"),
    )?;
    let copy = markups.identify(&fixture.session, "Kopie.pdf")?;
    assert_eq!(copy.status(), DocumentStatus::Copy { original });
    let copied = fixture.document("Kopie.pdf")?;
    assert!(markups.markups(&copy, &copied)?.is_empty());
    assert_eq!(
        markups.create(&copy, &copied, WORD, StyleKind::Highlight, "#30D158"),
        Err(MarkupError::NotMarkable)
    );
    markups.adopt_copy(&copy)?;
    let DocumentStatus::Document(own) = copy.status() else {
        return Err("copy not taken over".into());
    };
    assert_ne!(own, original);
    let shown = markups.markups(&copy, &copied)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].color, "#30D158");
    assert_eq!(markups.adopt_copy(&copy), Err(MarkupError::NotMarkable));
    // Both keep their markup: changing the copy leaves the original alone.
    markups.set_style(shown[0].id, StyleKind::Underline, "#30D158")?;
    assert_eq!(
        markups.markups(&handle, &document)?[0].kind,
        StyleKind::Highlight
    );
    Ok(())
}

#[test]
fn page_and_nm_of_a_new_annotation() {
    assert_eq!(selector_page("page=12"), Some(11));
    assert_eq!(selector_page("page=0"), None);
    assert_eq!(selector_page("seite=1"), None);
    let id: ObjectId = "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f"
        .parse()
        .expect("id");
    assert_eq!(pdf_nm(id), "aa-01937c1e7a2b");
}

#[test]
fn unknown_fields_of_colors_and_notes_stay() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    // A newer version gave blue an icon.
    let mut newer = defaults();
    newer[2].extra.insert("aa:icon".into(), Value::from("?"));
    markups.set_colors(&newer)?;
    // This version knows no icons and changes the meaning of yellow.
    let mut changed = defaults();
    changed[0].meaning = Some("Sehr wichtig".into());
    markups.set_colors(&changed)?;
    let stored = markups.colors()?;
    assert_eq!(stored[0].meaning.as_deref(), Some("Sehr wichtig"));
    assert_eq!(stored[2].extra.get("aa:icon"), Some(&Value::from("?")));

    // A note beside a body of another program: only the note changes.
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = markups
        .create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?
        .markup
        .id;
    let (_, doc) = markups.annotation(id)?;
    let mut data = Map::new();
    data.insert(
        "body".into(),
        serde_json::json!([
            {"type": "SpecificResource", "purpose": "tagging", "aa:other": 1},
            {"type": "TextualBody", "format": "text/markdown", "value": "alt", "aa:lang": "de"}
        ]),
    );
    markups.patch(id, doc, data, None)?;
    markups.set_note(id, Some("neu"), &[])?;
    let (annotation, _) = markups.annotation(id)?;
    let bodies = annotation.body.ok_or("no body")?;
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0].extra.get("aa:other"), Some(&Value::from(1)));
    assert_eq!(bodies[1].value.as_deref(), Some("neu"));
    assert_eq!(bodies[1].extra.get("aa:lang"), Some(&Value::from("de")));
    // Removing the note keeps the other body.
    markups.set_note(id, None, &[])?;
    let (annotation, _) = markups.annotation(id)?;
    assert_eq!(annotation.body.map(|bodies| bodies.len()), Some(1));
    assert_eq!(markups.markups(&handle, &document)?[0].note, None);
    Ok(())
}
