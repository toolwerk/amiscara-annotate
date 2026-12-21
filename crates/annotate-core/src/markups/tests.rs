//! Markups with real PDFium and the store on the file system (`FsFiles`).

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use annotate_engine::TileRequest;
use annotate_model::{AnchorSource, Hlc};
use annotate_store::{FileState, FsFiles};

use super::*;
use crate::testing::{pdfium_library, text_pdf, text_pdf_info, text_pdf_turned, text_pdf_with};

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
fn a_new_device_waits_for_library_json_and_marks_anyway() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    first.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    drop(first);
    // On the new device the logs and entries have come, `library.json` has not.
    let library_json = fixture.root.join("Amiscara Annotate/library.json");
    let kept = fs::read(&library_json)?;
    fs::remove_file(&library_json)?;

    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let handle = second.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(second.markups(&handle, &document)?.len(), 1);
    assert!(!library_json.exists());
    // Marking opens with `create` and still creates no id.
    drop(second);
    let second = library(fixture.open(&b, "b-cache", true)?)?;
    let handle = second.identify(&fixture.session, "Skript.pdf")?;
    second.create(
        &handle,
        &document,
        Selection {
            page: 0,
            start: 0,
            end: 3,
        },
        StyleKind::Underline,
        "#30D158",
    )?;
    assert_eq!(second.markups(&handle, &document)?.len(), 2);
    assert!(!library_json.exists());
    assert!(!fixture.logs_of(b.device()).contains("\"t\":\"library\""));
    // The settings wait for the id; the colors are the defaults meanwhile.
    assert_eq!(second.colors()?, defaults());
    assert!(matches!(
        second.set_colors(&defaults()),
        Err(MarkupError::NoLibraryId)
    ));
    assert!(matches!(
        second.remove_device(a.device()),
        Err(MarkupError::NoLibraryId)
    ));

    // While the folder is away (#238) no new library comes up at the old place.
    let away = fixture.dir.0.join("weg");
    fs::rename(&fixture.root, &away)?;
    assert!(
        second
            .create_library()
            .is_err_and(|err| err.is_unreachable())
    );
    assert!(!fixture.root.exists());
    fs::rename(&away, &fixture.root)?;

    // The way out: the user creates a new id, the device writes the default colors once,
    // under that id.
    assert!(second.create_library()?);
    assert!(library_json.is_file());
    assert_ne!(fs::read(&library_json)?, kept);
    let created = read_library_id(&FsFiles::new(&fixture.root))?.ok_or("no id")?;
    let settings: Vec<String> = fixture
        .logs_of(b.device())
        .lines()
        .filter(|line| line.contains("\"t\":\"library\""))
        .map(str::to_owned)
        .collect();
    assert_eq!(settings.len(), 1, "{settings:?}");
    assert!(
        settings[0].contains(&format!("urn:uuid:{created}")),
        "{settings:?}"
    );
    assert!(settings[0].contains("\"op\":\"put\""), "{settings:?}");
    assert_eq!(second.colors()?, defaults());
    // The open store follows the new id at once, also for the view "Sync".
    second.remove_device(a.device())?;
    assert!(!second.create_library()?);
    // An evicted or read-only `library.json` is there: nothing to create, no error.
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&fixture.root));
    fs::write(
        &library_json,
        "{\"v\":2,\"id\":\"01937b00-0000-7000-8000-00000000000a\"}\n",
    )?;
    let newer =
        library(b.open_library(files, &fixture.dir.0.join("b-cache-2"), false, &defaults())?)?;
    assert!(!newer.create_library()?);
    let mut changed = defaults();
    changed[2].meaning = Some("Prüfung".into());
    second.set_colors(&changed)?;
    assert_eq!(second.colors()?, changed);
    Ok(())
}

#[test]
fn a_folder_only_this_device_writes_in_gets_its_id_again_at_once() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    library(fixture.open(&a, "a-cache", true)?)?;
    let library_json = fixture.root.join("Amiscara Annotate/library.json");
    fs::remove_file(&library_json)?;
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&fixture.root));
    let alone = library(a.open_library_alone(
        files,
        &fixture.dir.0.join("a-cache"),
        false,
        &defaults(),
    )?)?;
    assert!(library_json.is_file());
    assert_eq!(alone.colors()?, defaults());
    alone.set_colors(&defaults())?;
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
    assert!(first.refresh()?.changed > 0);
    assert_eq!(first.colors()?, changed);
    assert!(matches!(
        first.set_colors(&[]),
        Err(MarkupError::Invalid(_))
    ));
    Ok(())
}

#[test]
fn the_colors_follow_the_library_json_the_sync_service_kept() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    assert_eq!(first.colors()?, defaults());

    // Another device created the library on its own before the two synced.
    let elsewhere = fixture.dir.0.join("elsewhere");
    fs::create_dir_all(&elsewhere)?;
    let b = fixture.device("b")?;
    let mut other = defaults();
    other[0].meaning = Some("Anders".into());
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&elsewhere));
    let second = library(b.open_library(files, &fixture.dir.0.join("b-cache"), true, &other)?)?;
    drop(second);
    let foreign = read_library_id(&FsFiles::new(&elsewhere))?.ok_or("no id")?;

    // The sync service keeps the library.json of the other device, the own one becomes a
    // conflict copy, and the logs of the other device arrive.
    let companion = fixture.root.join("Amiscara Annotate");
    fs::rename(
        companion.join("library.json"),
        companion.join("library (Konflikt).json"),
    )?;
    fs::copy(
        elsewhere.join("Amiscara Annotate/library.json"),
        companion.join("library.json"),
    )?;
    let log = format!("log/{}", b.device());
    fs::create_dir_all(companion.join(&log))?;
    for entry in fs::read_dir(elsewhere.join("Amiscara Annotate").join(&log))? {
        let entry = entry?;
        fs::copy(entry.path(), companion.join(&log).join(entry.file_name()))?;
    }
    first.refresh()?;

    // The running app follows the kept library.json at once, for reading and writing.
    assert_eq!(first.colors()?, other);
    let mut changed = other.clone();
    changed[2].meaning = Some("Prüfung".into());
    first.set_colors(&changed)?;
    assert_eq!(first.colors()?, changed);
    let settings: Vec<String> = fixture
        .logs_of(a.device())
        .lines()
        .filter(|line| line.contains("\"t\":\"library\""))
        .map(str::to_owned)
        .collect();
    assert_eq!(settings.len(), 2, "{settings:?}");
    assert!(
        settings[1].contains(&format!("urn:uuid:{foreign}")),
        "{settings:?}"
    );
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

/// The author name of the settings is on every kind of annotation made after it is set, older
/// ones stay without (#50).
#[test]
fn new_annotations_carry_the_author_of_the_settings() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let before = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    assert_eq!(before.markup.author, None);

    // Set by another store of the same folder, as the app does it.
    let settings = crate::SettingsStore::open(&fixture.dir.0.join("a"));
    settings.set_author(Some("Frank"))?;
    let after = markups.create(&handle, &document, WORD, StyleKind::Underline, "#FFD60A")?;
    let note = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 50.0, y: 60.0 },
        "#FFD60A",
        Some("Hinweis"),
        None,
    )?;
    let ink = markups.create_ink(
        &handle,
        &document,
        0,
        InkTool::Pen,
        "#1C1C1E",
        &[stroke(100.0, 80.0, 5, 0.0)],
    )?;
    let bookmark = markups.create_bookmark(&handle, 0, "Formelsammlung")?;
    let name = Some("Frank".to_owned());
    assert_eq!(after.markup.author, name);
    assert_eq!(bookmark.bookmark.author, name);
    let stored: Vec<_> = markups
        .bookmarks(&handle)?
        .into_iter()
        .map(|bookmark| bookmark.author)
        .collect();
    assert_eq!(stored, vec![name.clone()]);
    let shown = markups.markups(&handle, &document)?;
    for markup in &shown {
        let expected = if markup.id == before.markup.id {
            None
        } else {
            name.clone()
        };
        assert_eq!(markup.author, expected);
        assert!(markup.own);
    }
    assert_eq!(shown.len(), 4);
    assert!(
        shown
            .iter()
            .any(|markup| markup.id == note.markup.id && markup.note.is_some())
    );
    assert!(shown.iter().any(|markup| markup.id == ink.markup.id));

    // The export and the PDF name the author too, and none for the one made before.
    let export = markups.export_document(&handle, &document, "Skript.pdf", "2026-12-21")?;
    let mut authors: Vec<_> = export
        .annotations
        .iter()
        .map(|entry| entry.author.as_str())
        .collect();
    authors.sort_unstable();
    assert_eq!(authors, vec!["", "Frank", "Frank"], "ink has no text");
    let copy = fixture.dir.0.join("Kopie.pdf");
    markups.embed_copy(
        &handle,
        &document,
        &fixture.root.join("Skript.pdf"),
        &copy,
        false,
    )?;
    let mut authors: Vec<_> = embedded_annotations(&fixture, &copy)?
        .into_values()
        .map(|annotation| annotation.author.unwrap_or_default())
        .collect();
    authors.sort_unstable();
    assert_eq!(authors, vec!["", "Frank", "Frank", "Frank"]);

    // Without a name again, the next one has none and the others keep theirs.
    settings.set_author(None)?;
    let last = markups.create(&handle, &document, WORD, StyleKind::Strikeout, "#FFD60A")?;
    assert_eq!(last.markup.author, None);
    let kept = markups
        .markups(&handle, &document)?
        .into_iter()
        .filter(|markup| markup.author == name)
        .count();
    assert_eq!(kept, 3);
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
    assert_eq!(pdf_nm(id), "aa-01937c1e7a2b7c3d9e8f0a1b2c3d4e5f");
}

#[test]
fn pdf_nm_is_unique_within_a_millisecond() {
    use std::collections::HashSet;

    // Two ids of the same millisecond: the old rule gave both `aa-01937c1e7a2b`.
    let fixed: Vec<ObjectId> = [
        "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f",
        "urn:uuid:01937c1e-7a2b-7000-8000-000000000001",
    ]
    .iter()
    .map(|id| id.parse().expect("id"))
    .collect();
    let ids: Vec<ObjectId> = fixed
        .into_iter()
        .chain((0..10_000).map(|_| new_id()))
        .collect();
    let names: HashSet<String> = ids.iter().map(|id| pdf_nm(*id)).collect();
    assert_eq!(names.len(), ids.len());
    // The generated ids share milliseconds too, so the test meets the case it is about.
    let times: HashSet<String> = ids
        .iter()
        .skip(2)
        .map(|id| id.as_uuid().simple().to_string()[..12].to_owned())
        .collect();
    assert!(times.len() < ids.len() - 2, "no two ids in one millisecond");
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
    let (_, doc, _) = markups.annotation(id)?;
    let mut data = Map::new();
    data.insert(
        "body".into(),
        serde_json::json!([
            {"type": "SpecificResource", "purpose": "tagging", "aa:other": 1},
            {"type": "TextualBody", "format": "text/markdown", "value": "alt", "aa:lang": "de"}
        ]),
    );
    markups.patch(id, doc, data, None, None)?;
    markups.set_note(id, Some("neu"), &[])?;
    let (annotation, _, _) = markups.annotation(id)?;
    let bodies = annotation.body.ok_or("no body")?;
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0].extra.get("aa:other"), Some(&Value::from(1)));
    assert_eq!(bodies[1].value.as_deref(), Some("neu"));
    assert_eq!(bodies[1].extra.get("aa:lang"), Some(&Value::from("de")));
    // Removing the note keeps the other body.
    markups.set_note(id, None, &[])?;
    let (annotation, _, _) = markups.annotation(id)?;
    assert_eq!(annotation.body.map(|bodies| bodies.len()), Some(1));
    assert_eq!(markups.markups(&handle, &document)?[0].note, None);
    Ok(())
}

const RECT: ShapeGeometry = ShapeGeometry::Rect {
    left: 100.0,
    top: 120.0,
    right: 172.0,
    bottom: 168.0,
};

/// The test page is 600 points wide and 200 high.
const LINE: ShapeGeometry = ShapeGeometry::Line {
    x1: 72.0,
    y1: 185.0,
    x2: 144.0,
    y2: 185.0,
};

#[test]
fn notes_text_boxes_and_shapes_are_created_changed_and_deleted() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let point = ShapeGeometry::Point { x: 50.0, y: 60.0 };
    let note = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        point,
        "#FFD60A",
        Some("Hier **nachrechnen**."),
        None,
    )?;
    let box_geometry = ShapeGeometry::Rect {
        left: 72.0,
        top: 140.0,
        right: 252.0,
        bottom: 176.0,
    };
    let textbox = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Textbox,
        box_geometry,
        "#0A84FF",
        Some("Klausur"),
        None,
    )?;
    let mut shapes = Vec::new();
    for (kind, geometry) in [
        (StyleKind::Rect, RECT),
        (StyleKind::Ellipse, RECT),
        (StyleKind::Line, LINE),
        (StyleKind::Arrow, LINE),
    ] {
        shapes.push(
            markups.create_shape(&handle, &document, 0, kind, geometry, "#FF453A", None, None)?,
        );
    }
    assert!(matches!(handle.status(), DocumentStatus::Document(_)));
    let log = fixture.logs_of(device.device());
    assert!(!log.contains("\"t\":\"anchor\""), "no anchor for shapes");
    assert!(log.contains(r#""format":"text/plain","purpose":"commenting","value":"Klausur""#));
    assert!(log.contains(r##""kind":"rect","color":"#FF453A","opacity":1.0,"width":2.0"##));
    assert!(log.contains(r##""kind":"textbox","color":"#0A84FF","opacity":1.0,"fontSize":12.0"##));

    let shown = markups.markups(&handle, &document)?;
    assert_eq!(shown.len(), 6);
    // Ordered by the upper edge: note, rectangle and ellipse, text box, line and arrow.
    let kinds: Vec<StyleKind> = shown.iter().map(|markup| markup.kind.clone()).collect();
    assert_eq!(
        kinds,
        [
            StyleKind::Note,
            StyleKind::Rect,
            StyleKind::Ellipse,
            StyleKind::Textbox,
            StyleKind::Line,
            StyleKind::Arrow
        ]
    );
    assert_eq!(shown[0], note.markup);
    assert_eq!(shown[0].note.as_deref(), Some("Hier **nachrechnen**."));
    assert_eq!(shown[3], textbox.markup);
    assert_eq!(shown[3].font_size, Some(12.0));
    assert_eq!((shown[1].line_width, shown[1].opacity), (Some(2.0), 1.0));
    assert!(shown[1].quads.is_empty() && shown[1].quote.is_empty());
    assert_eq!(shown[1].geometry, Some(RECT));
    assert_eq!(shown[4].geometry, Some(LINE));

    // Move, resize, change kind, color and text.
    let rect = shapes[0].markup.id;
    let moved = ShapeGeometry::Rect {
        left: 110.0,
        top: 130.0,
        right: 200.0,
        bottom: 190.0,
    };
    markups.set_geometry(rect, &document, moved)?;
    markups.set_style(rect, StyleKind::Ellipse, "#30D158")?;
    let arrow = shapes[3].markup.id;
    markups.set_style(arrow, StyleKind::Line, "#30D158")?;
    let grown = ShapeGeometry::Rect {
        left: 72.0,
        top: 140.0,
        right: 252.0,
        bottom: 190.0,
    };
    markups.set_text(
        textbox.markup.id,
        &document,
        "Klausur: Kapitel 3",
        Some(grown),
    )?;
    markups.set_note(note.markup.id, Some("Nachrechnen"), &[])?;

    // A new start of the app finds everything again.
    drop(markups);
    let again = library(fixture.open(&fixture.device("a")?, "a-cache-new", false)?)?;
    let handle = again.identify(&fixture.session, "Skript.pdf")?;
    let reopened = again.markups(&handle, &document)?;
    let find = |id: ObjectId| {
        reopened
            .iter()
            .find(|markup| markup.id == id)
            .cloned()
            .ok_or("markup missing")
    };
    let rect_after = find(rect)?;
    assert_eq!(rect_after.geometry, Some(moved));
    assert_eq!(
        (
            rect_after.kind,
            rect_after.color.as_str(),
            rect_after.line_width
        ),
        (StyleKind::Ellipse, "#30D158", Some(2.0))
    );
    assert_eq!(find(arrow)?.kind, StyleKind::Line);
    let text_after = find(textbox.markup.id)?;
    assert_eq!(text_after.note.as_deref(), Some("Klausur: Kapitel 3"));
    assert_eq!(text_after.geometry, Some(grown));
    assert_eq!(find(note.markup.id)?.note.as_deref(), Some("Nachrechnen"));
    let (annotation, _, _) = again.annotation(textbox.markup.id)?;
    let format = annotation.body.ok_or("no body")?[0].format.clone();
    assert_eq!(format.as_deref(), Some("text/plain"));

    // Delete: gone, also after the next start.
    again.delete(rect)?;
    again.delete(note.markup.id)?;
    assert_eq!(again.markups(&handle, &document)?.len(), 4);
    assert_eq!(
        again.set_geometry(rect, &document, moved),
        Err(MarkupError::UnknownMarkup)
    );
    let later = library(fixture.open(&fixture.device("a")?, "a-cache-later", false)?)?;
    let handle = later.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(later.markups(&handle, &document)?.len(), 4);
    Ok(())
}

#[test]
fn wrong_kinds_geometries_and_empty_texts_are_refused() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let invalid =
        |result: Result<Created, MarkupError>| matches!(result, Err(MarkupError::Invalid(_)));
    let point = ShapeGeometry::Point { x: 10.0, y: 10.0 };
    assert!(invalid(markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        point,
        "#FFD60A",
        None,
        None
    )));
    assert!(invalid(markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Textbox,
        RECT,
        "#FFD60A",
        Some(" \n"),
        None
    )));
    assert!(invalid(markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Rect,
        LINE,
        "#FFD60A",
        None,
        None
    )));
    assert!(invalid(markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Highlight,
        RECT,
        "#FFD60A",
        None,
        None
    )));
    assert!(invalid(markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Ink,
        RECT,
        "#FFD60A",
        None,
        None
    )));
    assert!(invalid(markups.create_shape(
        &handle,
        &document,
        7,
        StyleKind::Rect,
        RECT,
        "#FFD60A",
        None,
        None
    )));
    assert_eq!(handle.status(), DocumentStatus::Unknown, "nothing written");

    let rect = markups
        .create_shape(
            &handle,
            &document,
            0,
            StyleKind::Rect,
            RECT,
            "#FF453A",
            None,
            None,
        )?
        .markup
        .id;
    // A rectangle stays a rectangle or ellipse, a markup on text stays on text.
    assert!(matches!(
        markups.set_style(rect, StyleKind::Line, "#FF453A"),
        Err(MarkupError::Invalid(_))
    ));
    let word = markups
        .create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?
        .markup
        .id;
    assert!(matches!(
        markups.set_style(word, StyleKind::Rect, "#FFD60A"),
        Err(MarkupError::Invalid(_))
    ));
    markups.set_style(word, StyleKind::Strikeout, "#FFD60A")?;
    assert!(matches!(
        markups.set_geometry(rect, &document, LINE),
        Err(MarkupError::Invalid(_))
    ));
    assert!(matches!(
        markups.set_geometry(word, &document, RECT),
        Err(MarkupError::Invalid(_))
    ));
    assert!(matches!(
        markups.set_text(rect, &document, "Text", None),
        Err(MarkupError::Invalid(_))
    ));
    // A shape off the page is kept on it.
    let size = document.page_size(0)?;
    markups.set_geometry(
        rect,
        &document,
        ShapeGeometry::Rect {
            left: -50.0,
            top: -50.0,
            right: size.width + 50.0,
            bottom: 20.0,
        },
    )?;
    let shown = markups.markups(&handle, &document)?;
    let placed = shown
        .iter()
        .find(|markup| markup.id == rect)
        .and_then(|markup| markup.geometry)
        .ok_or("rect missing")?;
    let ShapeGeometry::Rect {
        left, top, right, ..
    } = placed
    else {
        return Err("no rect".into());
    };
    assert_eq!((left, top), (0.0, 0.0));
    assert!((right - size.width).abs() < 0.01);
    Ok(())
}

#[test]
fn moving_and_recoloring_on_two_devices_keeps_both() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = first
        .create_shape(
            &handle,
            &document,
            0,
            StyleKind::Rect,
            RECT,
            "#FF453A",
            None,
            None,
        )?
        .markup
        .id;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let other = second.identify(&fixture.session, "Skript.pdf")?;
    let moved = ShapeGeometry::Rect {
        left: 20.0,
        top: 30.0,
        right: 92.0,
        bottom: 78.0,
    };
    // Neither device has read the change of the other.
    second.set_geometry(id, &document, moved)?;
    first.set_style(id, StyleKind::Ellipse, "#0A84FF")?;
    first.refresh()?;
    second.refresh()?;
    for (markups, handle) in [(&first, &handle), (&second, &other)] {
        let shown = markups.markups(handle, &document)?;
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].geometry, Some(moved));
        assert_eq!(
            (shown[0].kind.clone(), shown[0].color.as_str()),
            (StyleKind::Ellipse, "#0A84FF")
        );
    }
    Ok(())
}

#[test]
fn a_shape_on_a_turned_page_sits_where_it_was_drawn() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Gedreht.pdf"),
        text_pdf_turned(&["Ein Wort hier"], Some(&[0xb2, 0x08]), None, 90),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Gedreht.pdf")?;
    let document = fixture.document("Gedreht.pdf")?;
    // Turned by 90 degrees the page of 600 x 200 points shows 200 wide and 600 high.
    let size = document.page_size(0)?;
    assert_eq!((size.width, size.height), (200.0, 600.0));
    let drawn = ShapeGeometry::Rect {
        left: 20.0,
        top: 30.0,
        right: 92.0,
        bottom: 78.0,
    };
    let created = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Rect,
        drawn,
        "#FF453A",
        None,
        None,
    )?;
    assert_eq!(created.markup.geometry, Some(drawn));
    // In PDF space without the turn: x from the displayed y, y from the displayed x.
    assert!(
        fixture
            .logs_of(device.device())
            .contains(r#""aa:geometry":{"rect":[30.0,20.0,78.0,92.0]}"#),
        "{}",
        fixture.logs_of(device.device())
    );
    drop(markups);
    let again = library(fixture.open(&fixture.device("a")?, "a-cache-new", false)?)?;
    let handle = again.identify(&fixture.session, "Gedreht.pdf")?;
    let shown = again.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].geometry, Some(drawn));
    Ok(())
}

#[test]
fn a_kind_of_a_newer_version_on_text_can_become_a_known_one() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = markups
        .create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?
        .markup
        .id;
    let (_, doc, _) = markups.annotation(id)?;
    let mut data = Map::new();
    data.insert(
        "aa:style".into(),
        serde_json::json!({"kind": "glow", "color": "#FFD60A"}),
    );
    markups.patch(id, doc, data, None, None)?;
    markups.set_style(id, StyleKind::Underline, "#FFD60A")?;
    assert_eq!(
        markups.markups(&handle, &document)?[0].kind,
        StyleKind::Underline
    );
    assert!(matches!(
        markups.set_style(id, StyleKind::Rect, "#FFD60A"),
        Err(MarkupError::Invalid(_))
    ));
    Ok(())
}

/// A stroke from `(x, y)` to the right, `count` points 2 points apart, 8 ms each.
fn stroke(x: f32, y: f32, count: usize, start_ms: f64) -> InkStroke {
    let points = (0..count)
        .map(|index| {
            #[allow(clippy::cast_precision_loss, reason = "few points")]
            let step = index as f32;
            InkPoint {
                x: x + 2.0 * step,
                y: y + 0.5 * step,
                pressure: 0.25 + 0.05 * step,
                time_ms: start_ms + 8.0 * f64::from(step),
                azimuth: 0.4,
                altitude: 1.1,
            }
        })
        .collect();
    InkStroke {
        points,
        width: 3.0,
        height: 3.0,
    }
}

#[test]
fn ink_is_created_moved_restyled_and_deleted() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let pen = markups.create_ink(
        &handle,
        &document,
        0,
        InkTool::Pen,
        "#1C1C1E",
        &[stroke(100.0, 80.0, 5, 0.0)],
    )?;
    let marker = markups.create_ink(
        &handle,
        &document,
        0,
        InkTool::Marker,
        "#FFD60A",
        &[stroke(50.0, 20.0, 3, 0.0), stroke(60.0, 30.0, 2, 300.0)],
    )?;
    let fountain = markups.create_ink(
        &handle,
        &document,
        0,
        InkTool::Fountain,
        "#0A84FF",
        &[stroke(300.0, 150.0, 4, 0.0)],
    )?;
    assert!(matches!(handle.status(), DocumentStatus::Document(_)));
    let log = fixture.logs_of(device.device());
    assert!(!log.contains("\"t\":\"anchor\""), "no anchor for ink");
    assert!(
        log.contains(r##""aa:style":{"kind":"ink","color":"#1C1C1E","opacity":1.0,"tool":"pen"}"##)
    );
    assert!(log.contains(r##""kind":"ink","color":"#FFD60A","opacity":0.4,"tool":"marker""##));
    // The pen without a tilt, starting at (100, 80) of the page 200 high: y = 120 in PDF.
    assert!(
        log.contains(r#""aa:ink":{"strokes":[{"points":[10000,12000,250,0,200,-50,50,8,"#),
        "{log}"
    );
    let shown = markups.markups(&handle, &document)?;
    assert_eq!(shown.len(), 3);
    // Ordered by the upper edge: marker, pen, fountain pen.
    assert_eq!(shown[0], marker.markup);
    assert_eq!(shown[1], pen.markup);
    assert_eq!(shown[2], fountain.markup);
    assert_eq!(shown[0].tool, Some(InkTool::Marker));
    assert!(shown.iter().all(|m| !m.from_pdf));
    assert!((shown[0].opacity - MARKER_OPACITY).abs() < f64::EPSILON);
    let strokes = shown[1].ink.as_ref().ok_or("no strokes")?;
    assert_eq!(strokes.len(), 1);
    assert_eq!(strokes[0].points.len(), 5);
    let last = strokes[0].points[4];
    assert_eq!((last.x, last.y, last.time_ms), (108.0, 82.0, 32.0));
    assert!((last.pressure - 0.45).abs() < 0.001);
    // The pen stores no tilt: upright. The fountain pen keeps it.
    assert_eq!(
        (last.azimuth, last.altitude),
        (0.0, std::f32::consts::FRAC_PI_2)
    );
    let tilted = shown[2].ink.as_ref().ok_or("no strokes")?[0].points[0];
    assert!((tilted.azimuth - 0.4).abs() < 0.001 && (tilted.altitude - 1.1).abs() < 0.001);
    assert_eq!(shown[0].ink.as_ref().map(Vec::len), Some(2));

    // Move (beyond the page: shortened), recolor, change the pencil, add a note.
    markups.move_ink(pen.markup.id, &document, 1000.0, -10.0)?;
    markups.set_style(pen.markup.id, StyleKind::Ink, "#FF453A")?;
    markups.set_ink_tool(fountain.markup.id, InkTool::Marker)?;
    markups.set_note(marker.markup.id, Some("Merken"), &[])?;
    let log = fixture.logs_of(device.device());
    let moved_line = log
        .lines()
        .find(|line| line.contains(r#""op":"patch""#) && line.contains("aa:ink"))
        .ok_or("no move")?;
    assert!(
        !moved_line.contains("aa:style"),
        "a move patches only aa:ink"
    );

    drop(markups);
    let again = library(fixture.open(&fixture.device("a")?, "a-cache-new", false)?)?;
    let handle = again.identify(&fixture.session, "Skript.pdf")?;
    let reopened = again.markups(&handle, &document)?;
    let find = |id: ObjectId| {
        reopened
            .iter()
            .find(|markup| markup.id == id)
            .cloned()
            .ok_or("markup missing")
    };
    let pen_after = find(pen.markup.id)?;
    let points = &pen_after.ink.as_ref().ok_or("no strokes")?[0].points;
    // Right edge at 600: the last point moved from 108 to 600, the first by the same.
    assert_eq!((points[0].x, points[4].x), (592.0, 600.0));
    assert_eq!((points[0].y, points[4].y), (70.0, 72.0));
    assert!((points[4].pressure - 0.45).abs() < 0.001 && points[4].time_ms == 32.0);
    assert_eq!(
        (pen_after.color.as_str(), pen_after.tool.clone()),
        ("#FF453A", Some(InkTool::Pen))
    );
    let fountain_after = find(fountain.markup.id)?;
    assert_eq!(fountain_after.tool, Some(InkTool::Marker));
    assert!((fountain_after.opacity - MARKER_OPACITY).abs() < f64::EPSILON);
    assert_eq!(find(marker.markup.id)?.note.as_deref(), Some("Merken"));

    // Ink is no shape, and a shape no ink.
    assert!(matches!(
        again.set_geometry(pen.markup.id, &document, RECT),
        Err(MarkupError::Invalid(_))
    ));
    assert!(matches!(
        again.set_style(pen.markup.id, StyleKind::Rect, "#FF453A"),
        Err(MarkupError::Invalid(_))
    ));
    let rect = again
        .create_shape(
            &handle,
            &document,
            0,
            StyleKind::Rect,
            RECT,
            "#FF453A",
            None,
            None,
        )?
        .markup
        .id;
    assert!(matches!(
        again.move_ink(rect, &document, 1.0, 1.0),
        Err(MarkupError::Invalid(_))
    ));
    assert!(matches!(
        again.set_ink_tool(rect, InkTool::Pen),
        Err(MarkupError::Invalid(_))
    ));

    again.delete(pen.markup.id)?;
    assert_eq!(again.markups(&handle, &document)?.len(), 3);
    assert_eq!(
        again.move_ink(pen.markup.id, &document, 1.0, 1.0),
        Err(MarkupError::UnknownMarkup)
    );
    Ok(())
}

#[test]
fn empty_and_too_long_ink_is_refused() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let invalid =
        |result: Result<Created, MarkupError>| matches!(result, Err(MarkupError::Invalid(_)));
    let ink = |page: u32, strokes: &[InkStroke]| {
        markups.create_ink(&handle, &document, page, InkTool::Pen, "#1C1C1E", strokes)
    };
    assert!(invalid(ink(0, &[])));
    assert!(invalid(ink(0, &[stroke(10.0, 10.0, 0, 0.0)])));
    assert!(invalid(ink(
        0,
        &[stroke(10.0, 10.0, annotate_model::MAX_INK_POINTS + 1, 0.0)]
    )));
    assert!(invalid(ink(7, &[stroke(10.0, 10.0, 3, 0.0)])));
    assert!(
        !fixture
            .logs_of(device.device())
            .contains("\"t\":\"annotation\""),
        "no annotation written"
    );
    assert!(matches!(handle.status(), DocumentStatus::Unknown));
    Ok(())
}

#[test]
fn moving_and_recoloring_ink_on_two_devices_keeps_both() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = first
        .create_ink(
            &handle,
            &document,
            0,
            InkTool::Pen,
            "#1C1C1E",
            &[stroke(100.0, 80.0, 3, 0.0)],
        )?
        .markup
        .id;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let other = second.identify(&fixture.session, "Skript.pdf")?;
    second.move_ink(id, &document, 10.0, 20.0)?;
    first.set_style(id, StyleKind::Ink, "#0A84FF")?;
    first.refresh()?;
    second.refresh()?;
    for (markups, handle) in [(&first, &handle), (&second, &other)] {
        let shown = markups.markups(handle, &document)?;
        assert_eq!(shown.len(), 1);
        let start = shown[0].ink.as_ref().ok_or("no strokes")?[0].points[0];
        assert_eq!((start.x, start.y), (110.0, 100.0));
        assert_eq!(shown[0].color, "#0A84FF");
    }
    Ok(())
}

#[test]
fn ink_on_a_turned_page_sits_where_it_was_drawn() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Gedreht.pdf"),
        text_pdf_turned(&["Ein Wort hier"], Some(&[0xb2, 0x09]), None, 90),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Gedreht.pdf")?;
    let document = fixture.document("Gedreht.pdf")?;
    let drawn = stroke(20.0, 30.0, 3, 0.0);
    let created = markups.create_ink(
        &handle,
        &document,
        0,
        InkTool::Fountain,
        "#0A84FF",
        &[drawn],
    )?;
    // In PDF space without the turn: x from the displayed y, y from the displayed x; the
    // azimuth of 0.4 on screen is 1.171 rad from the x axis of the page.
    assert!(
        fixture
            .logs_of(device.device())
            .contains(r#""points":[3000,2000,250,0,50,200,50,8,50,200,50,8],"width":3.0,"tilt":[1171,1100,0,0,0,0]"#),
        "{}",
        fixture.logs_of(device.device())
    );
    drop(markups);
    let again = library(fixture.open(&fixture.device("a")?, "a-cache-new", false)?)?;
    let handle = again.identify(&fixture.session, "Gedreht.pdf")?;
    let shown = again.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0], created.markup);
    let start = shown[0].ink.as_ref().ok_or("no strokes")?[0].points[0];
    assert_eq!((start.x, start.y), (20.0, 30.0));
    assert!((start.azimuth - 0.4).abs() < 0.001);
    Ok(())
}

/// Applies `step`, which must be written, and returns its counterpart.
fn undo(markups: &LibraryMarkups, step: Option<UndoStep>) -> Result<UndoStep, Box<dyn Error>> {
    match markups.apply(&step.ok_or("no undo step")?)? {
        Applied::Done(written) => Ok(written.undo.ok_or("no redo step")?),
        Applied::Outdated { .. } => Err("outdated".into()),
    }
}

#[test]
fn every_step_goes_back_and_forth() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let shown = |markups: &LibraryMarkups| markups.markups(&handle, &document);

    // Creating: undo moves it to the trash, redo takes it back.
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let id = created.markup.id;
    assert_eq!(
        created.written.undo.as_ref().map(UndoStep::ids),
        Some(vec![id])
    );
    let redo = undo(&markups, created.written.undo)?;
    assert!(shown(&markups)?.is_empty());
    let again = undo(&markups, Some(redo))?;
    assert_eq!(shown(&markups)?.len(), 1);
    // Undoing the redo deletes it once more, and its counterpart brings it back.
    let restore = undo(&markups, Some(again))?;
    assert!(shown(&markups)?.is_empty());
    undo(&markups, Some(restore))?;

    // Kind and color.
    let styled = markups.set_style(id, StyleKind::Underline, "#FF453A")?;
    let redo = undo(&markups, styled.undo)?;
    let back = &shown(&markups)?[0];
    assert_eq!(
        (back.kind.clone(), back.color.as_str(), back.opacity),
        (StyleKind::Highlight, "#FFD60A", 0.4)
    );
    undo(&markups, Some(redo))?;
    let forth = &shown(&markups)?[0];
    assert_eq!(
        (forth.kind.clone(), forth.color.as_str()),
        (StyleKind::Underline, "#FF453A")
    );

    // Deleting: undo takes it back from the trash.
    let deleted = markups.delete(id)?;
    assert!(shown(&markups)?.is_empty());
    let redo = undo(&markups, deleted.undo)?;
    assert_eq!(shown(&markups)?.len(), 1);
    undo(&markups, Some(redo))?;
    assert!(shown(&markups)?.is_empty());

    // The text of a note is no step of its own.
    let shape = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Rect,
        RECT,
        "#0A84FF",
        None,
        Some(4.0),
    )?;
    let rect = shape.markup.id;
    assert_eq!(shape.markup.line_width, Some(4.0));
    assert_eq!(markups.set_note(rect, Some("Warum?"), &[])?.undo, None);

    // Moving, the line width.
    let moved = ShapeGeometry::Rect {
        left: 20.0,
        top: 30.0,
        right: 92.0,
        bottom: 78.0,
    };
    let geometry = markups.set_geometry(rect, &document, moved)?;
    let width = markups.set_width(rect, 8.0)?;
    let find = |markups: &LibraryMarkups| -> Result<Markup, Box<dyn Error>> {
        shown(markups)?
            .into_iter()
            .find(|m| m.id == rect)
            .ok_or_else(|| "no rect".into())
    };
    undo(&markups, width.undo)?;
    assert_eq!(find(&markups)?.line_width, Some(4.0));
    let redo = undo(&markups, geometry.undo)?;
    assert_eq!(find(&markups)?.geometry, Some(RECT));
    // The note written in between stays: undo sets only the fields of the step.
    assert_eq!(find(&markups)?.note.as_deref(), Some("Warum?"));
    undo(&markups, Some(redo))?;
    assert_eq!(find(&markups)?.geometry, Some(moved));

    // Ink: moving and its pencil.
    let ink = markups.create_ink(
        &handle,
        &document,
        0,
        InkTool::Pen,
        "#FF453A",
        &[stroke(100.0, 100.0, 4, 0.0)],
    )?;
    let stroke_id = ink.markup.id;
    let tool = markups.set_ink_tool(stroke_id, InkTool::Marker)?;
    let shifted = markups.move_ink(stroke_id, &document, 10.0, 5.0)?;
    let find_ink = |markups: &LibraryMarkups| -> Result<Markup, Box<dyn Error>> {
        shown(markups)?
            .into_iter()
            .find(|m| m.id == stroke_id)
            .ok_or_else(|| "no ink".into())
    };
    undo(&markups, shifted.undo)?;
    assert_eq!(find_ink(&markups)?.ink, ink.markup.ink);
    undo(&markups, tool.undo)?;
    let pen = find_ink(&markups)?;
    assert_eq!((pen.tool, pen.opacity), (Some(InkTool::Pen), 1.0));

    // A new start of the app finds the state the steps left.
    drop(markups);
    let reopened = library(fixture.open(&fixture.device("a")?, "a-cache-new", false)?)?;
    let handle = reopened.identify(&fixture.session, "Skript.pdf")?;
    let ids: Vec<ObjectId> = reopened
        .markups(&handle, &document)?
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&rect) && ids.contains(&stroke_id));
    Ok(())
}

#[test]
fn an_eraser_stroke_deletes_and_restores_as_one_step() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let mut ids = Vec::new();
    for y in [40.0, 80.0, 120.0] {
        ids.push(
            markups
                .create_ink(
                    &handle,
                    &document,
                    0,
                    InkTool::Pen,
                    "#FF453A",
                    &[stroke(100.0, y, 3, 0.0)],
                )?
                .markup
                .id,
        );
    }
    // Twice the same, and one already gone: both are left out.
    markups.delete(ids[2])?;
    let erased = markups.delete_many(&[ids[0], ids[1], ids[0], ids[2], new_id()])?;
    assert_eq!(
        erased.undo.as_ref().map(UndoStep::ids),
        Some(vec![ids[0], ids[1]])
    );
    assert!(markups.markups(&handle, &document)?.is_empty());
    let redo = undo(&markups, erased.undo)?;
    assert_eq!(markups.markups(&handle, &document)?.len(), 2);
    undo(&markups, Some(redo))?;
    assert!(markups.markups(&handle, &document)?.is_empty());
    // Nothing live: no step.
    assert_eq!(markups.delete_many(&[ids[2]])?.undo, None);
    Ok(())
}

#[test]
fn a_step_another_device_changed_since_is_left_out() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = first
        .create_shape(
            &handle,
            &document,
            0,
            StyleKind::Rect,
            RECT,
            "#FF453A",
            None,
            None,
        )?
        .markup
        .id;
    let restyled = first.set_style(id, StyleKind::Ellipse, "#0A84FF")?;
    let moved = first.set_geometry(
        id,
        &document,
        ShapeGeometry::Rect {
            left: 20.0,
            top: 30.0,
            right: 92.0,
            bottom: 78.0,
        },
    )?;

    // The second device recolors it: undoing the own recoloring would overwrite that.
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    second.set_style(id, StyleKind::Rect, "#30D158")?;
    first.refresh()?;
    let lines = fixture.logs_of(a.device()).lines().count();
    let step = restyled.undo.ok_or("no step")?;
    assert_eq!(first.apply(&step)?, Applied::Outdated { here: false });
    assert_eq!(
        fixture.logs_of(a.device()).lines().count(),
        lines,
        "nothing written"
    );
    // Another field is still the own: moving back works.
    undo(&first, moved.undo)?;
    let shown = first.markups(&handle, &document)?;
    assert_eq!(shown[0].geometry, Some(RECT));
    assert_eq!(shown[0].color, "#30D158");

    // Deleted for good on the other device: restoring is outdated, too.
    let deleted = first.delete(id)?;
    second.refresh()?;
    let DocumentStatus::Document(doc) = handle.status() else {
        return Err("no document".into());
    };
    second.store.purge(ObjectType::Annotation, id, Some(doc))?;
    first.refresh()?;
    assert_eq!(
        first.apply(&deleted.undo.ok_or("no step")?)?,
        Applied::Outdated { here: false }
    );
    Ok(())
}

#[test]
fn line_widths_of_shapes_are_checked() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    for width in [0.0, -1.0, f64::NAN, 1001.0] {
        assert!(matches!(
            markups.create_shape(
                &handle,
                &document,
                0,
                StyleKind::Line,
                LINE,
                "#FF453A",
                None,
                Some(width)
            ),
            Err(MarkupError::Invalid(_))
        ));
    }
    let line = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Line,
        LINE,
        "#FF453A",
        None,
        Some(1.0),
    )?;
    assert!(matches!(
        markups.set_width(line.markup.id, 0.0),
        Err(MarkupError::Invalid(_))
    ));
    // A note has no line: its width is ignored when creating and refused when setting.
    let note = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 30.0, y: 30.0 },
        "#FFD60A",
        Some("Hier"),
        Some(3.0),
    )?;
    assert_eq!(note.markup.line_width, None);
    assert!(matches!(
        markups.set_width(note.markup.id, 3.0),
        Err(MarkupError::Invalid(_))
    ));
    markups.set_width(line.markup.id, 6.0)?;
    let shown = markups.markups(&handle, &document)?;
    let found = shown
        .iter()
        .find(|m| m.id == line.markup.id)
        .ok_or("no line")?;
    assert_eq!(
        (found.line_width, found.kind.clone(), found.color.as_str()),
        (Some(6.0), StyleKind::Line, "#FF453A")
    );
    Ok(())
}

/// A text box `Klausur` at [`RECT`] on the first page of `Skript.pdf`.
fn text_box(
    markups: &LibraryMarkups,
    fixture: &Fixture,
    document: &Document,
) -> Result<ObjectId, Box<dyn Error>> {
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    Ok(markups
        .create_shape(
            &handle,
            document,
            0,
            StyleKind::Textbox,
            RECT,
            "#FF453A",
            Some("Klausur"),
            None,
        )?
        .markup
        .id)
}

/// The displayed geometry of the markup `id` in `Skript.pdf`.
fn geometry_of(
    markups: &LibraryMarkups,
    fixture: &Fixture,
    document: &Document,
    id: ObjectId,
) -> Result<Option<ShapeGeometry>, Box<dyn Error>> {
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    Ok(markups
        .markups(&handle, document)?
        .into_iter()
        .find(|markup| markup.id == id)
        .and_then(|markup| markup.geometry))
}

const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> ShapeGeometry {
    ShapeGeometry::Rect {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn moving_a_text_box_is_undone_after_typing_let_it_grow() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&markups, &fixture, &document)?;
    let step = markups.set_geometry(box_id, &document, rect(20.0, 30.0, 92.0, 78.0))?;
    // Typing lets the box grow by 20 points: the same field, written by this device, as
    // no step.
    let grown = rect(20.0, 30.0, 92.0, 98.0);
    assert_eq!(
        markups
            .set_text(box_id, &document, "Klausur\nKapitel 3", Some(grown))?
            .undo,
        None
    );
    // Undo takes the box back to its old place and keeps the size it grew to ...
    let redo = undo(&markups, step.undo)?;
    assert_eq!(
        geometry_of(&markups, &fixture, &document, box_id)?,
        Some(rect(100.0, 120.0, 172.0, 188.0))
    );
    // ... its counterpart expects what it wrote and sets what stood before ...
    let held = markups
        .store
        .object(&ObjectType::Annotation, box_id)?
        .and_then(|state| state.fields())
        .ok_or("no fields")?;
    let patches = redo.patches();
    let (fields, expect) = patches.first().ok_or("no patch")?;
    assert_eq!(expect.get("aa:geometry"), held.get("aa:geometry"));
    assert_ne!(fields.get("aa:geometry"), held.get("aa:geometry"));
    // ... and redo puts it where it was before the undo.
    undo(&markups, Some(redo))?;
    assert_eq!(
        geometry_of(&markups, &fixture, &document, box_id)?,
        Some(grown)
    );
    Ok(())
}

#[test]
fn a_move_by_parts_of_a_point_is_undone_after_typing() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&markups, &fixture, &document)?;
    // Moved by fractions of a point: on this page of 200 points the edges in PDF space go
    // from 32 and 80 to 127.99 and 175.99, and 32 - 127.99 and 80 - 175.99 differ in f64.
    let step = markups.set_geometry(box_id, &document, rect(28.0, 24.01, 100.0, 72.01))?;
    markups.set_text(
        box_id,
        &document,
        "Klausur\nKapitel 3",
        Some(rect(28.0, 24.01, 100.0, 92.01)),
    )?;
    // As shown, through f32 and back.
    let grown = geometry_of(&markups, &fixture, &document, box_id)?;
    let redo = undo(&markups, step.undo)?;
    assert_eq!(
        geometry_of(&markups, &fixture, &document, box_id)?,
        Some(rect(100.0, 120.0, 172.0, 188.0))
    );
    undo(&markups, Some(redo))?;
    assert_eq!(geometry_of(&markups, &fixture, &document, box_id)?, grown);
    Ok(())
}

#[test]
fn resizing_a_text_box_is_undone_after_typing_on_the_dragged_edges() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&markups, &fixture, &document)?;
    // The upper left corner dragged by 20 points, then the text grows by 20 at the lower
    // edge, which the step left alone.
    let step = markups.set_geometry(box_id, &document, rect(80.0, 100.0, 172.0, 168.0))?;
    markups.set_text(
        box_id,
        &document,
        "Klausur\nKapitel 3",
        Some(rect(80.0, 100.0, 172.0, 188.0)),
    )?;
    undo(&markups, step.undo)?;
    assert_eq!(
        geometry_of(&markups, &fixture, &document, box_id)?,
        Some(rect(100.0, 120.0, 172.0, 188.0))
    );
    Ok(())
}

#[test]
fn a_resize_at_the_edge_that_grows_stops_undo() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&markups, &fixture, &document)?;
    // The step drags the lower edge, where the box grows too: its value now may be another
    // device's, so the step does not shift it.
    let step = markups.set_geometry(box_id, &document, rect(100.0, 120.0, 172.0, 180.0))?;
    markups.set_text(
        box_id,
        &document,
        "Klausur\nKapitel 3",
        Some(rect(100.0, 120.0, 172.0, 200.0)),
    )?;
    assert_eq!(
        markups.apply(&step.undo.ok_or("no step")?)?,
        Applied::Outdated { here: true }
    );
    Ok(())
}

#[test]
fn an_edge_dragged_by_the_step_and_another_device_stops_undo() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&first, &fixture, &document)?;
    // Device a drags only the right edge to 300, device b drags the same edge to 250, and
    // device a writes the text without growing: one edge moved since, but it is the one the
    // step dragged, and its value is the work of b.
    let step = first.set_geometry(box_id, &document, rect(100.0, 120.0, 300.0, 168.0))?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    second.set_geometry(box_id, &document, rect(100.0, 120.0, 250.0, 168.0))?;
    first.refresh()?;
    first.set_text(
        box_id,
        &document,
        "Klausur 3",
        Some(rect(100.0, 120.0, 250.0, 168.0)),
    )?;
    assert_eq!(
        first.apply(&step.undo.ok_or("no step")?)?,
        Applied::Outdated { here: true }
    );
    Ok(())
}

#[test]
fn an_own_move_since_stops_undo_as_a_change_here() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&markups, &fixture, &document)?;
    let step = markups.set_geometry(box_id, &document, rect(20.0, 30.0, 92.0, 78.0))?;
    // Moved again on this device in another window, whose step this history does not
    // hold (the windows of a device share its library), then grown: the box is no longer
    // where the step left it. Nothing is written.
    markups.set_geometry(box_id, &document, rect(40.0, 50.0, 112.0, 98.0))?;
    markups.set_text(
        box_id,
        &document,
        "Klausur\nKapitel 3",
        Some(rect(40.0, 50.0, 112.0, 118.0)),
    )?;
    let lines = fixture.logs_of(device.device()).lines().count();
    assert_eq!(
        markups.apply(&step.undo.ok_or("no step")?)?,
        Applied::Outdated { here: true }
    );
    assert_eq!(fixture.logs_of(device.device()).lines().count(), lines);
    Ok(())
}

#[test]
fn a_text_box_grown_on_another_device_stops_undo() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&first, &fixture, &document)?;
    let step = first.set_geometry(box_id, &document, rect(20.0, 30.0, 92.0, 78.0))?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    second.set_text(
        box_id,
        &document,
        "Klausur\nKapitel 3",
        Some(rect(20.0, 30.0, 92.0, 98.0)),
    )?;
    first.refresh()?;
    assert_eq!(
        first.apply(&step.undo.ok_or("no step")?)?,
        Applied::Outdated { here: false }
    );
    Ok(())
}

#[test]
fn a_resize_of_another_device_under_own_typing_stops_undo() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&first, &fixture, &document)?;
    // Device a drags the right edge to 300, device b drags it to 250 ...
    let step = first.set_geometry(box_id, &document, rect(100.0, 120.0, 300.0, 168.0))?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    second.set_geometry(box_id, &document, rect(100.0, 120.0, 250.0, 168.0))?;
    // ... and typing on device a writes the box as it shows it, grown by 20 points: it is
    // the last writer now, but undoing would move the edge of b.
    first.refresh()?;
    first.set_text(
        box_id,
        &document,
        "Klausur\nKapitel 3",
        Some(rect(100.0, 120.0, 250.0, 188.0)),
    )?;
    assert_eq!(
        first.apply(&step.undo.ok_or("no step")?)?,
        Applied::Outdated { here: true }
    );
    assert_eq!(
        geometry_of(&first, &fixture, &document, box_id)?,
        Some(rect(100.0, 120.0, 250.0, 188.0))
    );
    Ok(())
}

#[test]
fn an_edge_of_another_device_moves_back_with_the_box_and_keeps_its_size() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let document = fixture.document("Skript.pdf")?;
    let box_id = text_box(&first, &fixture, &document)?;
    // Device a moves the box, device b drags its upper edge by 10 points, and device a
    // writes the box as it shows it while typing, without growing.
    let step = first.set_geometry(box_id, &document, rect(20.0, 30.0, 92.0, 78.0))?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    second.set_geometry(box_id, &document, rect(20.0, 20.0, 92.0, 78.0))?;
    first.refresh()?;
    first.set_text(
        box_id,
        &document,
        "Klausur 3",
        Some(rect(20.0, 20.0, 92.0, 78.0)),
    )?;
    // Undo takes the move back; the box keeps the height that b gave it (docs/store.md,
    // section „Rückgängig“).
    undo(&first, step.undo)?;
    assert_eq!(
        geometry_of(&first, &fixture, &document, box_id)?,
        Some(rect(100.0, 110.0, 172.0, 168.0))
    );
    Ok(())
}

#[test]
fn a_shape_resized_without_a_step_stops_undo_as_a_change_here() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = markups
        .create_shape(
            &handle,
            &document,
            0,
            StyleKind::Rect,
            RECT,
            "#FF453A",
            None,
            None,
        )?
        .markup
        .id;
    let step = markups.set_geometry(id, &document, rect(20.0, 30.0, 92.0, 78.0))?;
    // Only a text box grows by itself; a rectangle keeps the strict check.
    markups.set_geometry(id, &document, rect(20.0, 30.0, 92.0, 98.0))?;
    assert_eq!(
        markups.apply(&step.undo.ok_or("no step")?)?,
        Applied::Outdated { here: true }
    );
    Ok(())
}

#[test]
fn an_own_undo_does_not_make_the_value_of_another_device_its_own() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = first
        .create_shape(
            &handle,
            &document,
            0,
            StyleKind::Rect,
            RECT,
            "#FF453A",
            None,
            None,
        )?
        .markup
        .id;
    let at = |left: f32| ShapeGeometry::Rect {
        left,
        top: 30.0,
        right: left + 72.0,
        bottom: 78.0,
    };
    let s1 = first.set_geometry(id, &document, at(10.0))?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    second.set_geometry(id, &document, at(20.0))?;
    first.refresh()?;
    let s2 = first.set_geometry(id, &document, at(30.0))?;
    // Undoing the own second move writes back the place of device b ...
    undo(&first, s2.undo)?;
    // ... and the first move still finds the work of b, not its own place.
    assert!(matches!(
        first.apply(&s1.undo.ok_or("no step")?)?,
        Applied::Outdated { .. }
    ));
    assert_eq!(
        first.markups(&handle, &document)?[0].geometry,
        Some(at(20.0))
    );
    Ok(())
}

#[test]
fn tags_are_added_removed_and_undone() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let created = first.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let id = created.markup.id;
    assert!(created.markup.tags.is_empty());
    let tags = |markups: &LibraryMarkups| -> Result<Vec<String>, Box<dyn Error>> {
        Ok(markups
            .markups(&handle, &document)?
            .first()
            .map(|m| m.tags.clone())
            .unwrap_or_default())
    };
    let time = first.markups(&handle, &document)?[0].time.clone();

    // Adding writes one `add`, without touching the time of the change.
    let added = first.add_tag(id, "klausur")?;
    first.add_tag(id, "statistik")?;
    assert_eq!(tags(&first)?, ["klausur", "statistik"]);
    assert_eq!(first.markups(&handle, &document)?[0].time, time);
    let log = fixture.logs_of(a.device());
    assert!(log.contains(r#""op":"add""#) && log.contains(r#""value":"klausur""#));
    assert!(!log.contains("aa:tags"), "never the tags as a whole");
    // The same tag again writes nothing and is no step.
    let lines = log.lines().count();
    assert_eq!(first.add_tag(id, "klausur")?.undo, None);
    assert_eq!(fixture.logs_of(a.device()).lines().count(), lines);
    // Only normalized tags are written.
    assert!(matches!(
        first.add_tag(id, "#neu"),
        Err(MarkupError::Invalid(_))
    ));

    // Undo takes the addition back, redo adds it again, and so on.
    let redo = undo(&first, added.undo)?;
    assert_eq!(tags(&first)?, ["statistik"]);
    let again = undo(&first, Some(redo))?;
    assert_eq!(tags(&first)?, ["statistik", "klausur"]);
    let redo = undo(&first, Some(again))?;
    assert_eq!(tags(&first)?, ["statistik"]);
    undo(&first, Some(redo))?;

    // Removing names the additions seen; undo adds the tag again.
    let removed = first.remove_tag(id, "statistik")?;
    assert_eq!(tags(&first)?, ["klausur"]);
    assert_eq!(
        first.remove_tag(id, "statistik")?.undo,
        None,
        "gone already"
    );
    let redo = undo(&first, removed.undo)?;
    assert_eq!(tags(&first)?, ["klausur", "statistik"]);
    undo(&first, Some(redo))?;
    assert_eq!(tags(&first)?, ["klausur"]);

    // Two steps on the same tag go back one after the other: adding, then removing; undoing
    // the removal adds it under a new time, and undoing the addition still takes it away.
    let added = first.add_tag(id, "kette")?;
    let removed = first.remove_tag(id, "kette")?;
    let redo_remove = undo(&first, removed.undo)?;
    assert_eq!(tags(&first)?, ["klausur", "kette"]);
    let redo_add = undo(&first, added.undo)?;
    assert_eq!(tags(&first)?, ["klausur"]);
    // And forward again in order.
    undo(&first, Some(redo_add))?;
    assert_eq!(tags(&first)?, ["klausur", "kette"]);
    undo(&first, Some(redo_remove))?;
    assert_eq!(tags(&first)?, ["klausur"]);

    // A tag sits beside a note change: undoing the style keeps the tags.
    let styled = first.set_style(id, StyleKind::Underline, "#FF453A")?;
    first.add_tag(id, "neu")?;
    undo(&first, styled.undo)?;
    assert_eq!(tags(&first)?, ["klausur", "neu"]);

    // A new start of the app finds the same tags.
    drop(first);
    let reopened = library(fixture.open(&fixture.device("a")?, "a-cache-new", false)?)?;
    let handle = reopened.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(
        reopened.markups(&handle, &document)?[0].tags,
        ["klausur", "neu"]
    );
    Ok(())
}

#[test]
fn a_tag_set_on_two_devices_survives_one_removal() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let id = first
        .create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?
        .markup
        .id;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let second_handle = second.identify(&fixture.session, "Skript.pdf")?;

    // Both set the same tag before reading the other.
    let own = first.add_tag(id, "klausur")?;
    second.add_tag(id, "klausur")?;
    second.add_tag(id, "varianz")?;
    // Device a takes back its own addition: the one of b stays.
    first.remove_tag(id, "klausur")?;
    first.refresh()?;
    assert_eq!(
        first.markups(&handle, &document)?[0].tags,
        ["klausur", "varianz"]
    );
    second.refresh()?;
    assert_eq!(
        second.markups(&second_handle, &document)?[0].tags,
        ["klausur", "varianz"]
    );
    // Undoing the own addition finds none of it left: outdated, nothing written.
    let lines = fixture.logs_of(a.device()).lines().count();
    assert_eq!(
        first.apply(&own.undo.ok_or("no step")?)?,
        Applied::Outdated { here: false }
    );
    assert_eq!(fixture.logs_of(a.device()).lines().count(), lines);

    // Removing now names both additions; b sees the tag gone.
    first.remove_tag(id, "klausur")?;
    second.refresh()?;
    assert_eq!(
        second.markups(&second_handle, &document)?[0].tags,
        ["varianz"]
    );
    // A tag on a deleted markup cannot be undone.
    let tagged = second.add_tag(id, "spaeter")?;
    second.delete(id)?;
    assert_eq!(
        second.apply(&tagged.undo.ok_or("no step")?)?,
        Applied::Outdated { here: false }
    );
    assert_eq!(
        second.add_tag(id, "x").err(),
        Some(MarkupError::UnknownMarkup)
    );
    Ok(())
}

#[test]
fn bookmarks_are_set_renamed_listed_and_deleted() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let markups = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    assert!(markups.bookmarks(&handle)?.is_empty());

    // A file that is no document yet becomes one with its first bookmark.
    let created = markups.create_bookmark(&handle, 0, "  Formelsammlung ")?;
    let id = created.bookmark.id;
    assert_eq!(created.bookmark.name, "Formelsammlung");
    assert!(matches!(handle.status(), DocumentStatus::Document(_)));
    let listed = markups.bookmarks(&handle)?;
    assert_eq!(listed, vec![created.bookmark.clone()]);
    // No markup: nothing to draw on the page.
    assert!(markups.markups(&handle, &document)?.is_empty());

    // As stored: bookmarking, kind only, the page, the name as plain text.
    let log = fixture.logs_of(a.device());
    for part in [
        r#""motivation":"bookmarking""#,
        r#""aa:style":{"kind":"bookmark"}"#,
        r#""value":"page=1""#,
        r#""format":"text/plain""#,
        r#""purpose":"describing""#,
        r#""value":"Formelsammlung""#,
    ] {
        assert!(log.contains(part), "{part} in {log}");
    }

    // Renaming, with undo; the same name writes nothing.
    let renamed = markups.rename_bookmark(id, "t-Tabelle")?;
    assert_eq!(markups.bookmarks(&handle)?[0].name, "t-Tabelle");
    assert_eq!(markups.rename_bookmark(id, " t-Tabelle")?.undo, None);
    let redo = undo(&markups, renamed.undo)?;
    assert_eq!(markups.bookmarks(&handle)?[0].name, "Formelsammlung");
    undo(&markups, Some(redo))?;
    assert_eq!(markups.bookmarks(&handle)?[0].name, "t-Tabelle");

    // Tags work on bookmarks as on markups.
    markups.add_tag(id, "klausur")?;
    assert_eq!(markups.bookmarks(&handle)?[0].tags, ["klausur"]);

    // Refused: an empty name, a page the file does not have, renaming a markup.
    assert!(matches!(
        markups.create_bookmark(&handle, 0, " "),
        Err(MarkupError::Invalid(_))
    ));
    assert!(matches!(
        markups.create_bookmark(&handle, 1, "Seite 2"),
        Err(MarkupError::Invalid(_))
    ));
    let markup = markups
        .create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?
        .markup
        .id;
    assert_eq!(
        markups.rename_bookmark(markup, "x").err(),
        Some(MarkupError::UnknownMarkup)
    );

    // Deleting goes through the trash; undo sets it again, and undoing the creation
    // removes it.
    let deleted = markups.delete(id)?;
    assert!(markups.bookmarks(&handle)?.is_empty());
    undo(&markups, deleted.undo)?;
    assert_eq!(markups.bookmarks(&handle)?.len(), 1);
    undo(&markups, created.written.undo)?;
    assert!(markups.bookmarks(&handle)?.is_empty());

    // Another device sees the bookmark, not as its own.
    let second_bookmark = markups.create_bookmark(&handle, 0, "Zweites")?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let other = second.identify(&fixture.session, "Skript.pdf")?;
    let seen = second.bookmarks(&other)?;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].id, second_bookmark.bookmark.id);
    assert!(!seen[0].own);
    Ok(())
}

/// `annots.pdf` of the engine tests (see the README there): 15 annotations, 10 of them
/// with a counterpart in the app.
fn annots_pdf() -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../annotate-engine/tests/fixtures/annots.pdf"),
    )?)
}

/// A page of 300 x 200 pt with "Hallo Welt" and the annotation dictionaries `annots`, with
/// `/AmiscaraDocID` `embedded` in the info dictionary if given.
fn pdf_with_annots(annots: &[&str], embedded: Option<&str>) -> Vec<u8> {
    pdf_with(annots, embedded, "")
}

/// [`pdf_with_annots`] with `catalog` added to the catalog dictionary.
fn pdf_with(annots: &[&str], embedded: Option<&str>, catalog: &str) -> Vec<u8> {
    let content = "BT /F1 20 Tf 20 150 Td (Hallo Welt) Tj ET";
    let refs: Vec<String> = (0..annots.len())
        .map(|i| format!("{} 0 R", 6 + i))
        .collect();
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog}>>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R >> >> /Annots [{}] >>",
            refs.join(" ")
        ),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    objects.extend(annots.iter().map(|annot| (*annot).to_owned()));
    if let Some(embedded) = embedded {
        objects.push(format!("<< /AmiscaraDocID ({embedded}) >>"));
    }
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).into_bytes());
    }
    let info = embedded.map_or_else(String::new, |_| format!(" /Info {} 0 R", objects.len()));
    let xref = pdf.len();
    let size = objects.len() + 1;
    pdf.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").into_bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").into_bytes());
    }
    pdf.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R{info} >>\nstartxref\n{xref}\n%%EOF\n")
            .into_bytes(),
    );
    pdf
}

fn doc_of(handle: &DocumentHandle) -> Result<ObjectId, Box<dyn Error>> {
    match handle.status() {
        DocumentStatus::Document(doc) => Ok(doc),
        other => Err(format!("no document: {other:?}").into()),
    }
}

fn counts(import: &PdfImport) -> (u32, u32, u32, u32) {
    (import.added, import.known, import.skipped, import.hidden)
}

#[test]
fn annotations_of_the_pdf_are_taken_over_once() -> TestResult {
    let fixture = Fixture::new()?;
    let bytes = annots_pdf()?;
    fs::write(fixture.root.join("Notizen.pdf"), &bytes)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Unknown);
    let document = fixture.document("Notizen.pdf")?;

    let first = markups.import_pdf(&handle, &document)?;
    // Pop-up, stamp, hidden text box, link and the highlight without text stay out.
    assert_eq!(counts(&first), (10, 0, 5, 10));
    let doc = doc_of(&handle)?;

    let shown = markups.markups(&handle, &document)?;
    let of =
        |kind: StyleKind| -> Vec<&Markup> { shown.iter().filter(|m| m.kind == kind).collect() };
    assert_eq!(shown.len(), 10);
    let highlight = of(StyleKind::Highlight)[0];
    assert_eq!(highlight.quote, "Hallo");
    assert_eq!(highlight.color, "#FF0000");
    assert_eq!(highlight.opacity, 0.5);
    assert_eq!(highlight.note.as_deref(), Some("Wichtig"));
    assert_eq!(highlight.author.as_deref(), Some("Anna"));
    assert_eq!(highlight.time, "2024-01-02T02:04:05Z");
    // This device wrote it, but its author is the one of the PDF (#242): the list names
    // Anna, and one without /T has no name.
    assert_eq!(
        ListItem::from(highlight).author,
        AuthorKey::Named("Anna".into())
    );
    assert!(shown.iter().all(|m| !m.own));
    assert!(
        shown
            .iter()
            .filter(|m| m.id != highlight.id)
            .all(|m| ListItem::from(m).author == AuthorKey::Unnamed)
    );

    let note = of(StyleKind::Note)[0];
    assert_eq!(note.note.as_deref(), Some("Eine Notiz"));
    assert_eq!(note.color, "#0000FF");
    assert_eq!(
        note.geometry,
        Some(ShapeGeometry::Point { x: 210.0, y: 40.0 })
    );

    let textbox = of(StyleKind::Textbox)[0];
    assert_eq!(textbox.note.as_deref(), Some("Kasten"));
    assert_eq!(
        (textbox.color.as_str(), textbox.font_size),
        ("#0000FF", Some(14.0))
    );
    assert_eq!(
        textbox.geometry,
        Some(ShapeGeometry::Rect {
            left: 100.0,
            top: 30.0,
            right: 190.0,
            bottom: 60.0
        })
    );

    // Two rectangles with the same /NM: both, the line in the middle of /Rect.
    let rects = of(StyleKind::Rect);
    assert_eq!(rects.len(), 2);
    assert_eq!(
        (
            rects[0].geometry,
            rects[0].line_width,
            rects[0].color.as_str()
        ),
        (
            Some(ShapeGeometry::Rect {
                left: 21.5,
                top: 141.5,
                right: 78.5,
                bottom: 178.5
            }),
            Some(3.0),
            "#00FF00"
        )
    );
    assert_eq!(
        (rects[1].line_width, rects[1].color.as_str()),
        (Some(4.0), "#0000FF")
    );
    assert_eq!(of(StyleKind::Ellipse).len(), 1);
    let line = of(StyleKind::Line)[0];
    assert_eq!(
        (line.geometry, line.line_width),
        (
            Some(ShapeGeometry::Line {
                x1: 200.0,
                y1: 180.0,
                x2: 280.0,
                y2: 120.0
            }),
            Some(PDF_LINE_WIDTH)
        )
    );

    // Ink, the polygon closed and the polyline, each as one stroke of a pen.
    let mut ink: Vec<(usize, f32)> = of(StyleKind::Ink)
        .iter()
        .map(|m| {
            let strokes = m.ink.as_deref().unwrap_or_default();
            (strokes[0].points.len(), strokes[0].width)
        })
        .collect();
    ink.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    assert_eq!(ink, [(3, 1.0), (3, 2.0), (4, 1.0)]);
    let pen = of(StyleKind::Ink)
        .into_iter()
        .find(|m| m.ink.as_deref().is_some_and(|s| s[0].width == 2.0))
        .ok_or("no ink")?;
    let points: Vec<(f32, f32)> = pen.ink.as_deref().unwrap_or_default()[0]
        .points
        .iter()
        .map(|p| (p.x, p.y))
        .collect();
    assert_eq!(points, [(30.0, 100.0), (40.0, 90.0), (50.0, 100.0)]);
    assert_eq!(pen.tool, Some(InkTool::Pen));
    // All of them come from the PDF: the app draws their ink in the width of the line
    // there (#205).
    assert!(shown.iter().all(|m| m.from_pdf));

    // Origin and key in the PDF; the two rectangles have computed keys.
    let mut names = Vec::new();
    for state in markups.store.annotations(doc)? {
        let annotation = state.annotation().ok_or("no annotation")?;
        let pdf = annotation.pdf.ok_or("no aa:pdf")?;
        assert_eq!(pdf.origin, PdfOrigin::Pdf);
        assert_eq!(annotation.id, ObjectId::of_pdf_annotation(doc, &pdf.nm));
        names.push(pdf.nm);
    }
    assert!(names.contains(&"hl-1".to_owned()));
    assert_eq!(names.iter().filter(|nm| nm.starts_with("pdf-")).count(), 9);

    // The file stays as it was; a second reading brings nothing new.
    assert_eq!(fs::read(fixture.root.join("Notizen.pdf"))?, bytes);
    let again = markups.import_pdf(&handle, &document)?;
    assert_eq!(counts(&again), (0, 10, 5, 10));
    // Opened again, the page drawn before reading (PDFium changes annotations without
    // appearance when it draws them): the same keys.
    let reopened = fixture.document("Notizen.pdf")?;
    reopened.render_tile(&TileRequest {
        page: 0,
        x: 0,
        y: 0,
        width: 300,
        height: 200,
        scale: 1.0,
    })?;
    assert_eq!(
        counts(&markups.import_pdf(&handle, &reopened)?),
        (0, 10, 5, 10)
    );
    assert_eq!(markups.markups(&handle, &reopened)?.len(), 10);
    assert_eq!(fs::read(fixture.root.join("Notizen.pdf"))?, bytes);
    Ok(())
}

#[test]
fn deleted_annotations_of_the_pdf_do_not_come_back() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(fixture.root.join("Notizen.pdf"), annots_pdf()?)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    let document = fixture.document("Notizen.pdf")?;
    markups.import_pdf(&handle, &document)?;
    let doc = doc_of(&handle)?;
    let shown = markups.markups(&handle, &document)?;
    let id_of = |kind: StyleKind| {
        shown
            .iter()
            .find(|m| m.kind == kind)
            .map(|m| m.id)
            .ok_or("missing kind")
    };
    markups.delete(id_of(StyleKind::Highlight)?)?;
    let note = id_of(StyleKind::Note)?;
    markups.delete(note)?;
    markups
        .store
        .purge(ObjectType::Annotation, note, Some(doc))?;

    let reopened = fixture.document("Notizen.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&handle, &reopened)?),
        (0, 10, 5, 10)
    );
    assert_eq!(markups.markups(&handle, &reopened)?.len(), 8);

    // Another device finds the same objects.
    let other = fixture.device("b")?;
    let second = library(fixture.open(&other, "b-cache", false)?)?;
    let theirs = second.identify(&fixture.session, "Notizen.pdf")?;
    assert_eq!(theirs.status(), DocumentStatus::Document(doc));
    let opened = fixture.document("Notizen.pdf")?;
    assert_eq!(
        counts(&second.import_pdf(&theirs, &opened)?),
        (0, 10, 5, 10)
    );
    assert_eq!(second.markups(&theirs, &opened)?.len(), 8);
    Ok(())
}

#[test]
fn a_copy_reads_no_annotations_of_the_pdf() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(fixture.root.join("Notizen.pdf"), annots_pdf()?)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    markups.import_pdf(&handle, &fixture.document("Notizen.pdf")?)?;
    fs::copy(
        fixture.root.join("Notizen.pdf"),
        fixture.root.join("Kopie.pdf"),
    )?;
    let copy = markups.identify(&fixture.session, "Kopie.pdf")?;
    assert!(matches!(copy.status(), DocumentStatus::Copy { .. }));
    let before = fixture.sizes();
    let import = markups.import_pdf(&copy, &fixture.document("Kopie.pdf")?)?;
    assert_eq!(import, PdfImport::default());
    assert_eq!(fixture.sizes(), before, "nothing written");
    Ok(())
}

#[test]
fn a_file_without_anything_to_take_over_stays_unknown() -> TestResult {
    let fixture = Fixture::new()?;
    let stamp = "<< /Type /Annot /Subtype /Stamp /Rect [20 20 80 60] >>";
    let empty_note = "<< /Type /Annot /Subtype /Text /Rect [20 20 40 40] >>";
    fs::write(
        fixture.root.join("Stempel.pdf"),
        pdf_with_annots(&[stamp, empty_note], None),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let before = fixture.sizes();
    let handle = markups.identify(&fixture.session, "Stempel.pdf")?;
    let import = markups.import_pdf(&handle, &fixture.document("Stempel.pdf")?)?;
    assert_eq!(counts(&import), (0, 0, 2, 0));
    assert_eq!(handle.status(), DocumentStatus::Unknown);
    assert_eq!(fixture.sizes(), before, "nothing written");
    Ok(())
}

#[test]
fn own_annotations_written_into_the_file_stay_out() -> TestResult {
    let fixture = Fixture::new()?;
    let foreign = "<< /Type /Annot /Subtype /Square /NM (aa-0123456789ab) /Rect [20 20 80 60] >>";
    fs::write(
        fixture.root.join("Notizen.pdf"),
        pdf_with_annots(&[foreign], None),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    // From another library: taken over like any other.
    assert_eq!(
        counts(&markups.import_pdf(&handle, &fixture.document("Notizen.pdf")?)?),
        (1, 0, 0, 1)
    );
    let doc = doc_of(&handle)?;
    // Without /C as PDFium draws it: black.
    let shown = markups.markups(&handle, &fixture.document("Notizen.pdf")?)?;
    assert_eq!(shown[0].color, PDF_LINE_COLOR);
    // The file of this document with an annotation the app wrote into it.
    let own = "<< /Type /Annot /Subtype /Square /NM (aa-ba9876543210) /Rect [100 20 160 60] >>";
    fs::write(
        fixture.root.join("Notizen.pdf"),
        pdf_with_annots(&[foreign, own], Some(&doc.to_string())),
    )?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Document(doc));
    let document = fixture.document("Notizen.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&handle, &document)?),
        (0, 2, 0, 2)
    );
    // An annotation of the app found by its key, not by the embedded id.
    let created = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Rect,
        ShapeGeometry::Rect {
            left: 10.0,
            top: 10.0,
            right: 50.0,
            bottom: 50.0,
        },
        "#30D158",
        None,
        None,
    )?;
    let nm = pdf_nm(created.markup.id);
    let written = format!("<< /Type /Annot /Subtype /Square /NM ({nm}) /Rect [10 150 50 190] >>");
    fs::write(
        fixture.root.join("Notizen.pdf"),
        pdf_with_annots(&[foreign, own, &written], Some(&doc.to_string())),
    )?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    let document = fixture.document("Notizen.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&handle, &document)?),
        (0, 3, 0, 3)
    );
    assert_eq!(markups.markups(&handle, &document)?.len(), 2);
    Ok(())
}

/// Taking over the annotations of the corpus (`tests/corpus/pdf/annots/` and
/// `generated/annots_many.pdf`): per file the number taken over and left in the PDF, and the
/// kinds taken over. Every kind of the corpus with a counterpart in the app is taken over;
/// stamps, carets, files, links, form fields and pop-ups stay. Runs in `scripts/check.sh`.
#[test]
#[ignore = "needs the corpus: run scripts/check.sh"]
fn corpus_annotations_are_taken_over() -> TestResult {
    const EXPECTED: [(&str, u32, u32, &str); 17] = [
        ("annots/annotation-button-widget.pdf", 0, 9, ""),
        ("annots/annotation-caret-ink.pdf", 1, 3, "ink"),
        ("annots/annotation-choice-widget.pdf", 0, 5, ""),
        ("annots/annotation-fileattachment.pdf", 0, 1, ""),
        // The second text box has no text.
        ("annots/annotation-freetext.pdf", 1, 1, "textbox"),
        ("annots/annotation-highlight.pdf", 1, 1, "highlight"),
        (
            "annots/annotation-ink-without-appearance.pdf",
            6,
            0,
            "ink,ink,ink,ink,ink,ink",
        ),
        ("annots/annotation-line.pdf", 1, 1, "line"),
        ("annots/annotation-link-text-popup.pdf", 1, 2, "note"),
        ("annots/annotation-polyline-polygon.pdf", 2, 2, "ink,ink"),
        ("annots/annotation-square-circle.pdf", 2, 2, "ellipse,rect"),
        ("annots/annotation-squiggly.pdf", 1, 1, "squiggly"),
        ("annots/annotation-stamp.pdf", 0, 2, ""),
        ("annots/annotation-strikeout.pdf", 1, 1, "strikeout"),
        ("annots/annotation-text-widget.pdf", 0, 7, ""),
        ("annots/annotation-underline.pdf", 1, 1, "underline"),
        (
            "generated/annots_many.pdf",
            9,
            16,
            "ellipse,highlight,ink,line,note,rect,strikeout,textbox,underline",
        ),
    ];
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/pdf");
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let mut problems = Vec::new();
    for (index, (file, added, skipped, kinds)) in EXPECTED.iter().enumerate() {
        let source = corpus.join(file);
        if !source.is_file() {
            if file.starts_with("generated/") && !cfg!(target_os = "macos") {
                continue;
            }
            return Err(format!(
                "{} is missing: run scripts/fetch-corpus.sh",
                source.display()
            )
            .into());
        }
        let bytes = fs::read(&source)?;
        let name = format!("korpus-{index}.pdf");
        fs::write(fixture.root.join(&name), &bytes)?;
        let handle = markups.identify(&fixture.session, &name)?;
        let document = fixture.document(&name)?;
        let import = markups.import_pdf(&handle, &document)?;
        let mut shown: Vec<String> = markups
            .markups(&handle, &document)?
            .iter()
            .map(|m| m.kind.as_str().to_owned())
            .collect();
        shown.sort();
        let got = (import.added, import.skipped, shown.join(","));
        if got != (*added, *skipped, (*kinds).to_owned()) {
            problems.push(format!("{file}: got {got:?}"));
        }
        if import.hidden != import.added {
            problems.push(format!(
                "{file}: hidden {} of {}",
                import.hidden, import.added
            ));
        }
        if fs::read(fixture.root.join(&name))? != bytes {
            problems.push(format!("{file}: file changed"));
        }
        let again = markups.import_pdf(&handle, &fixture.document(&name)?)?;
        if again.added != 0 || again.known != *added {
            problems.push(format!("{file}: second reading {again:?}"));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n").into());
    }
    Ok(())
}

#[test]
fn two_halves_with_the_same_new_file_register_it_once() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(fixture.root.join("Notizen.pdf"), annots_pdf()?)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let left = markups.identify(&fixture.session, "Notizen.pdf")?;
    let right = markups.identify(&fixture.session, "Notizen.pdf")?;
    assert_eq!(right.status(), DocumentStatus::Unknown);
    let shown = fixture.document("Notizen.pdf")?;
    assert_eq!(counts(&markups.import_pdf(&left, &shown)?), (10, 0, 5, 10));
    let other = fixture.document("Notizen.pdf")?;
    // The other half renders first; its handle is still unknown.
    other.render_tile(&TileRequest {
        page: 0,
        x: 0,
        y: 0,
        width: 300,
        height: 200,
        scale: 1.0,
    })?;
    assert_eq!(counts(&markups.import_pdf(&right, &other)?), (0, 10, 5, 10));
    assert_eq!(right.status(), left.status());
    assert_eq!(markups.store.documents()?.len(), 1);
    assert_eq!(markups.markups(&right, &other)?.len(), 10);
    Ok(())
}

#[test]
fn a_copy_taken_over_in_two_halves_becomes_one_document() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#30D158")?;
    fs::copy(
        fixture.root.join("Skript.pdf"),
        fixture.root.join("Kopie.pdf"),
    )?;
    let left = markups.identify(&fixture.session, "Kopie.pdf")?;
    let right = markups.identify(&fixture.session, "Kopie.pdf")?;
    assert!(matches!(right.status(), DocumentStatus::Copy { .. }));
    markups.adopt_copy(&left)?;
    markups.adopt_copy(&right)?;
    assert_eq!(right.status(), left.status());
    assert_eq!(markups.store.documents()?.len(), 2);
    Ok(())
}

#[test]
fn an_annotation_too_large_for_the_log_stays_in_the_pdf() -> TestResult {
    let fixture = Fixture::new()?;
    // Ten strokes of 10,000 points far apart: as one log line above 1 MiB.
    let stroke = |n: usize| -> String {
        (0..10_000)
            .map(|i| {
                let k = n * 10_000 + i;
                format!("{}.37 {}.71", (k * 7919) % 290 + 5, (k * 104_729) % 190 + 5)
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let strokes: Vec<String> = (0..10).map(|n| format!("[{}]", stroke(n))).collect();
    let huge = format!(
        "<< /Type /Annot /Subtype /Ink /Rect [0 0 300 200] /InkList [{}] /C [0 0 0] >>",
        strokes.join(" ")
    );
    let square = "<< /Type /Annot /Subtype /Square /Rect [20 20 80 60] /C [0 1 0] >>";
    fs::write(
        fixture.root.join("Gross.pdf"),
        pdf_with_annots(&[&huge, square], None),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Gross.pdf")?;
    let document = fixture.document("Gross.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&handle, &document)?),
        (1, 0, 1, 1)
    );
    // Every later opening goes on past it.
    let reopened = fixture.document("Gross.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&handle, &reopened)?),
        (0, 1, 1, 1)
    );
    Ok(())
}

#[test]
fn refresh_counts_changes_and_logs_that_wait() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    assert_eq!(first.refresh()?, MarkupsRefreshed::default());

    let handle = second.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    second.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let refreshed = first.refresh()?;
    assert!(refreshed.changed > 0);
    assert_eq!((refreshed.evicted, refreshed.waiting), (0, 0));
    // Nothing new: an open document need not draw again (#35).
    assert_eq!(first.refresh()?.changed, 0);

    // A line of a third device that is still in transfer, without its line end.
    let folder = fixture
        .root
        .join("Amiscara Annotate/log/01937b00-0000-7000-8000-0000000000aa");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("2026-11.jsonl"), "{\"v\":1,\"seq\":1")?;
    let refreshed = first.refresh()?;
    assert_eq!(
        (refreshed.changed, refreshed.evicted, refreshed.waiting),
        (0, 0, 1)
    );
    Ok(())
}

/// Sets the format version in `library.json` of `fixture`, keeping its id.
fn set_library_format(fixture: &Fixture, v: u64) -> TestResult {
    let path = fixture.root.join(LIBRARY_FILE);
    let text = fs::read_to_string(&path)?;
    let value: Value = serde_json::from_str(text.lines().next().unwrap_or_default())?;
    let id = value["id"].as_str().ok_or("no id")?;
    fs::write(&path, format!("{{\"v\":{v},\"id\":\"{id}\"}}\n"))?;
    Ok(())
}

#[test]
fn a_library_in_a_newer_format_shows_its_markups_and_writes_nothing() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(fixture.root.join("Notizen.pdf"), annots_pdf()?)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let notes = markups.identify(&fixture.session, "Notizen.pdf")?;
    let notes_document = fixture.document("Notizen.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&notes, &notes_document)?),
        (10, 0, 5, 10)
    );
    assert_eq!(markups.sync_status()?.newer_format, None);
    drop(markups);
    // A PDF with an annotation that the library does not know yet, and a document whose
    // annotation of the PDF was never taken over.
    let square = "<< /Type /Annot /Subtype /Square /NM (neu-1) /Rect [20 20 80 60] >>";
    fs::write(
        fixture.root.join("Neu.pdf"),
        pdf_with_annots(&[square], None),
    )?;
    let circle = "<< /Type /Annot /Subtype /Circle /NM (alt-1) /Rect [20 20 80 60] >>";
    fs::write(
        fixture.root.join("Bekannt.pdf"),
        pdf_with_annots(&[circle], None),
    )?;
    let known = library(fixture.open(&device, "a-cache", false)?)?;
    let known_handle = known.identify(&fixture.session, "Bekannt.pdf")?;
    let known_document = fixture.document("Bekannt.pdf")?;
    let hallo = Selection {
        page: 0,
        start: 6,
        end: 10,
    };
    known.create(
        &known_handle,
        &known_document,
        hallo,
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    let known_doc = doc_of(&known_handle)?;
    drop(known);
    set_library_format(&fixture, 2)?;
    let sizes = fixture.sizes();

    let markups = library(fixture.open(&device, "a-cache", false)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(
        markups.markups(&handle, &document)?,
        vec![created.markup.clone()]
    );
    let again = markups.create(&handle, &document, WORD, StyleKind::Underline, "#FF453A");
    assert!(
        again.as_ref().is_err_and(MarkupError::is_read_only),
        "{again:?}"
    );
    let kept = markups.keep_orphan_as_note(&handle, &document, created.markup.id);
    assert!(
        kept.as_ref().is_err_and(MarkupError::is_read_only),
        "{kept:?}"
    );
    let colors = markups.set_colors(&defaults());
    assert!(
        colors.as_ref().is_err_and(MarkupError::is_read_only),
        "{colors:?}"
    );
    // What was taken over before stays hidden in the PDF; nothing new is taken over.
    let notes = markups.identify(&fixture.session, "Notizen.pdf")?;
    let reopened = fixture.document("Notizen.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&notes, &reopened)?),
        (0, 10, 5, 10)
    );
    let fresh = markups.identify(&fixture.session, "Neu.pdf")?;
    let fresh_document = fixture.document("Neu.pdf")?;
    assert_eq!(
        counts(&markups.import_pdf(&fresh, &fresh_document)?),
        (0, 0, 1, 0)
    );
    assert_eq!(fresh.status(), DocumentStatus::Unknown);
    let known_handle = markups.identify(&fixture.session, "Bekannt.pdf")?;
    assert_eq!(known_handle.status(), DocumentStatus::Document(known_doc));
    assert_eq!(
        counts(&markups.import_pdf(&known_handle, &known_document)?),
        (0, 0, 1, 0)
    );
    assert_eq!(markups.sync_status()?.newer_format, Some(2));
    markups.refresh()?;
    assert_eq!(fixture.sizes(), sizes);
    Ok(())
}

// Anchoring again in a new version of the file (#37).

/// The anchors of `doc` in the version `sha256`.
fn anchors_in(markups: &LibraryMarkups, doc: ObjectId, sha256: &str) -> Vec<Anchor> {
    markups
        .store
        .anchors(doc)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|state| serde_json::from_value::<Anchor>(Value::Object(state.fields()?)).ok())
        .filter(|anchor| anchor.sha256 == sha256)
        .collect()
}

#[test]
fn a_new_version_keeps_the_markups_that_are_found_again() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(!handle.is_new_version());
    let first = handle.facts().sha256.clone();
    let document = fixture.document("Skript.pdf")?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    // Nothing missing: one query, nothing written.
    let before = fixture.sizes();
    let same = markups.reanchor(&handle, &document)?;
    assert_eq!((same.total, same.found, same.anchored), (1, 1, 0));
    assert_eq!(fixture.sizes(), before);
    drop(document);

    // Another program writes the file anew, same PDF id, the word now on page 2.
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(
            &["Ganz anders", "Noch ein Wort hier"],
            Some(&[0xa1, 0x07]),
            None,
        ),
    )?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(handle.is_new_version());
    let doc = doc_of(&handle)?;
    let second = handle.facts().sha256.clone();
    let document = fixture.document("Skript.pdf")?;
    assert!(
        markups.markups(&handle, &document)?.is_empty(),
        "not on its page"
    );
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.total, result.found, result.anchored), (1, 1, 1));
    assert!(result.orphans.is_empty());
    assert!(result.new_version);
    assert_eq!((result.pages_before, result.pages_now), (Some(1), 2));
    let shown = markups.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (
            shown[0].id,
            shown[0].page,
            shown[0].chars,
            shown[0].quote.as_str()
        ),
        (created.markup.id, 1, [9, 13], "Wort")
    );
    let anchors = anchors_in(&markups, doc, &second);
    assert_eq!(anchors.len(), 1);
    assert_eq!(anchors[0].source, AnchorSource::Reanchored);
    // The document points to the new version and knows both.
    let row = markups.store.document(doc)?.ok_or("no document")?;
    assert_eq!(row.sha256, second);
    assert!(row.knows(&first) && row.knows(&second));
    // Known from now on, and a second run writes nothing.
    let again = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(!again.is_new_version());
    assert_eq!(again.status(), DocumentStatus::Document(doc));
    let before = fixture.sizes();
    let second_run = markups.reanchor(&again, &document)?;
    assert_eq!((second_run.found, second_run.anchored), (1, 0));
    assert_eq!(second_run.pages_before, None);
    assert_eq!(fixture.sizes(), before);
    Ok(())
}

#[test]
fn orphaned_markups_are_listed_and_can_be_placed_anew() -> TestResult {
    let fixture = Fixture::new()?;
    let old = text_pdf_with(
        &["Die Varianz der Differenz zweier Mittelwerte und ein Wort"],
        Some(&[0xb2, 0x01]),
        None,
    );
    fs::write(fixture.root.join("Statistik.pdf"), &old)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Statistik.pdf")?;
    let first = handle.facts().sha256.clone();
    let document = fixture.document("Statistik.pdf")?;
    let sentence = Selection {
        page: 0,
        start: 4,
        end: 44,
    };
    let varianz = markups.create(
        &handle,
        &document,
        sentence,
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    assert_eq!(
        varianz.markup.quote,
        "Varianz der Differenz zweier Mittelwerte"
    );
    let word = Selection {
        page: 0,
        start: 53,
        end: 57,
    };
    let wort = markups.create(&handle, &document, word, StyleKind::Underline, "#0A84FF")?;
    markups.set_note(wort.markup.id, Some("Wichtig"), &[])?;
    drop(document);

    fs::write(
        fixture.root.join("Statistik.pdf"),
        text_pdf_with(
            &["Die Varianz der Differenzen zweier Mittelwerte und kein Satz"],
            Some(&[0xb2, 0x01]),
            None,
        ),
    )?;
    let handle = markups.identify(&fixture.session, "Statistik.pdf")?;
    let doc = doc_of(&handle)?;
    let second = handle.facts().sha256.clone();
    let document = fixture.document("Statistik.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.total, result.found, result.anchored), (2, 0, 0));
    let mut orphans = result.orphans.clone();
    orphans.sort_by_key(|orphan| orphan.id != varianz.markup.id);
    assert_eq!(orphans.len(), 2);
    let suggestion = orphans[0].suggestion.clone().ok_or("no suggestion")?;
    assert_eq!(
        suggestion.text,
        "Varianz der Differenzen zweier Mittelwerte"
    );
    assert!(suggestion.similarity >= annotate_anchor::SIMILAR_MIN);
    assert_eq!(orphans[0].reason, OrphanReason::NotFound);
    assert_eq!(
        (orphans[1].id, orphans[1].quote.as_deref(), orphans[1].note),
        (wort.markup.id, Some("Wort"), true)
    );
    assert_eq!(orphans[1].suggestion, None);
    // None found: the document does not take the version, so no other file with the same
    // PDF id can take it over.
    let row = markups.store.document(doc)?.ok_or("no document")?;
    assert!(!row.knows(&second));
    assert!(markups.markups(&handle, &document)?.is_empty());

    // Taking the suggestion: quote and page become the new text, no step to take back.
    let placed = markups.place_orphan(
        &handle,
        &document,
        varianz.markup.id,
        Selection {
            page: suggestion.page,
            start: suggestion.chars[0],
            end: suggestion.chars[1],
        },
    )?;
    assert_eq!(placed.undo, None);
    let shown = markups.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].quote, "Varianz der Differenzen zweier Mittelwerte");
    let anchors = anchors_in(&markups, doc, &second);
    assert_eq!(anchors.len(), 1);
    assert_eq!(anchors[0].source, AnchorSource::Reanchored);
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.total, result.found), (2, 1));
    assert_eq!(result.orphans.len(), 1);
    assert_eq!(result.orphans[0].id, wort.markup.id);
    // Now one is found: the document takes the version.
    let row = markups.store.document(doc)?.ok_or("no document")?;
    assert!(row.knows(&second) && row.knows(&first));
    // Only markups on text of a document can be placed.
    assert_eq!(
        markups.place_orphan(&handle, &document, new_id(), sentence),
        Err(MarkupError::UnknownMarkup)
    );
    drop(document);

    // The old version keeps the old place, though the quote names the new text.
    fs::write(fixture.root.join("Statistik.pdf"), &old)?;
    let handle = markups.identify(&fixture.session, "Statistik.pdf")?;
    assert!(!handle.is_new_version());
    let document = fixture.document("Statistik.pdf")?;
    let before = fixture.sizes();
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.found, result.anchored), (2, 0));
    assert_eq!(fixture.sizes(), before, "known versions write nothing");
    let shown = markups.markups(&handle, &document)?;
    let old_place = shown
        .iter()
        .find(|markup| markup.id == varianz.markup.id)
        .ok_or("old place")?;
    assert_eq!(old_place.chars, [4, 44]);

    // Computed by another engine version, the old anchor no longer finds the new quote:
    // the markup is orphaned there instead of vanishing.
    let mut other = anchors_in(&markups, doc, &first)
        .into_iter()
        .find(|anchor| anchor.annotation == varianz.markup.id)
        .ok_or("old anchor")?;
    other.engine = "chromium/1".into();
    markups.store.write(Change {
        op: Op::Put,
        t: ObjectType::Anchor,
        id: other.object_id(),
        doc: Some(doc),
        base: None,
        data: Some(to_map(&other)?),
    })?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.total, result.found), (2, 1));
    assert_eq!(result.orphans.len(), 1);
    assert_eq!(result.orphans[0].id, varianz.markup.id);
    assert!(result.orphans[0].suggestion.is_some());
    Ok(())
}

#[test]
fn an_orphan_is_kept_as_a_note_and_taken_back() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Statistik.pdf"),
        text_pdf_with(
            &["Die Varianz der Differenz zweier Mittelwerte und ein Wort"],
            Some(&[0xb3, 0x01]),
            None,
        ),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Statistik.pdf")?;
    let first = handle.facts().sha256.clone();
    let document = fixture.document("Statistik.pdf")?;
    let varianz = markups.create(
        &handle,
        &document,
        Selection {
            page: 0,
            start: 4,
            end: 44,
        },
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    let wort = markups.create(
        &handle,
        &document,
        Selection {
            page: 0,
            start: 53,
            end: 57,
        },
        StyleKind::Underline,
        "#0A84FF",
    )?;
    markups.set_note(wort.markup.id, Some("Wichtig"), &[])?;
    markups.add_tag(wort.markup.id, "statistik")?;
    let note = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 50.0, y: 60.0 },
        "#FFD60A",
        Some("Frei"),
        None,
    )?;
    let doc = doc_of(&handle)?;
    let old_anchor = anchors_in(&markups, doc, &first)
        .into_iter()
        .find(|anchor| anchor.annotation == wort.markup.id)
        .ok_or("no anchor")?;
    drop(document);

    fs::write(
        fixture.root.join("Statistik.pdf"),
        text_pdf_with(
            &["Ganz anderer Text auf der Seite"],
            Some(&[0xb3, 0x01]),
            None,
        ),
    )?;
    let handle = markups.identify(&fixture.session, "Statistik.pdf")?;
    let document = fixture.document("Statistik.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.total, result.found), (2, 0));
    assert_eq!(result.orphans.len(), 2);

    // The markup becomes a note beside the end of its old place, with quote and note.
    let kept = markups.keep_orphan_as_note(&handle, &document, wort.markup.id)?;
    let step = kept.undo.clone();
    assert!(step.is_some(), "a step to take back");
    let frame = document.page_text(0)?.frame;
    let quad = old_anchor.quads.last().ok_or("no quad")?;
    let (x, y) = frame.to_display(quad[2] as f32, quad[3] as f32);
    let expected = ShapeGeometry::Point { x: x + 9.0, y }.to_pdf(&frame);
    let shown = markups.markups(&handle, &document)?;
    let shown_note = shown
        .iter()
        .find(|markup| markup.id == wort.markup.id)
        .ok_or("no note 1")?;
    assert_eq!(shown_note.kind, StyleKind::Note);
    assert_eq!(shown_note.color, "#0A84FF");
    assert_eq!(shown_note.page, 0);
    assert_eq!(shown_note.opacity, 1.0);
    assert_eq!(shown_note.tags, vec!["statistik".to_owned()]);
    assert_eq!(shown_note.note.as_deref(), Some("> Wort\n\nWichtig"));
    assert_eq!(
        shown_note.geometry,
        ShapeGeometry::from_pdf(&expected, &frame)
    );
    let (annotation, _, _) = markups.annotation(wort.markup.id)?;
    assert_eq!(annotation.motivation, Motivation::Commenting);
    assert_eq!(annotation.geometry, Some(expected));
    assert_eq!(annotation.created, wort.markup.time);
    assert!(annotation.style.width.is_none() && annotation.style.font_size.is_none());
    assert!(
        annotation
            .target
            .selector
            .as_deref()
            .unwrap_or_default()
            .iter()
            .all(|selector| !matches!(selector, Selector::TextQuote(_))),
        "the quote leaves the target"
    );
    assert_eq!(shapes::annotation_page(&annotation), Some(0));
    // The anchors stay; it is no longer orphaned and no markup on text.
    assert_eq!(anchors_in(&markups, doc, &first).len(), 2);
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!(result.total, 1);
    assert_eq!(
        result
            .orphans
            .iter()
            .map(|orphan| orphan.id)
            .collect::<Vec<_>>(),
        vec![varianz.markup.id]
    );
    // Only orphaned markups on text become notes.
    assert_eq!(
        markups.keep_orphan_as_note(&handle, &document, wort.markup.id),
        Err(MarkupError::UnknownMarkup)
    );
    assert_eq!(
        markups.keep_orphan_as_note(&handle, &document, note.markup.id),
        Err(MarkupError::UnknownMarkup)
    );

    // Taken back, it is orphaned again; taken back again, a note again.
    let redo = undo(&markups, step)?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!(result.total, 2);
    assert_eq!(result.orphans.len(), 2);
    let (annotation, _, _) = markups.annotation(wort.markup.id)?;
    assert_eq!(annotation.style.kind, StyleKind::Underline);
    assert_eq!(annotation.geometry, None);
    assert!(
        markups
            .markups(&handle, &document)?
            .iter()
            .all(|markup| markup.id != wort.markup.id)
    );
    undo(&markups, Some(redo))?;
    assert_eq!(markups.reanchor(&handle, &document)?.total, 1);

    // Without a note only the quote.
    markups.keep_orphan_as_note(&handle, &document, varianz.markup.id)?;
    let shown = markups.markups(&handle, &document)?;
    let kept = shown
        .iter()
        .find(|markup| markup.id == varianz.markup.id)
        .ok_or("no note 2")?;
    assert_eq!(
        kept.note.as_deref(),
        Some("> Varianz der Differenz zweier Mittelwerte")
    );

    // A device that did not know the change colors the markup: its kind comes back, and
    // it still shows as a note, whose color can change again.
    let mut style = Map::new();
    style.insert("kind".into(), Value::from("underline"));
    style.insert("color".into(), Value::from("#FF453A"));
    let mut data = Map::new();
    data.insert("aa:style".into(), Value::Object(style));
    markups.store.write(Change {
        op: Op::Patch,
        t: ObjectType::Annotation,
        id: wort.markup.id,
        doc: Some(doc),
        base: None,
        data: Some(data),
    })?;
    let shown = markups.markups(&handle, &document)?;
    let colored = shown
        .iter()
        .find(|markup| markup.id == wort.markup.id)
        .ok_or("no note 3")?;
    assert_eq!(
        (
            colored.kind.clone(),
            colored.color.as_str(),
            colored.opacity
        ),
        (StyleKind::Note, "#FF453A", 1.0)
    );
    let moved = ShapeGeometry::Point { x: 70.0, y: 80.0 };
    markups.set_geometry(wort.markup.id, &document, moved)?;
    markups.set_style(wort.markup.id, StyleKind::Note, "#30D158")?;
    let (annotation, _, _) = markups.annotation(wort.markup.id)?;
    assert_eq!(annotation.style.kind, StyleKind::Note);
    assert_eq!(annotation.geometry, Some(moved.to_pdf(&frame)));
    Ok(())
}

#[test]
fn an_orphan_is_kept_on_the_page_the_list_names() -> TestResult {
    let fixture = Fixture::new()?;
    let pdf = |pages: &[&str]| text_pdf_with(pages, Some(&[0xb5, 0x01]), None);
    fs::write(
        fixture.root.join("Skript.pdf"),
        pdf(&["Erste", "Alpha Wort hier"]),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let first = handle.facts().sha256.clone();
    let document = fixture.document("Skript.pdf")?;
    let selection = |start, end| Selection {
        page: 1,
        start,
        end,
    };
    markups.create(
        &handle,
        &document,
        selection(0, 5),
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    let wort = markups.create(
        &handle,
        &document,
        selection(6, 10),
        StyleKind::Highlight,
        "#0A84FF",
    )?;
    let doc = doc_of(&handle)?;
    drop(document);

    // The word further right on the same page: both are found again there.
    fs::write(
        fixture.root.join("Skript.pdf"),
        pdf(&["Erste", "Ganz vorn Alpha Wort hier"]),
    )?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let second = handle.facts().sha256.clone();
    let document = fixture.document("Skript.pdf")?;
    assert_eq!(markups.reanchor(&handle, &document)?.anchored, 2);
    let corner = |sha256: &str| -> Result<(f64, f64), Box<dyn Error>> {
        let anchor = anchors_in(&markups, doc, sha256)
            .into_iter()
            .find(|anchor| anchor.annotation == wort.markup.id)
            .ok_or("no anchor")?;
        let quad = anchor.quads.last().ok_or("no quad")?;
        Ok((quad[2], quad[3]))
    };
    let (x, y) = corner(&second)?;
    assert_ne!(corner(&first)?.0, x, "the word moved");
    drop(document);

    // The word is gone; the other is found, so the document takes this version at once.
    fs::write(
        fixture.root.join("Skript.pdf"),
        pdf(&["Erste", "Ganz vorn Alpha kein hier"]),
    )?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!(result.orphans.len(), 1);
    assert_eq!(result.orphans[0].page, 1);
    markups.keep_orphan_as_note(&handle, &document, wort.markup.id)?;
    let shown = markups.markups(&handle, &document)?;
    let note = shown
        .iter()
        .find(|markup| markup.id == wort.markup.id)
        .ok_or("no note")?;
    // Beside the place the version before showed, not the one of the first version.
    assert_eq!(note.page, 1);
    let frame = document.page_text(1)?.frame;
    let (dx, dy) = frame.to_display(x as f32, y as f32);
    let expected = ShapeGeometry::Point { x: dx + 9.0, y: dy }.to_pdf(&frame);
    assert_eq!(note.geometry, ShapeGeometry::from_pdf(&expected, &frame));
    Ok(())
}

#[test]
fn an_orphan_on_a_page_the_version_lacks_is_kept_on_the_last_page() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(
            &["Erste Seite", "Ein Wort auf der zweiten"],
            Some(&[0xb4, 0x01]),
            None,
        ),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let wort = markups.create(
        &handle,
        &document,
        Selection {
            page: 1,
            start: 4,
            end: 8,
        },
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    drop(document);
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(&["Nur noch eine Seite"], Some(&[0xb4, 0x01]), None),
    )?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!(result.orphans.len(), 1);
    assert_eq!(result.orphans[0].page, 1);
    markups.keep_orphan_as_note(&handle, &document, wort.markup.id)?;
    let shown = markups.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    // No old place on the last page: near its top left corner.
    let frame = document.page_text(0)?.frame;
    let corner = ShapeGeometry::Point { x: 32.0, y: 32.0 }.to_pdf(&frame);
    assert_eq!(
        (shown[0].page, shown[0].geometry),
        (0, ShapeGeometry::from_pdf(&corner, &frame))
    );
    assert_eq!(shown[0].note.as_deref(), Some("> Wort"));
    Ok(())
}

#[test]
fn a_document_without_markups_on_text_takes_no_new_version() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(
            &["Ein Wort hier", "Zweite Seite"],
            Some(&[0xa1, 0x07]),
            None,
        ),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create_shape(
        &handle,
        &document,
        1,
        StyleKind::Note,
        ShapeGeometry::Point { x: 50.0, y: 60.0 },
        "#30D158",
        Some("Auf Seite 2"),
        None,
    )?;
    drop(document);
    // Another file with the same PDF id (a template) at the place of the document.
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(&["Ganz etwas anderes"], Some(&[0xa1, 0x07]), None),
    )?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let doc = doc_of(&handle)?;
    let document = fixture.document("Skript.pdf")?;
    let before = fixture.sizes();
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!(
        (result.total, result.found, result.orphans.len()),
        (0, 0, 1)
    );
    assert_eq!(fixture.sizes(), before, "the document takes no new version");
    let row = markups.store.document(doc)?.ok_or("no document")?;
    assert!(!row.knows(&handle.facts().sha256));
    assert!(
        markups
            .identify(&fixture.session, "Skript.pdf")?
            .is_new_version()
    );
    Ok(())
}

#[test]
fn going_back_to_a_known_version_writes_nothing() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    drop(document);
    let versions = [
        text_pdf_with(&["Vorher ein Wort hier"], Some(&[0xa1, 0x07]), None),
        text_pdf_with(&["Ganz vorher ein Wort hier"], Some(&[0xa1, 0x07]), None),
    ];
    for bytes in &versions {
        fs::write(fixture.root.join("Skript.pdf"), bytes)?;
        let handle = markups.identify(&fixture.session, "Skript.pdf")?;
        assert!(handle.is_new_version());
        let document = fixture.document("Skript.pdf")?;
        assert_eq!(markups.reanchor(&handle, &document)?.anchored, 1);
    }
    // Back to the second version (V3, then V2), then to the first one: all known.
    for bytes in [
        &versions[0],
        &text_pdf_with(&["Ein Wort hier"], Some(&[0xa1, 0x07]), None),
    ] {
        fs::write(fixture.root.join("Skript.pdf"), bytes)?;
        let handle = markups.identify(&fixture.session, "Skript.pdf")?;
        assert!(!handle.is_new_version());
        let document = fixture.document("Skript.pdf")?;
        let before = fixture.sizes();
        let result = markups.reanchor(&handle, &document)?;
        assert_eq!((result.found, result.anchored), (1, 0));
        assert_eq!(fixture.sizes(), before);
        assert_eq!(markups.markups(&handle, &document)?.len(), 1);
    }
    Ok(())
}

#[test]
fn a_read_only_library_anchors_again_without_writing() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    drop((markups, document));
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(
            &["Ganz anders", "Noch ein Wort hier"],
            Some(&[0xa1, 0x07]),
            None,
        ),
    )?;
    set_library_format(&fixture, 2)?;
    let sizes = fixture.sizes();
    let markups = library(fixture.open(&device, "a-cache", false)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.found, result.anchored), (1, 1));
    let shown = markups.markups(&handle, &document)?;
    assert_eq!((shown.len(), shown[0].page), (1, 1));
    // A second run keeps what it computed.
    assert_eq!(markups.reanchor(&handle, &document)?.found, 1);
    assert_eq!(fixture.sizes(), sizes, "nothing written");
    Ok(())
}

#[test]
fn markups_on_pages_the_version_lacks_are_orphaned() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(
            &["Ein Wort hier", "Zweite Seite"],
            Some(&[0xa1, 0x07]),
            None,
        ),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let note = markups.create_shape(
        &handle,
        &document,
        1,
        StyleKind::Note,
        ShapeGeometry::Point { x: 50.0, y: 60.0 },
        "#30D158",
        Some("Auf Seite 2"),
        None,
    )?;
    drop(document);
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(&["Ein Wort hier und mehr"], Some(&[0xa1, 0x07]), None),
    )?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.total, result.found), (1, 1));
    assert_eq!(result.orphans.len(), 1);
    let orphan = &result.orphans[0];
    assert_eq!(
        (
            orphan.id,
            orphan.reason,
            orphan.page,
            orphan.quote.as_deref()
        ),
        (note.markup.id, OrphanReason::PageMissing, 1, None)
    );
    assert!(orphan.note);
    assert_eq!(
        markups.place_orphan(&handle, &document, note.markup.id, WORD),
        Err(MarkupError::UnknownMarkup)
    );
    Ok(())
}

#[test]
fn a_single_file_keeps_its_markups_in_the_data_folder() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    // The store of single files: `single/` in the data folder of the app (#164).
    let single = fixture.dir.0.join("a").join("single");
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&single));
    let markups = library(device.open_library(
        files,
        &fixture.dir.0.join("a-cache-single"),
        true,
        &defaults(),
    )?)?;
    let downloads = fixture.dir.0.join("Downloads");
    fs::create_dir_all(&downloads)?;
    fs::copy(
        fixture.root.join("Skript.pdf"),
        downloads.join("Skript.pdf"),
    )?;
    let folder = FsFiles::new(&downloads);
    let handle = markups.identify_single(&fixture.session, &folder, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Unknown);
    let document = fixture.session.open(&downloads.join("Skript.pdf"), None)?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    // A single file is no file of the store it writes to: embedded only into a copy (#47).
    assert!(matches!(
        markups.embed_original(&handle, &document),
        Err(MarkupError::Invalid(_))
    ));
    assert!(matches!(
        markups.undo_embedding(&handle),
        Err(MarkupError::Invalid(_))
    ));
    assert!(single.join("Amiscara Annotate/library.json").exists());
    let row = markups.store.document(doc)?.ok_or("no document")?;
    assert_eq!(row.path, "Skript.pdf", "the name alone");
    assert_eq!(
        fs::read_dir(&downloads)?.count(),
        1,
        "nothing next to the file"
    );
    drop(document);

    // Renamed outside the app: the same document, under its new name.
    fs::rename(
        downloads.join("Skript.pdf"),
        downloads.join("Skript (1).pdf"),
    )?;
    let renamed = markups.identify_single(&fixture.session, &folder, "Skript (1).pdf")?;
    assert_eq!(renamed.status(), DocumentStatus::Document(doc));
    let row = markups.store.document(doc)?.ok_or("no document")?;
    assert_eq!(row.path, "Skript (1).pdf");
    let document = fixture
        .session
        .open(&downloads.join("Skript (1).pdf"), None)?;
    let shown = markups.markups(&renamed, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id, created.markup.id);
    // Another file of the same name is no version of it.
    fs::write(
        downloads.join("Skript (1).pdf"),
        text_pdf_with(&["Etwas ganz anderes"], None, None),
    )?;
    let other = markups.identify_single(&fixture.session, &folder, "Skript (1).pdf")?;
    assert_eq!(other.status(), DocumentStatus::Unknown);
    Ok(())
}

#[test]
fn of_several_documents_the_user_chooses_one() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let original = doc_of(&handle)?;
    drop(document);
    // A copy taken over: two documents with the same PDF id.
    fs::copy(
        fixture.root.join("Skript.pdf"),
        fixture.root.join("Kopie.pdf"),
    )?;
    let copy = markups.identify(&fixture.session, "Kopie.pdf")?;
    markups.adopt_copy(&copy)?;
    let copy = doc_of(&copy)?;
    // The original goes, and a changed version of it turns up elsewhere.
    fs::remove_file(fixture.root.join("Skript.pdf"))?;
    let changed = text_pdf_with(&["Noch ein Wort hier"], Some(&[0xa1, 0x07]), None);
    fs::write(fixture.root.join("Neu.pdf"), &changed)?;
    let handle = markups.identify(&fixture.session, "Neu.pdf")?;
    let mut both = vec![original, copy];
    both.sort();
    assert_eq!(
        handle.status(),
        DocumentStatus::Ambiguous {
            candidates: both.clone()
        }
    );
    let candidates = markups.candidates(&handle)?;
    assert_eq!(
        candidates
            .iter()
            .map(|c| (c.doc, c.path.as_str(), c.pages, c.annotations, c.present))
            .collect::<Vec<_>>(),
        both.iter()
            .map(|doc| if *doc == original {
                (original, "Skript.pdf", Some(1), 1, false)
            } else {
                (copy, "Kopie.pdf", Some(1), 1, true)
            })
            .collect::<Vec<_>>()
    );
    // Nothing chosen is written; no candidate is refused.
    let before = fixture.sizes();
    assert!(matches!(
        markups.choose(&handle, Some(new_id())),
        Err(MarkupError::Invalid(_))
    ));
    // The copy still lies at its path: the file is a copy of it, nothing written.
    assert_eq!(
        markups.choose(&handle, Some(copy))?,
        DocumentStatus::Copy { original: copy }
    );
    assert_eq!(fixture.sizes(), before);
    assert!(markups.candidates(&handle)?.is_empty());

    // A third file chosen as a document of its own is one at once.
    fs::write(
        fixture.root.join("Dritte.pdf"),
        text_pdf_with(&["Ganz anders hier"], Some(&[0xa1, 0x07]), None),
    )?;
    let third = markups.identify(&fixture.session, "Dritte.pdf")?;
    assert!(matches!(third.status(), DocumentStatus::Ambiguous { .. }));
    let DocumentStatus::Document(own) = markups.choose(&third, None)? else {
        return Err("no document".into());
    };
    assert!(own != original && own != copy);
    assert_eq!(
        markups.identify(&fixture.session, "Dritte.pdf")?.status(),
        DocumentStatus::Document(own)
    );

    // The missing original chosen: the file is its new version, for every device.
    let handle = markups.identify(&fixture.session, "Neu.pdf")?;
    assert!(!handle.is_new_version());
    assert_eq!(
        markups.choose(&handle, Some(original))?,
        DocumentStatus::Document(original)
    );
    assert!(handle.is_new_version());
    let row = markups.store.document(original)?.ok_or("no document")?;
    assert_eq!(
        (row.path.as_str(), row.sha256.as_str()),
        ("Neu.pdf", handle.facts().sha256.as_str())
    );
    let document = fixture.document("Neu.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.total, result.found, result.anchored), (1, 1, 1));
    assert!(result.new_version);
    assert_eq!((result.pages_before, result.pages_now), (Some(1), 1));
    assert_eq!(markups.markups(&handle, &document)?.len(), 1);
    // A second choice changes nothing, and the file is known from now on.
    let before = fixture.sizes();
    assert_eq!(
        markups.choose(&handle, None)?,
        DocumentStatus::Document(original)
    );
    assert_eq!(fixture.sizes(), before);
    assert_eq!(
        markups.identify(&fixture.session, "Neu.pdf")?.status(),
        DocumentStatus::Document(original)
    );
    Ok(())
}

#[test]
fn a_document_at_the_path_of_the_file_is_no_original_elsewhere() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    // Two devices took up two versions of `Skript.pdf` offline: two documents at one path.
    let version = |sha: &str| DocumentFacts {
        path: "Skript.pdf".into(),
        sha256: sha.into(),
        size: 100,
        pages: 1,
        pdfid: Some("a107".into()),
        fingerprint: None,
        embedded: None,
        content_base: None,
    };
    let one = markups.store.register(&version(&"1".repeat(64)))?;
    let two = markups.store.register(&version(&"2".repeat(64)))?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(matches!(handle.status(), DocumentStatus::Ambiguous { .. }));
    let candidates = markups.candidates(&handle)?;
    assert_eq!(candidates.len(), 2);
    assert!(
        candidates.iter().all(|candidate| !candidate.present),
        "the file itself is no original elsewhere"
    );
    // The same file in a second half, still ambiguous there.
    let other_half = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(
        markups.choose(&handle, Some(one))?,
        DocumentStatus::Document(one)
    );
    assert_ne!(one, two);
    // Choosing another document there takes the one already chosen and writes nothing.
    let before = fixture.sizes();
    assert_eq!(
        markups.choose(&other_half, Some(two))?,
        DocumentStatus::Document(one)
    );
    assert_eq!(fixture.sizes(), before);
    assert_eq!(
        markups.identify(&fixture.session, "Skript.pdf")?.status(),
        DocumentStatus::Document(one)
    );
    Ok(())
}

#[test]
fn a_single_file_is_named_without_a_folder() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let folder = FsFiles::new(&fixture.root);
    for name in [
        "",
        "..",
        "Unterordner/a.pdf",
        "../library/Skript.pdf",
        "a\\b.pdf",
    ] {
        assert!(
            matches!(
                markups.identify_single(&fixture.session, &folder, name),
                Err(MarkupError::Invalid(_))
            ),
            "{name:?}"
        );
    }
    Ok(())
}

#[test]
fn a_chosen_document_is_anchored_from_the_version_it_pointed_to() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(&["Ganz anders", "Ein Wort hier"], Some(&[0xa1, 0x07]), None),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let word = Selection {
        page: 1,
        start: 4,
        end: 8,
    };
    markups.create(&handle, &document, word, StyleKind::Highlight, "#FFD60A")?;
    let original = doc_of(&handle)?;
    drop(document);
    // A new version with the word on the first page: the document points to it.
    fs::write(
        fixture.root.join("Skript.pdf"),
        text_pdf_with(&["Ein Wort hier"], Some(&[0xa1, 0x07]), None),
    )?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    assert_eq!(markups.reanchor(&handle, &document)?.anchored, 1);
    drop(document);
    // A copy taken over, the original gone, and a version with the word on both pages.
    fs::copy(
        fixture.root.join("Skript.pdf"),
        fixture.root.join("Kopie.pdf"),
    )?;
    let copy = markups.identify(&fixture.session, "Kopie.pdf")?;
    markups.adopt_copy(&copy)?;
    fs::remove_file(fixture.root.join("Skript.pdf"))?;
    fs::write(
        fixture.root.join("Neu.pdf"),
        text_pdf_with(
            &["Ein Wort hier", "Ein Wort hier"],
            Some(&[0xa1, 0x07]),
            None,
        ),
    )?;
    let handle = markups.identify(&fixture.session, "Neu.pdf")?;
    assert_eq!(
        markups.choose(&handle, Some(original))?,
        DocumentStatus::Document(original)
    );
    let document = fixture.document("Neu.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!((result.found, result.anchored), (1, 1));
    assert_eq!(result.pages_before, Some(1));
    // From the page of the version it pointed to (the first), not of its page selector.
    let shown = markups.markups(&handle, &document)?;
    assert_eq!((shown.len(), shown[0].page), (1, 0));
    Ok(())
}

#[test]
fn a_choice_in_a_read_only_library_holds_for_the_handle_only() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let version = |sha: &str| DocumentFacts {
        path: "Skript.pdf".into(),
        sha256: sha.into(),
        size: 100,
        pages: 1,
        pdfid: Some("a107".into()),
        fingerprint: None,
        embedded: None,
        content_base: None,
    };
    let one = markups.store.register(&version(&"1".repeat(64)))?;
    markups.store.register(&version(&"2".repeat(64)))?;
    drop(markups);
    set_library_format(&fixture, 2)?;
    let sizes = fixture.sizes();
    let markups = library(fixture.open(&device, "a-cache", false)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(matches!(handle.status(), DocumentStatus::Ambiguous { .. }));
    assert_eq!(
        markups.choose(&handle, Some(one))?,
        DocumentStatus::Document(one)
    );
    assert_eq!(fixture.sizes(), sizes, "nothing written");
    assert!(matches!(
        markups.identify(&fixture.session, "Skript.pdf")?.status(),
        DocumentStatus::Ambiguous { .. }
    ));
    Ok(())
}

#[test]
fn an_ambiguous_single_file_takes_the_chosen_document_by_its_name() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let single = fixture.dir.0.join("a").join("single");
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&single));
    let markups = library(device.open_library(
        files,
        &fixture.dir.0.join("a-cache-single"),
        true,
        &defaults(),
    )?)?;
    let downloads = fixture.dir.0.join("Downloads");
    fs::create_dir_all(&downloads)?;
    fs::write(
        downloads.join("Blatt.pdf"),
        text_pdf_with(
            &[&"Aufgabe eins ".repeat(60), "Seite 2", "Seite 3"],
            Some(&[0xa1, 0x07]),
            None,
        ),
    )?;
    let folder = FsFiles::new(&downloads);
    let fingerprint = fixture
        .session
        .document_facts(&folder, "Blatt.pdf")?
        .fingerprint;
    assert!(fingerprint.is_some());
    // Two single documents with the fingerprint of the file (the PDF id alone would not
    // count, #164).
    let week = |name: &str, sha: &str| DocumentFacts {
        path: name.into(),
        sha256: sha.into(),
        size: 100,
        pages: 3,
        pdfid: Some("a107".into()),
        fingerprint: fingerprint.clone(),
        embedded: None,
        content_base: None,
    };
    let first = markups
        .store
        .register(&week("Blatt Woche 1.pdf", &"1".repeat(64)))?;
    markups
        .store
        .register(&week("Blatt Woche 2.pdf", &"2".repeat(64)))?;
    let handle = markups.identify_single(&fixture.session, &folder, "Blatt.pdf")?;
    assert!(
        matches!(handle.status(), DocumentStatus::Ambiguous { .. }),
        "the name decides nothing"
    );
    let candidates = markups.candidates(&handle)?;
    assert_eq!(candidates.len(), 2);
    assert!(candidates.iter().all(|candidate| !candidate.present));
    assert_eq!(
        markups.choose(&handle, Some(first))?,
        DocumentStatus::Document(first)
    );
    let row = markups.store.document(first)?.ok_or("no document")?;
    assert_eq!(
        (row.path.as_str(), row.sha256.as_str()),
        ("Blatt.pdf", handle.facts().sha256.as_str())
    );
    assert_eq!(
        markups
            .identify_single(&fixture.session, &folder, "Blatt.pdf")?
            .status(),
        DocumentStatus::Document(first)
    );
    Ok(())
}

#[test]
fn two_single_sheets_from_one_template_keep_their_own_markups() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let single = fixture.dir.0.join("a").join("single");
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&single));
    let markups = library(device.open_library(
        files,
        &fixture.dir.0.join("a-cache-single"),
        true,
        &defaults(),
    )?)?;
    let downloads = fixture.dir.0.join("Downloads");
    fs::create_dir_all(&downloads)?;
    let folder = FsFiles::new(&downloads);
    // Two sheets from one template: the same PDF id, text enough for a fingerprint each.
    let first = "Aufgabe eins ".repeat(60);
    let second = "Aufgabe zwei ".repeat(60);
    let template = Some(&[0xa1, 0x07][..]);
    fs::write(
        downloads.join("Blatt.pdf"),
        text_pdf_with(&[&first, "Seite 2", "Seite 3"], template, None),
    )?;
    let handle = markups.identify_single(&fixture.session, &folder, "Blatt.pdf")?;
    let document = fixture.session.open(&downloads.join("Blatt.pdf"), None)?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let week = doc_of(&handle)?;
    drop(document);

    // The second sheet under another name and under the same one: unknown, no markups.
    for name in ["Blatt (1).pdf", "Blatt.pdf"] {
        fs::write(
            downloads.join(name),
            text_pdf_with(&[&second, "Seite 2", "Seite 3"], template, None),
        )?;
        let other = markups.identify_single(&fixture.session, &folder, name)?;
        assert_eq!(other.status(), DocumentStatus::Unknown, "{name}");
        let document = fixture.session.open(&downloads.join(name), None)?;
        assert!(markups.markups(&other, &document)?.is_empty(), "{name}");
    }

    // A changed first sheet (a fourth page, beyond the fingerprint) is its new version.
    fs::write(
        downloads.join("Blatt.pdf"),
        text_pdf_with(&[&first, "Seite 2", "Seite 3", "Loesungen"], template, None),
    )?;
    let changed = markups.identify_single(&fixture.session, &folder, "Blatt.pdf")?;
    assert_eq!(changed.status(), DocumentStatus::Document(week));
    let document = fixture.session.open(&downloads.join("Blatt.pdf"), None)?;
    assert_eq!(markups.markups(&changed, &document)?.len(), 1);
    drop(document);

    // The second sheet marked as well: a third one is unknown, not ambiguous between them.
    fs::write(
        downloads.join("Blatt (2).pdf"),
        text_pdf_with(&[&second, "Seite 2", "Seite 3"], template, None),
    )?;
    let handle = markups.identify_single(&fixture.session, &folder, "Blatt (2).pdf")?;
    let document = fixture
        .session
        .open(&downloads.join("Blatt (2).pdf"), None)?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    assert_ne!(doc_of(&handle)?, week);
    drop(document);
    let third = "Aufgabe drei ".repeat(60);
    fs::write(
        downloads.join("Blatt (3).pdf"),
        text_pdf_with(&[&third, "Seite 2", "Seite 3"], template, None),
    )?;
    let other = markups.identify_single(&fixture.session, &folder, "Blatt (3).pdf")?;
    assert_eq!(other.status(), DocumentStatus::Unknown);
    let document = fixture
        .session
        .open(&downloads.join("Blatt (3).pdf"), None)?;
    assert!(markups.markups(&other, &document)?.is_empty());
    Ok(())
}

#[test]
fn a_candidate_gone_in_the_meantime_cannot_be_chosen() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let version = |sha: &str| DocumentFacts {
        path: "Skript.pdf".into(),
        sha256: sha.into(),
        size: 100,
        pages: 1,
        pdfid: Some("a107".into()),
        fingerprint: None,
        embedded: None,
        content_base: None,
    };
    let one = markups.store.register(&version(&"1".repeat(64)))?;
    let two = markups.store.register(&version(&"2".repeat(64)))?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(matches!(handle.status(), DocumentStatus::Ambiguous { .. }));
    // Another device moves it to the trash while the choice is open.
    markups.store.delete(ObjectType::Document, two, None)?;
    let before = fixture.sizes();
    assert!(matches!(
        markups.choose(&handle, Some(two)),
        Err(MarkupError::Invalid(_))
    ));
    assert_eq!(fixture.sizes(), before, "nothing written");
    assert!(matches!(handle.status(), DocumentStatus::Ambiguous { .. }));
    assert_eq!(
        markups
            .candidates(&handle)?
            .iter()
            .map(|c| c.doc)
            .collect::<Vec<_>>(),
        [one]
    );
    assert_eq!(
        markups.choose(&handle, Some(one))?,
        DocumentStatus::Document(one)
    );
    Ok(())
}

fn place(page: u32, offset: f32) -> ReadPlace {
    ReadPlace {
        page,
        offset,
        view: crate::reading::ReadingView::Continuous,
    }
}

/// Reading positions in the log of `device`.
fn readpos_lines(fixture: &Fixture, device: DeviceId) -> usize {
    fixture
        .logs_of(device)
        .lines()
        .filter(|line| line.contains(r#""t":"readpos""#))
        .count()
}

#[test]
fn a_reading_position_is_written_beyond_the_first_page_and_on_a_new_page() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Unknown);

    // On the first page nothing is written, not even when leaving: the file stays unknown.
    assert!(!markups.set_reading(&handle, place(0, 0.4), false, true)?);
    assert!(!markups.set_reading(&handle, place(0, 0.4), true, true)?);
    assert_eq!(handle.status(), DocumentStatus::Unknown);
    assert_eq!(markups.reading_news(&handle)?, None);

    // Beyond it the file becomes a document with the position of this device.
    assert!(markups.set_reading(&handle, place(2, 0.25), false, true)?);
    assert!(matches!(handle.status(), DocumentStatus::Document(_)));
    let news = markups.reading_news(&handle)?.ok_or("no news")?;
    assert_eq!((news.page, news.offset, news.own), (2, 0.25, true));
    assert_eq!(news.device, device.device());
    assert_eq!(news.view, Some(crate::reading::ReadingView::Continuous));
    assert_eq!(news.platform.as_deref(), Some(std::env::consts::OS));

    // The same page writes nothing while reading; leaving writes a moved place once.
    assert!(!markups.set_reading(&handle, place(2, 0.6), false, true)?);
    assert!(markups.set_reading(&handle, place(2, 0.6), true, true)?);
    assert!(!markups.set_reading(&handle, place(2, 0.603), true, true)?);
    assert!(markups.set_reading(&handle, place(2, 0.62), true, true)?);
    assert!(markups.set_reading(
        &handle,
        ReadPlace {
            view: crate::reading::ReadingView::TwoPages,
            ..place(2, 0.6)
        },
        true,
        true
    )?);
    // A new page is written at once, also back to the first one.
    assert!(markups.set_reading(&handle, place(0, 0.0), false, true)?);
    assert_eq!(readpos_lines(&fixture, device.device()), 5);
    let news = markups.reading_news(&handle)?.ok_or("no news")?;
    assert_eq!((news.page, news.offset), (0, 0.0));
    Ok(())
}

#[test]
fn a_copy_gets_no_reading_position() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert!(markups.set_reading(&handle, place(1, 0.0), false, true)?);
    fs::copy(
        fixture.root.join("Skript.pdf"),
        fixture.root.join("Kopie.pdf"),
    )?;
    let copy = markups.identify(&fixture.session, "Kopie.pdf")?;
    assert!(matches!(copy.status(), DocumentStatus::Copy { .. }));
    assert!(!markups.set_reading(&copy, place(3, 0.0), true, true)?);
    assert_eq!(markups.reading_news(&copy)?, None);
    assert_eq!(readpos_lines(&fixture, device.device()), 1);
    Ok(())
}

#[test]
fn the_latest_reading_position_of_another_device_is_news() -> TestResult {
    let fixture = Fixture::new()?;
    let mac = fixture.device("mac")?;
    let first = library(fixture.open(&mac, "mac-cache", true)?)?;
    let on_mac = first.identify(&fixture.session, "Skript.pdf")?;
    assert!(first.set_reading(&on_mac, place(11, 0.0), false, true)?);

    let ipad = fixture.device("ipad")?;
    let second = library(fixture.open(&ipad, "ipad-cache", false)?)?;
    let on_ipad = second.identify(&fixture.session, "Skript.pdf")?;
    let news = second.reading_news(&on_ipad)?.ok_or("no news")?;
    assert_eq!((news.page, news.own), (11, false));
    assert_eq!(news.device, mac.device());
    assert_eq!(news.platform.as_deref(), Some(std::env::consts::OS));

    // The iPad reads on: now its own position is the latest, on the Mac it is news.
    assert!(second.set_reading(&on_ipad, place(46, 0.5), false, true)?);
    let own = second.reading_news(&on_ipad)?.ok_or("no news")?;
    assert_eq!((own.page, own.own), (46, true));
    first.refresh()?;
    let news = first.reading_news(&on_mac)?.ok_or("no news")?;
    assert_eq!((news.page, news.offset, news.own), (46, 0.5, false));
    assert_eq!(news.device, ipad.device());
    assert!(news.time_ms > 0);
    Ok(())
}

#[test]
fn an_unmoved_place_is_written_only_when_leaving_while_no_device_has_one() -> TestResult {
    let fixture = Fixture::new()?;
    let mac = fixture.device("mac")?;
    let first = library(fixture.open(&mac, "mac-cache", true)?)?;
    let on_mac = first.identify(&fixture.session, "Skript.pdf")?;
    // Unknown file: nothing, not even when leaving; it is not registered.
    assert!(!first.set_reading(&on_mac, place(6, 0.0), true, false)?);
    assert_eq!(on_mac.status(), DocumentStatus::Unknown);
    // A document without any position: written when leaving, not while reading.
    first.create(
        &on_mac,
        &fixture.document("Skript.pdf")?,
        WORD,
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    assert!(!first.set_reading(&on_mac, place(6, 0.0), false, false)?);
    assert!(first.set_reading(&on_mac, place(6, 0.0), true, false)?);

    // Another device with an older place of its own writes nothing once one exists.
    let ipad = fixture.device("ipad")?;
    let second = library(fixture.open(&ipad, "ipad-cache", false)?)?;
    let on_ipad = second.identify(&fixture.session, "Skript.pdf")?;
    assert!(!second.set_reading(&on_ipad, place(2, 0.0), true, false)?);
    assert_eq!(readpos_lines(&fixture, ipad.device()), 0);
    let news = second.reading_news(&on_ipad)?.ok_or("no news")?;
    assert_eq!((news.page, news.own), (6, false));
    Ok(())
}

#[test]
fn a_library_whose_companion_folder_is_gone_comes_back_from_the_backup() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let own = vec![color("#123456", Some("Eigen")), color("#654321", None)];
    markups.set_colors(&own)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    markups.set_note(created.markup.id, Some("Gilt hier."), &[])?;
    let DocumentStatus::Document(doc) = handle.status() else {
        return Err("no document after the first markup".into());
    };
    // The backup lies in the data folder after a whole pass.
    markups.refresh()?;
    let backups = device.backups()?;
    assert_eq!(backups.len(), 1);
    assert!(
        backups[0]
            .path
            .starts_with(fixture.dir.0.join("a").join(BACKUP_FOLDER))
    );
    drop(markups);

    // A device deletes the companion folder, and the sync service deletes it everywhere.
    // The library opens again with its cache, which knows the id before (#255).
    fs::remove_dir_all(fixture.root.join("Amiscara Annotate"))?;
    let again = library(fixture.open(&device, "a-cache", true)?)?;
    assert_eq!(again.colors()?, defaults());
    let restored = again.restore_backup(&backups[0].path)?;
    assert!(restored.waiting.is_empty());
    // The own log lines of that day do not come back (#58): the library created again has
    // new lines under the same numbers, so they are another log.
    assert_eq!((restored.lines, restored.written), (0, 3), "{restored:?}");
    assert!(restored.colors);
    assert_eq!(again.colors()?, own);
    let handle = again.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Document(doc));
    let shown = again.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id, created.markup.id);
    assert_eq!(shown[0].note.as_deref(), Some("Gilt hier."));

    // Colors changed since then stay.
    let newer = vec![color("#ABCDEF", Some("Neu"))];
    again.set_colors(&newer)?;
    let twice = again.restore_backup(&backups[0].path)?;
    assert_eq!((twice.lines, twice.written, twice.colors), (0, 0, false));
    assert_eq!(again.colors()?, newer);
    Ok(())
}

/// Playing back a backup in "Sync" brings the lost own log lines of that day back first,
/// unchanged with their time (#58); the objects are known then and not written anew, and a
/// local state built from the logs alone has every version of the note with its time.
#[test]
fn playing_back_brings_lost_own_log_lines_back_first() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    markups.set_note(created.markup.id, Some("Gilt hier."), &[])?;
    markups.set_note(created.markup.id, Some("Gilt dort."), &[])?;
    markups.refresh()?;
    let backups = markups.backups()?;
    assert_eq!(backups.len(), 1);
    let before = markups
        .store
        .object(&annotate_model::ObjectType::Annotation, created.markup.id)?
        .ok_or("no annotation")?;
    // The own log goes; the local state still shows the markup.
    let own = markups.store.device()?;
    let log = annotate_store::log_path(own, &annotate_store::month_of(SystemClock.now_ms()));
    let lost = fs::read(fixture.root.join(&log))?;
    fs::remove_file(fixture.root.join(&log))?;
    let restored = markups.restore_backup(&backups[0].entry.path)?;
    assert_eq!(
        restored.lines,
        lost.split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .count()
    );
    assert_eq!(restored.written, 0, "{restored:?}");
    // Byte for byte in a file of taken over lines beside it.
    let folder = fixture
        .root
        .join(log.rsplit_once('/').ok_or("no folder")?.0);
    let adopted: Vec<_> = fs::read_dir(&folder)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("adopted-"))
        .collect();
    assert_eq!(adopted.len(), 1);
    assert_eq!(fs::read(adopted[0].path())?, lost);
    let after = markups
        .store
        .object(&annotate_model::ObjectType::Annotation, created.markup.id)?
        .ok_or("no annotation")?;
    assert_eq!(after.put_time(), before.put_time());
    drop(markups);

    // A local state from the logs alone: the latest note, at its old time.
    let fresh = library(fixture.open(&device, "fresh-cache", false)?)?;
    let rebuilt = fresh
        .store
        .object(&annotate_model::ObjectType::Annotation, created.markup.id)?
        .ok_or("no annotation")?;
    assert_eq!(rebuilt, before);
    let handle = fresh.identify(&fixture.session, "Skript.pdf")?;
    let shown = fresh.markups(&handle, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].note.as_deref(), Some("Gilt dort."));
    Ok(())
}

/// The view "Sync" offers the backups of the library: of its id, and after a lost
/// companion folder those of the id before, marked; never those of another library (#255).
#[test]
fn the_backups_of_a_library_include_those_of_its_id_before() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    markups.refresh()?;
    let backups = device.backups()?;
    assert_eq!(backups.len(), 1);
    let old = backups[0].clone();
    // A backup of another library beside it.
    let foreign = old
        .path
        .with_file_name("01937b00-0000-7000-8000-0000000000ff.jsonl.zst");
    fs::copy(&old.path, &foreign)?;
    let listed = markups.backups()?;
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].entry.path.clone(), listed[0].earlier),
        (old.path.clone(), false)
    );
    drop(markups);

    // The companion folder is gone; the library opens again with the same cache.
    fs::remove_dir_all(fixture.root.join("Amiscara Annotate"))?;
    let again = library(fixture.open(&device, "a-cache", true)?)?;
    let listed = again.backups()?;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        (listed[0].entry.library.clone(), listed[0].earlier),
        (old.library.clone(), true)
    );
    let restored = again.restore_backup(&listed[0].entry.path)?;
    assert_eq!((restored.lines, restored.written), (0, 3), "{restored:?}");
    // After a pass the backup of the new id comes first, the earlier one stays.
    again.refresh()?;
    let listed = again.backups()?;
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(!listed[0].earlier && listed[0].entry.library != old.library);
    assert!(listed[1].earlier && listed[1].entry.library == old.library);
    Ok(())
}

/// A backup that fails stands once in the error log and in the view "Sync" (#255); a
/// file larger than the limit is refused before it is read.
#[test]
fn a_failing_backup_is_reported_and_a_large_one_refused() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    // A file where the folder of the backups belongs: no backup can be written.
    let folder = fixture.dir.0.join("a").join(BACKUP_FOLDER);
    fs::write(&folder, b"kein Ordner")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    markups.refresh()?;
    markups.refresh()?;
    assert!(markups.sync_status()?.backup_error.is_some());
    let log = fs::read_to_string(device.error_log())?;
    assert_eq!(log.matches("\"kind\":\"backup\"").count(), 1, "{log}");
    // Once it works again, the hint goes.
    fs::remove_file(&folder)?;
    markups.refresh()?;
    assert_eq!(markups.sync_status()?.backup_error, None);

    // A backup of this library larger than the limit, as the list names it.
    markups.refresh()?;
    let listed = markups.backups()?;
    let large = listed.first().ok_or("no backup")?.entry.path.clone();
    fs::OpenOptions::new()
        .write(true)
        .open(&large)?
        .set_len(annotate_store::MAX_BACKUP_BYTES + 1)?;
    let err = markups
        .restore_backup(&large)
        .err()
        .ok_or("a large backup was played back")?;
    // Refused by its size, before it is read: the text names the size.
    let size = annotate_store::MAX_BACKUP_BYTES + 1;
    assert!(
        err.to_string().contains(&format!("backup of {size} bytes")),
        "{err}"
    );
    // Another id in library.json since opening: the library has to be opened again.
    let json = fixture.root.join("Amiscara Annotate").join("library.json");
    let before = fs::read(&json)?;
    fs::write(
        &json,
        b"{\"v\":1,\"id\":\"01937b00-0000-7000-8000-0000000000ee\"}\n",
    )?;
    let err = markups
        .restore_backup(&large)
        .err()
        .ok_or("played back into a changed library")?;
    assert!(err.is_library_changed(), "{err}");
    // A library.json that cannot be read is no changed id.
    fs::remove_file(&json)?;
    fs::create_dir(&json)?;
    let err = markups
        .restore_backup(&large)
        .err()
        .ok_or("played back without a readable library.json")?;
    assert!(!err.is_library_changed(), "{err}");
    fs::remove_dir(&json)?;
    fs::write(&json, before)?;
    // A file that is no backup of this library is not played back.
    let other = fixture.dir.0.join("fremd.jsonl.zst");
    fs::copy(&large, &other)?;
    fs::OpenOptions::new()
        .write(true)
        .open(&other)?
        .set_len(10)?;
    let err = markups
        .restore_backup(&other)
        .err()
        .ok_or("a foreign file was played back")?;
    assert!(
        err.to_string().contains("no backup of this library"),
        "{err}"
    );
    Ok(())
}

/// `FsFiles` whose `library.json` can be evicted, recording the downloads asked for.
struct EvictableLibrary {
    files: FsFiles,
    evicted: AtomicBool,
    downloads: Mutex<Vec<String>>,
}

impl LibraryFiles for EvictableLibrary {
    fn list(&self) -> Result<Vec<crate::library::FileEntry>, FileError> {
        self.files.list()
    }
    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        if path == LIBRARY_FILE && self.evicted.load(Ordering::SeqCst) {
            return Err(FileError::NotDownloaded);
        }
        self.files.read_from(path, offset)
    }
    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.files.append(path, data)
    }
    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        self.files.create_new(path, data)
    }
    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.files.replace(path, data)
    }
    fn remove(&self, path: &str) -> Result<bool, FileError> {
        self.files.remove(path)
    }
    fn start_download(&self, path: &str) -> Result<(), FileError> {
        if let Ok(mut downloads) = self.downloads.lock() {
            downloads.push(path.to_owned());
        }
        Ok(())
    }
}

/// A `library.json` evicted while playing back is asked for and named, no changed id; one
/// that could not be read at opening and came since is no changed id either: the id of
/// the local state counts then (#255).
#[test]
fn an_evicted_library_json_is_no_changed_library() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let evictable = Arc::new(EvictableLibrary {
        files: FsFiles::new(&fixture.root),
        evicted: AtomicBool::new(false),
        downloads: Mutex::new(Vec::new()),
    });
    let files: Arc<dyn LibraryFiles> = Arc::clone(&evictable) as Arc<dyn LibraryFiles>;
    let mut markups =
        library(device.open_library(files, &fixture.dir.0.join("a-cache"), true, &defaults())?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    markups.refresh()?;
    let backup = markups
        .backups()?
        .first()
        .ok_or("no backup")?
        .entry
        .path
        .clone();

    // Evicted now: nothing is played back, the file is asked for.
    evictable.evicted.store(true, Ordering::SeqCst);
    let err = markups
        .restore_backup(&backup)
        .err()
        .ok_or("played back without library.json")?;
    assert!(
        matches!(&err, MarkupError::Store(StoreError::NotDownloaded(path)) if path == LIBRARY_FILE),
        "{err}"
    );
    assert!(!err.is_library_changed(), "{err}");
    assert_eq!(
        evictable
            .downloads
            .lock()
            .map(|d| d.clone())
            .unwrap_or_default(),
        vec![LIBRARY_FILE.to_owned()]
    );

    // As if `library.json` could not be read at opening: once it has come, the id of the
    // local state counts, which is the same.
    evictable.evicted.store(false, Ordering::SeqCst);
    markups.opened_library = None;
    let restored = markups.restore_backup(&backup)?;
    assert!(restored.waiting.is_empty(), "{restored:?}");
    // Another id is still a change.
    fs::write(
        fixture.root.join("Amiscara Annotate").join("library.json"),
        b"{\"v\":1,\"id\":\"01937b00-0000-7000-8000-0000000000ee\"}\n",
    )?;
    let err = markups
        .restore_backup(&backup)
        .err()
        .ok_or("played back into a changed library")?;
    assert!(err.is_library_changed(), "{err}");
    Ok(())
}

#[test]
fn the_store_of_single_files_has_its_backup_as_well() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let single = fixture.dir.0.join("a").join("single");
    fs::create_dir_all(&single)?;
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(&single));
    let alone = library(device.open_library_alone(
        files,
        &fixture.dir.0.join("single-cache"),
        true,
        &defaults(),
    )?)?;
    alone.refresh()?;
    let id = read_library_id(&FsFiles::new(&single))?.ok_or("no library id")?;
    let backups = device.backups()?;
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(backups[0].library, id);
    Ok(())
}

#[test]
fn a_link_finds_its_library_and_the_path_of_its_document() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    drop(document);

    let json = fs::read_to_string(fixture.root.join(LIBRARY_FILE))?;
    let lib = markups.library_uuid().ok_or("no library id")?;
    assert!(json.contains(&lib.hyphenated().to_string()), "{json}");
    assert_eq!(markups.document_path(doc)?.as_deref(), Some("Skript.pdf"));
    assert_eq!(markups.document_path(new_id())?, None);

    // Moved: the path follows the file once it is recognized again.
    fs::create_dir_all(fixture.root.join("Kapitel"))?;
    fs::rename(
        fixture.root.join("Skript.pdf"),
        fixture.root.join("Kapitel/Skript 1.pdf"),
    )?;
    let moved = markups.identify(&fixture.session, "Kapitel/Skript 1.pdf")?;
    assert_eq!(moved.status(), DocumentStatus::Document(doc));
    assert_eq!(
        markups.document_path(doc)?.as_deref(),
        Some("Kapitel/Skript 1.pdf")
    );
    Ok(())
}

#[test]
fn the_export_shows_markups_with_text_and_orphans_at_the_end() -> TestResult {
    let fixture = Fixture::new()?;
    let old = text_pdf_with(
        &["Die Varianz der Differenz zweier Mittelwerte und ein Wort"],
        Some(&[0xb2, 0x02]),
        None,
    );
    fs::write(fixture.root.join("Statistik.pdf"), &old)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Statistik.pdf")?;
    let document = fixture.document("Statistik.pdf")?;

    // No document yet: title from the file name, nothing else.
    let empty = markups.export_document(&handle, &document, "Statistik.pdf", "2026-12-07")?;
    assert_eq!(
        (
            empty.title.as_str(),
            empty.authors.as_str(),
            empty.link.as_str()
        ),
        ("Statistik", "", "")
    );
    assert!(empty.annotations.is_empty());

    let sentence = Selection {
        page: 0,
        start: 4,
        end: 44,
    };
    let varianz = markups.create(
        &handle,
        &document,
        sentence,
        StyleKind::Highlight,
        "#ffd60a",
    )?;
    markups.add_tag(varianz.markup.id, "klausur")?;
    let word = Selection {
        page: 0,
        start: 53,
        end: 57,
    };
    let wort = markups.create(&handle, &document, word, StyleKind::Underline, "#0A84FF")?;
    markups.set_note(wort.markup.id, Some("Gilt **nur** hier."), &[])?;
    let note = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 50.0, y: 60.0 },
        "#BF5AF2",
        Some("Nachrechnen."),
        None,
    )?;
    // A shape without text and a bookmark stay out.
    markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Rect,
        ShapeGeometry::Rect {
            left: 72.0,
            top: 140.0,
            right: 252.0,
            bottom: 176.0,
        },
        "#FF453A",
        None,
        None,
    )?;
    markups.create_bookmark(&handle, 0, "Anfang")?;
    let doc = doc_of(&handle)?;
    let lib = markups.library_id().ok_or("no library id")?;

    let export = markups.export_document(&handle, &document, "Statistik.pdf", "2026-12-07")?;
    assert_eq!(
        export.link,
        annotate_export::link(Some(lib), doc, None, None)
    );
    assert_eq!(export.date, "2026-12-07");
    let ids: Vec<String> = export.annotations.iter().map(|a| a.link.clone()).collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    let first = export
        .annotations
        .iter()
        .find(|a| a.quote == "Varianz der Differenz zweier Mittelwerte")
        .ok_or("no Varianz")?;
    assert_eq!(
        (
            first.page,
            first.color_meaning.as_str(),
            first.tags.clone(),
            first.orphaned
        ),
        (Some(1), "Wichtig", vec!["klausur".to_owned()], false)
    );
    assert_eq!(
        first.link,
        annotate_export::link(Some(lib), doc, Some(1), Some(varianz.markup.id))
    );
    assert!(first.date.len() == 10 && first.note.is_empty());
    let popup = export
        .annotations
        .iter()
        .find(|a| a.note == "Nachrechnen.")
        .ok_or("no pop-up note")?;
    assert!(popup.quote.is_empty() && popup.color_meaning.is_empty());
    assert!(
        popup
            .link
            .ends_with(&note.markup.id.as_uuid().hyphenated().to_string())
    );
    drop(document);

    // The word is gone in the new version: it follows the others as orphaned.
    fs::write(
        fixture.root.join("Statistik.pdf"),
        text_pdf_with(
            &["Die Varianz der Differenz zweier Mittelwerte und kein Satz"],
            Some(&[0xb2, 0x02]),
            None,
        ),
    )?;
    let handle = markups.identify(&fixture.session, "Statistik.pdf")?;
    let document = fixture.document("Statistik.pdf")?;
    markups.reanchor(&handle, &document)?;
    let export = markups.export_document(&handle, &document, "Statistik.pdf", "2026-12-07")?;
    assert_eq!(export.annotations.len(), 3);
    let last = export.annotations.last().ok_or("empty")?;
    assert_eq!(
        (
            last.quote.as_str(),
            last.note.as_str(),
            last.page,
            last.orphaned
        ),
        ("Wort", "Gilt **nur** hier.", Some(1), true)
    );
    assert_eq!(last.color_meaning, "Frage");
    assert!(export.annotations[..2].iter().all(|a| !a.orphaned));
    Ok(())
}

/// A PDF that denies copying gives out no quote, neither as Markdown nor as JSON; notes,
/// pages and links stay (#44). The same annotations of a PDF that allows it keep theirs.
#[test]
fn exports_withhold_quotes_when_the_pdf_denies_copying() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Gesperrt.pdf"),
        fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../annotate-engine/tests/fixtures/annots-locked.pdf"),
        )?,
    )?;
    fs::write(fixture.root.join("Offen.pdf"), annots_pdf()?)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;

    let handle = markups.identify(&fixture.session, "Gesperrt.pdf")?;
    let document = fixture.document("Gesperrt.pdf")?;
    // Not a document yet: no collection.
    assert_eq!(
        markups.export_collection(&handle, &document, "Gesperrt.pdf", "2026-12-07T10:41:00Z")?,
        None
    );
    markups.import_pdf(&handle, &document)?;
    let handle = markups.identify(&fixture.session, "Gesperrt.pdf")?;
    let doc = doc_of(&handle)?;
    assert!(
        markups
            .markups(&handle, &document)?
            .iter()
            .any(|m| m.quote == "Hallo"),
        "the app still reads the text"
    );

    // A highlight over "Welt" without a note: its quote decides it is shown.
    let welt = markups.create(
        &handle,
        &document,
        Selection {
            page: 0,
            start: 6,
            end: 10,
        },
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    assert!(
        markups
            .markups(&handle, &document)?
            .iter()
            .any(|m| m.id == welt.markup.id && m.quote == "Welt" && m.note.is_none()),
        "the highlight over Welt has its quote and no note"
    );

    let export = markups.export_document(&handle, &document, "Gesperrt.pdf", "2026-12-07")?;
    assert!(export.quotes_withheld);
    // The highlight without a note stays, with its page and link but without its quote.
    let lib = markups.library_id().ok_or("no library id")?;
    let welt_link = annotate_export::link(Some(lib), doc, Some(1), Some(welt.markup.id));
    let unnoted = export
        .annotations
        .iter()
        .find(|a| a.link == welt_link)
        .ok_or("the highlight without a note is missing")?;
    assert_eq!(
        (unnoted.quote.as_str(), unnoted.note.as_str(), unnoted.page),
        ("", "", Some(1))
    );
    assert!(!export.annotations.is_empty());
    assert!(export.annotations.iter().all(|a| a.quote.is_empty()));
    // The highlight over "Hallo" stays with its note, page and link.
    let hallo = export
        .annotations
        .iter()
        .find(|a| a.note == "Wichtig")
        .ok_or("no highlight with note")?;
    assert_eq!(hallo.page, Some(1));
    assert!(!hallo.link.is_empty());

    let json = markups
        .export_collection(&handle, &document, "Gesperrt.pdf", "2026-12-07T10:41:00Z")?
        .ok_or("no collection")?;
    assert!(!json.contains("TextQuoteSelector"), "{json}");
    assert!(json.contains("Wichtig"), "{json}");
    let value: serde_json::Value = serde_json::from_str(&json)?;
    let lib = markups.library_id().ok_or("no library id")?;
    assert_eq!(
        value["id"],
        annotate_export::link(Some(lib), doc, None, None).as_str()
    );
    assert_eq!(value["label"], "Gesperrt");
    assert_eq!(value["generated"], "2026-12-07T10:41:00Z");
    let stored = markups
        .store
        .annotations(doc)?
        .iter()
        .filter(|state| state.annotation().is_some())
        .count();
    assert_eq!(value["total"], stored);
    drop(document);

    // The same annotations in a PDF that allows copying.
    let handle = markups.identify(&fixture.session, "Offen.pdf")?;
    let document = fixture.document("Offen.pdf")?;
    markups.import_pdf(&handle, &document)?;
    let handle = markups.identify(&fixture.session, "Offen.pdf")?;
    let export = markups.export_document(&handle, &document, "Offen.pdf", "2026-12-07")?;
    assert!(!export.quotes_withheld);
    assert!(export.annotations.iter().any(|a| a.quote == "Hallo"));
    let json = markups
        .export_collection(&handle, &document, "Offen.pdf", "2026-12-07T10:41:00Z")?
        .ok_or("no collection")?;
    assert!(json.contains("TextQuoteSelector"), "{json}");
    Ok(())
}

#[test]
fn the_export_keeps_the_order_of_the_page_and_reads_title_and_authors() -> TestResult {
    let fixture = Fixture::new()?;
    let pdf = text_pdf_info(
        &["Erstes Wort hier", "Zweites Wort dort"],
        Some(&[0xb2, 0x03]),
        &[("Title", " Statistik, Kap. 3 "), ("Author", "M. Weber")],
        0,
    );
    fs::write(fixture.root.join("Kapitel.pdf"), &pdf)?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Kapitel.pdf")?;
    let document = fixture.document("Kapitel.pdf")?;
    let on = |page, start, end| Selection { page, start, end };
    // Created out of order: the export follows the page, not the time of creation.
    markups.create(
        &handle,
        &document,
        on(1, 8, 12),
        StyleKind::Highlight,
        "#FFD60A",
    )?;
    markups.create(
        &handle,
        &document,
        on(0, 8, 12),
        StyleKind::Underline,
        "#30D158",
    )?;
    markups.create(
        &handle,
        &document,
        on(0, 0, 6),
        StyleKind::Highlight,
        "#0A84FF",
    )?;

    let export = markups.export_document(&handle, &document, "Kapitel.pdf", "2026-12-07")?;
    assert_eq!(
        (export.title.as_str(), export.authors.as_str()),
        ("Statistik, Kap. 3", "M. Weber")
    );
    let shown: Vec<String> = markups
        .markups(&handle, &document)?
        .into_iter()
        .map(|markup| markup.quote)
        .collect();
    let exported: Vec<String> = export.annotations.iter().map(|a| a.quote.clone()).collect();
    assert_eq!(exported, shown);
    assert_eq!(exported.last().map(String::as_str), Some("Wort"));
    assert_eq!(
        export
            .annotations
            .iter()
            .map(|a| a.page)
            .collect::<Vec<_>>(),
        vec![Some(1), Some(1), Some(2)]
    );
    Ok(())
}

#[test]
fn a_link_with_a_joined_document_id_finds_the_document() -> TestResult {
    let fixture = Fixture::new()?;
    let a = library(fixture.open(&fixture.device("a")?, "a-cache", true)?)?;
    let b = library(fixture.open(&fixture.device("b")?, "b-cache", true)?)?;
    // Both devices take up the same new file before they see each other: two ids.
    let document = fixture.document("Skript.pdf")?;
    let on_a = a.identify(&fixture.session, "Skript.pdf")?;
    a.create(&on_a, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let on_b = b.identify(&fixture.session, "Skript.pdf")?;
    b.create(&on_b, &document, WORD, StyleKind::Underline, "#FFD60A")?;
    let (first, second) = (doc_of(&on_a)?, doc_of(&on_b)?);
    assert_ne!(first, second);
    a.refresh()?;
    assert_eq!(
        a.store.canonical(first.max(second))?,
        first.min(second),
        "joined"
    );
    // The file moves: only the document that counts gets the new path. Whichever id a
    // link names, it leads to the file where it is now.
    drop(document);
    fs::create_dir_all(fixture.root.join("Neu"))?;
    fs::rename(
        fixture.root.join("Skript.pdf"),
        fixture.root.join("Neu/Skript.pdf"),
    )?;
    let moved = a.identify(&fixture.session, "Neu/Skript.pdf")?;
    assert_eq!(moved.status(), DocumentStatus::Document(first.min(second)));
    assert_eq!(a.document_path(first)?.as_deref(), Some("Neu/Skript.pdf"));
    assert_eq!(a.document_path(second)?.as_deref(), Some("Neu/Skript.pdf"));
    Ok(())
}

#[test]
fn an_orphan_is_exported_on_the_page_the_orphan_list_names() -> TestResult {
    let fixture = Fixture::new()?;
    let write = |pages: &[&str]| {
        fs::write(
            fixture.root.join("Wandert.pdf"),
            text_pdf_with(pages, Some(&[0xb2, 0x04]), None),
        )
    };
    write(&["Ein Wort hier", "Nichts weiter"])?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Wandert.pdf")?;
    let document = fixture.document("Wandert.pdf")?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    drop(document);

    // Second version: the word moved to page 2 and is anchored there; the page selector
    // still names page 1.
    write(&["Nichts weiter", "Ein Wort hier"])?;
    let handle = markups.identify(&fixture.session, "Wandert.pdf")?;
    let document = fixture.document("Wandert.pdf")?;
    let found = markups.reanchor(&handle, &document)?;
    assert_eq!(found.anchored, 1);
    drop(document);

    // Third version: the word is gone. The orphan list names page 2, and so does the export.
    write(&["Nichts weiter", "Kein Satz da"])?;
    let handle = markups.identify(&fixture.session, "Wandert.pdf")?;
    let document = fixture.document("Wandert.pdf")?;
    let result = markups.reanchor(&handle, &document)?;
    assert_eq!(result.orphans.len(), 1);
    assert_eq!(result.orphans[0].page, 1);
    let export = markups.export_document(&handle, &document, "Wandert.pdf", "2026-12-07")?;
    let orphan = export.annotations.first().ok_or("no orphan")?;
    assert!(orphan.orphaned);
    assert_eq!(orphan.page, Some(2));
    assert!(orphan.link.contains("&page=2&"));
    assert!(
        orphan
            .link
            .ends_with(&created.markup.id.as_uuid().hyphenated().to_string())
    );
    Ok(())
}

/// One line of text whose words name the markups on them.
const EMBED_TEXT: &str = "Hervorheben Unterstreichen Durchstreichen Wellenlinie";

/// A wave of `count` points from `x`, `y` to the right, as drawn on the iPad.
fn wave_stroke(x: f32, y: f32, width: f32, height: f32) -> InkStroke {
    let points = (0..24)
        .map(|index| {
            #[allow(clippy::cast_precision_loss, reason = "few points")]
            let step = index as f32;
            InkPoint {
                x: x + 5.0 * step,
                y: y + 12.0 * (step / 3.0).sin(),
                pressure: 0.5 + 0.5 * (step / 7.0).sin().abs(),
                time_ms: 8.0 * f64::from(step),
                azimuth: 0.6,
                altitude: 0.9,
            }
        })
        .collect();
    InkStroke {
        points,
        width,
        height,
    }
}

/// The annotations PDFium reads on page 1 of `path`, by `/NM`.
fn embedded_annotations(
    fixture: &Fixture,
    path: &Path,
) -> Result<std::collections::BTreeMap<String, annotate_engine::PdfAnnotation>, Box<dyn Error>> {
    let copy = fixture.session.open(path, None)?;
    Ok(copy
        .pdf_annotations(0)?
        .into_iter()
        .filter_map(|annotation| Some((annotation.nm.clone()?, annotation)))
        .collect())
}

#[test]
fn embed_copy_writes_every_kind_with_its_nm() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Alle.pdf"),
        text_pdf_with(&[EMBED_TEXT], None, None),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Alle.pdf")?;
    let document = fixture.document("Alle.pdf")?;
    let mut expected = Vec::new();
    for (kind, start, end, color) in [
        (StyleKind::Highlight, 0, 11, "#FFD60A"),
        (StyleKind::Underline, 12, 26, "#30D158"),
        (StyleKind::Strikeout, 27, 41, "#FF453A"),
        (StyleKind::Squiggly, 42, 53, "#0A84FF"),
    ] {
        let created = markups.create(
            &handle,
            &document,
            Selection {
                page: 0,
                start,
                end,
            },
            kind.clone(),
            color,
        )?;
        expected.push((created.markup.id, kind));
    }
    markups.set_note(expected[0].0, Some("Hier **nachrechnen**."), &[])?;
    let shapes: [(StyleKind, ShapeGeometry, Option<&str>); 6] = [
        (
            StyleKind::Note,
            ShapeGeometry::Point { x: 570.0, y: 30.0 },
            Some("Eine _Notiz_."),
        ),
        (
            StyleKind::Textbox,
            ShapeGeometry::Rect {
                left: 20.0,
                top: 20.0,
                right: 200.0,
                bottom: 56.0,
            },
            Some("Klausur: Kapitel 3 über Ränder, zweite Zeile"),
        ),
        (
            StyleKind::Rect,
            ShapeGeometry::Rect {
                left: 220.0,
                top: 20.0,
                right: 290.0,
                bottom: 70.0,
            },
            None,
        ),
        (
            StyleKind::Ellipse,
            ShapeGeometry::Rect {
                left: 300.0,
                top: 20.0,
                right: 370.0,
                bottom: 70.0,
            },
            None,
        ),
        (
            StyleKind::Line,
            ShapeGeometry::Line {
                x1: 390.0,
                y1: 30.0,
                x2: 460.0,
                y2: 60.0,
            },
            None,
        ),
        (
            StyleKind::Arrow,
            ShapeGeometry::Line {
                x1: 470.0,
                y1: 60.0,
                x2: 540.0,
                y2: 30.0,
            },
            None,
        ),
    ];
    for (kind, geometry, text) in shapes {
        let created = markups.create_shape(
            &handle,
            &document,
            0,
            kind.clone(),
            geometry,
            "#BF5AF2",
            text,
            None,
        )?;
        expected.push((created.markup.id, kind));
    }
    for (tool, x, color, height) in [
        (InkTool::Pen, 40.0, "#1C1C1E", 3.0),
        (InkTool::Marker, 220.0, "#FFD60A", 4.0),
        (InkTool::Fountain, 400.0, "#0A84FF", 3.0),
    ] {
        let created = markups.create_ink(
            &handle,
            &document,
            0,
            tool,
            color,
            &[wave_stroke(
                x,
                150.0,
                if height > 3.0 { 12.0 } else { 3.0 },
                height,
            )],
        )?;
        expected.push((created.markup.id, StyleKind::Ink));
    }
    markups.create_bookmark(&handle, 0, "Anfang")?;

    let target = fixture.dir.0.join("Alle-eingebettet.pdf");
    let embedded = markups.embed_copy(
        &handle,
        &document,
        &fixture.root.join("Alle.pdf"),
        &target,
        false,
    )?;
    assert_eq!(
        embedded,
        Embedded {
            written: 13,
            skipped: 1,
            removed: 0
        }
    );
    let original = fs::read(fixture.root.join("Alle.pdf"))?;
    let copy = fs::read(&target)?;
    assert!(copy.starts_with(&original) && copy.len() > original.len());
    if let Some(out) = std::env::var_os("AMISCARA_EMBED_OUT") {
        let out = PathBuf::from(out);
        fs::create_dir_all(&out)?;
        fs::write(out.join("alle-arten.pdf"), &copy)?;
    }

    let found = embedded_annotations(&fixture, &target)?;
    assert_eq!(found.len(), 13);
    for (id, kind) in &expected {
        let annotation = found
            .get(&pdf_nm(*id))
            .ok_or_else(|| format!("{} not in the copy", kind.as_str()))?;
        let subtype = match kind {
            StyleKind::Highlight => "Highlight",
            StyleKind::Underline => "Underline",
            StyleKind::Strikeout => "StrikeOut",
            StyleKind::Squiggly => "Squiggly",
            StyleKind::Note => "Text",
            StyleKind::Textbox => "FreeText",
            StyleKind::Rect => "Square",
            StyleKind::Ellipse => "Circle",
            StyleKind::Line | StyleKind::Arrow => "Line",
            _ => "Ink",
        };
        assert_eq!(annotation.subtype.name(), subtype, "{}", kind.as_str());
        assert!(!annotation.hidden && annotation.rect.is_some());
    }
    let highlight = &found[&pdf_nm(expected[0].0)];
    assert_eq!(highlight.contents.as_deref(), Some("Hier nachrechnen."));
    assert_eq!(highlight.quads.len(), 1);
    let textbox = &found[&pdf_nm(expected[5].0)];
    assert_eq!(
        textbox.contents.as_deref(),
        Some("Klausur: Kapitel 3 über Ränder, zweite Zeile")
    );
    assert_eq!(textbox.font_size, Some(12.0));
    assert_eq!(found[&pdf_nm(expected[10].0)].strokes.len(), 1);
    Ok(())
}

#[test]
fn embed_copy_gives_short_nms_the_whole_id() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let mut ids = Vec::new();
    for selection in [
        WORD,
        Selection {
            page: 0,
            start: 0,
            end: 3,
        },
    ] {
        let created = markups.create(
            &handle,
            &document,
            selection,
            StyleKind::Highlight,
            "#FFD60A",
        )?;
        ids.push(created.markup.id);
    }
    // Two annotations of a version before #167 in the same millisecond: the same short value.
    let DocumentStatus::Document(doc) = handle.status() else {
        return Err("no document".into());
    };
    for id in &ids {
        let mut data = Map::new();
        data.insert(
            "aa:pdf".into(),
            serde_json::json!({"nm": "aa-01937c1e7a2b", "origin": "app"}),
        );
        markups.store.write(Change {
            op: Op::Patch,
            t: ObjectType::Annotation,
            id: *id,
            doc: Some(doc),
            base: None,
            data: Some(data),
        })?;
    }
    let target = fixture.dir.0.join("Kopie.pdf");
    let embedded = markups.embed_copy(
        &handle,
        &document,
        &fixture.root.join("Skript.pdf"),
        &target,
        false,
    )?;
    assert_eq!(embedded.written, 2);
    let found = embedded_annotations(&fixture, &target)?;
    let names: Vec<&String> = found.keys().collect();
    let mut expected: Vec<String> = ids.iter().map(|id| pdf_nm(*id)).collect();
    expected.sort();
    assert_eq!(names, expected.iter().collect::<Vec<_>>());
    assert_ne!(expected[0], expected[1]);
    Ok(())
}

#[test]
fn embed_copy_refuses_a_changed_file_and_the_original_and_skips_an_empty_one() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let source = fixture.root.join("Skript.pdf");
    let target = fixture.dir.0.join("Kopie.pdf");
    // Nothing to write: no file.
    assert_eq!(
        markups.embed_copy(&handle, &document, &source, &target, false)?,
        Embedded::default()
    );
    assert!(!target.exists());
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    assert!(matches!(
        markups.embed_copy(&handle, &document, &source, &source, false),
        Err(MarkupError::Invalid(_))
    ));
    fs::write(&source, text_pdf(&["Ein Wort hier, geändert"]))?;
    assert_eq!(
        markups.embed_copy(&handle, &document, &source, &target, false),
        Err(MarkupError::FileChanged)
    );
    assert!(!target.exists());
    Ok(())
}

#[test]
fn embed_copy_names_the_generator_writes_a_lost_original_and_keeps_the_copy_private() -> TestResult
{
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let suggested = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let taken_over = markups.create(
        &handle,
        &document,
        Selection {
            page: 0,
            start: 0,
            end: 3,
        },
        StyleKind::Underline,
        "#30D158",
    )?;
    let DocumentStatus::Document(doc) = handle.status() else {
        return Err("no document".into());
    };
    for (id, key, value) in [
        (
            suggested.markup.id,
            "generator",
            serde_json::json!({"name": "Testmodell"}),
        ),
        (
            taken_over.markup.id,
            "aa:pdf",
            serde_json::json!({"nm": "fremd-1", "origin": "pdf"}),
        ),
    ] {
        let mut data = Map::new();
        data.insert(key.into(), value);
        markups.store.write(Change {
            op: Op::Patch,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base: None,
            data: Some(data),
        })?;
    }
    let source = fixture.root.join("Skript.pdf");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600))?;
    }
    let target = fixture.dir.0.join("Kopie.pdf");
    assert_eq!(
        markups.embed_copy(&handle, &document, &source, &target, false)?,
        Embedded {
            written: 2,
            skipped: 0,
            removed: 0
        }
    );
    // The one taken over has no original in the file: written with its key (#47).
    let found = embedded_annotations(&fixture, &target)?;
    assert_eq!(found.len(), 2);
    assert_eq!(found["fremd-1"].subtype.name(), "Underline");
    let annotation = &found[&pdf_nm(suggested.markup.id)];
    assert_eq!(annotation.author.as_deref(), Some("Testmodell"));
    let opacity = annotation.opacity.ok_or("no opacity")?;
    assert!(
        (f64::from(opacity) - HIGHLIGHT_OPACITY).abs() < 0.01,
        "{opacity}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(fs::metadata(&target)?.permissions().mode() & 0o777, 0o600);
    }
    let left: Vec<String> = fs::read_dir(&fixture.dir.0)?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".embedding"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    Ok(())
}

#[test]
fn the_live_export_writes_only_its_region_and_only_for_its_device() -> TestResult {
    use annotate_export::live::{BEGIN, END};
    use annotate_export::{LiveExports, STANDARD_TEMPLATE, Template};

    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    drop(document);

    let target_dir = fixture.dir.0.join("Vault");
    fs::create_dir_all(&target_dir)?;
    let target = FsFiles::new(&target_dir);
    let exports = LiveExports::open(&fixture.dir.0.join("a"))?;
    exports.set_target("lib", Vec::new(), "/Vault", "Standard", true)?;
    let template = Template::parse(STANDARD_TEMPLATE)?;
    let run = |force: bool| {
        markups.live_export(
            &fixture.session,
            &target,
            &exports,
            "lib",
            &template,
            STANDARD_TEMPLATE,
            "2026-12-16",
            force,
        )
    };

    // First run writes the file, the second one nothing.
    let first = run(false)?;
    assert_eq!(first.written, vec!["Skript.md".to_owned()], "{first:?}");
    assert_eq!(first.files, 1);
    let file = target_dir.join("Skript.md");
    let text = fs::read_to_string(&file)?;
    assert!(text.starts_with("---\ntitle: \"Skript\""), "{text}");
    assert!(text.contains(BEGIN) && text.contains(END) && text.contains("> Wort"));
    let second = run(false)?;
    assert!(second.written.is_empty());
    assert_eq!(second.unchanged, 1);

    // Own text around the region stays when a new note comes.
    let own = text
        .replace(BEGIN, &format!("Eigener Text davor\n{BEGIN}"))
        .replace(
            &format!("{END}\n"),
            &format!("{END}\nEigener Text danach\n"),
        );
    fs::write(&file, &own)?;
    markups.set_note(created.markup.id, Some("Neue Notiz"), &[])?;
    let third = run(false)?;
    assert_eq!(third.written, vec!["Skript.md".to_owned()]);
    let text = fs::read_to_string(&file)?;
    assert!(text.contains("Eigener Text davor\n<!-- amiscara-annotate:begin -->"));
    assert!(text.ends_with("<!-- amiscara-annotate:end -->\nEigener Text danach\n"));
    assert!(text.contains("Neue Notiz"));

    // Forced, the same text is written as unchanged.
    let forced = run(true)?;
    assert!(forced.written.is_empty());
    assert_eq!(forced.unchanged, 1);

    // A second device with the same target leaves the file alone and names the first one.
    let other = fixture.device("b")?;
    let markups_b = library(fixture.open(&other, "b-cache", false)?)?;
    markups_b.refresh()?;
    let exports_b = LiveExports::open(&fixture.dir.0.join("b"))?;
    exports_b.set_target("lib", Vec::new(), "/Vault", "Standard", true)?;
    let report = markups_b.live_export(
        &fixture.session,
        &target,
        &exports_b,
        "lib",
        &template,
        STANDARD_TEMPLATE,
        "2026-12-17",
        false,
    )?;
    assert!(report.written.is_empty());
    assert_eq!(
        report.problems,
        vec![LiveProblem {
            document: "Skript.pdf".into(),
            file: Some("Skript.md".into()),
            kind: LiveProblemKind::OtherDevice(device.device()),
        }]
    );
    assert_eq!(fs::read_to_string(&file)?, text);
    // Unchanged, the next run names the other device again without reading the PDF (gone
    // meanwhile, it would be another problem).
    let away = fixture.root.join("Skript.weg");
    fs::rename(fixture.root.join("Skript.pdf"), &away)?;
    let again = markups_b.live_export(
        &fixture.session,
        &target,
        &exports_b,
        "lib",
        &template,
        STANDARD_TEMPLATE,
        "2026-12-17",
        false,
    )?;
    assert_eq!(again.problems, report.problems);
    assert_eq!(fs::read_to_string(&file)?, text);
    fs::rename(&away, fixture.root.join("Skript.pdf"))?;
    Ok(())
}

/// A target in memory where another program (a note app) saves the file `edit` names while
/// a run is between reading and writing it.
#[derive(Default)]
struct Racing {
    inner: crate::testing::FakeFiles,
    /// Reads of the export file in this run.
    reads: AtomicUsize,
    /// Text appended to the file right before its second read.
    on_reread: std::sync::Mutex<Option<String>>,
    /// Content put under a name right before the run creates it there.
    on_create: std::sync::Mutex<Option<(String, String)>>,
}

impl LibraryFiles for Racing {
    fn list(&self) -> Result<Vec<annotate_store::FileEntry>, FileError> {
        self.inner.list()
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        if self.reads.fetch_add(1, Ordering::SeqCst) == 1
            && let Some(line) = self.on_reread.lock().ok().and_then(|mut e| e.take())
        {
            let text = self.inner.content(path) + &line;
            self.inner.put(path, &text, FileState::Local);
        }
        self.inner.read_from(path, offset)
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.inner.append(path, data)
    }

    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        let early = self.on_create.lock().ok().and_then(|mut e| e.take());
        if let Some((name, text)) = early {
            self.inner.put(&name, &text, FileState::Local);
        }
        self.inner.create_new(path, data)
    }

    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.inner.replace(path, data)
    }

    fn remove(&self, path: &str) -> Result<bool, FileError> {
        LibraryFiles::remove(&self.inner, path)
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        self.inner.start_download(path)
    }
}

#[test]
fn the_live_export_leaves_foreign_broken_and_busy_files_alone() -> TestResult {
    use annotate_export::live::{BEGIN, END};
    use annotate_export::{LiveExports, STANDARD_TEMPLATE, Template};

    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let created = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    drop(document);

    let target = Racing::default();
    let exports = LiveExports::open(&fixture.dir.0.join("a"))?;
    exports.set_target("lib", Vec::new(), "/Vault", "Standard", true)?;
    let template = Template::parse(STANDARD_TEMPLATE)?;
    let run = |today: &str, force: bool| {
        target.reads.store(0, Ordering::SeqCst);
        markups.live_export(
            &fixture.session,
            &target,
            &exports,
            "lib",
            &template,
            STANDARD_TEMPLATE,
            today,
            force,
        )
    };
    let mut note = 0;
    let mut change = || {
        note += 1;
        markups.set_note(created.markup.id, Some(&format!("Notiz {note}")), &[])
    };

    // A note of the user with the same name stays; the export takes the next name. Here it
    // appears only between looking for the name and creating the file.
    let foreign = "Meine eigene Notiz zum Skript\n";
    *target.on_create.lock().map_err(|_| "lock")? = Some(("Skript.md".into(), foreign.into()));
    let first = run("2026-12-16", false)?;
    assert_eq!(first.written, vec!["Skript 2.md".to_owned()], "{first:?}");
    assert_eq!(target.inner.content("Skript.md"), foreign);
    assert!(
        target
            .inner
            .content("Skript 2.md")
            .contains("exported: 2026-12-16")
    );

    // Saved by a note app between reading and replacing: merged once more, nothing lost.
    change()?;
    *target.on_reread.lock().map_err(|_| "lock")? = Some("Gerade getippt\n".into());
    let busy = run("2026-12-16", false)?;
    assert_eq!(busy.written, vec!["Skript 2.md".to_owned()], "{busy:?}");
    let text = target.inner.content("Skript 2.md");
    assert!(
        text.ends_with(&format!("{END}\nGerade getippt\n")),
        "{text}"
    );
    assert!(text.contains("Notiz 1"));

    // The front matter follows the export while untouched, and stays once the user added to it.
    change()?;
    run("2026-12-17", false)?;
    let text = target.inner.content("Skript 2.md");
    assert!(text.contains("exported: 2026-12-17"), "{text}");
    let own = text.replacen("---\n", "---\nstatus: gelesen\n", 1);
    target.inner.put("Skript 2.md", &own, FileState::Local);
    change()?;
    run("2026-12-18", false)?;
    let text = target.inner.content("Skript 2.md");
    assert!(text.contains("status: gelesen\n") && text.contains("exported: 2026-12-17"));
    assert!(text.contains("Notiz 3"));

    // Markers gone from the file of the last run: reported, not written, no second file.
    let bare = text.replace(BEGIN, "").replace(END, "");
    target.inner.put("Skript 2.md", &bare, FileState::Local);
    change()?;
    let broken = run("2026-12-18", false)?;
    let expected = vec![LiveProblem {
        document: "Skript.pdf".into(),
        file: Some("Skript 2.md".into()),
        kind: LiveProblemKind::Broken,
    }];
    assert_eq!(broken.problems, expected);
    assert_eq!(target.inner.content("Skript 2.md"), bare);
    assert!(target.inner.list()?.iter().all(|e| e.path != "Skript 3.md"));

    // Not UTF-8: the same, its bytes stay.
    let latin1 = b"Caf\xe9\n".to_vec();
    target
        .inner
        .put_bytes("Skript 2.md", latin1.clone(), FileState::Local);
    let odd = run("2026-12-18", true)?;
    assert_eq!(odd.problems, expected);
    assert_eq!(target.inner.read_from("Skript 2.md", 0)?, latin1);

    // In the cloud only: named every run, also unchanged, and written once it is there.
    LibraryFiles::remove(&target.inner, "Skript 2.md")?;
    target.inner.with(|fake| {
        fake.read_errors
            .insert("Skript 2.md".into(), FileError::NotDownloaded);
    });
    let away = run("2026-12-18", true)?;
    assert_eq!(away.problems[0].kind, LiveProblemKind::NotDownloaded);
    let still = run("2026-12-18", false)?;
    assert_eq!(still.problems, away.problems);
    target.inner.with(|fake| fake.read_errors.clear());
    let back = run("2026-12-18", false)?;
    assert_eq!(back.written, vec!["Skript 2.md".to_owned()], "{back:?}");
    assert!(target.inner.content("Skript 2.md").contains("Notiz 4"));
    Ok(())
}

/// `/NM` of the annotations of a page, sorted with doubles, and their contents by `/NM`.
type Names = (Vec<String>, std::collections::BTreeMap<String, String>);

/// The [`Names`] PDFium reads on page 1 of the file at `path`.
fn names_in(fixture: &Fixture, path: &Path) -> Result<Names, Box<dyn Error>> {
    let list = fixture.session.open(path, None)?.pdf_annotations(0)?;
    let mut names: Vec<String> = list.iter().filter_map(|a| a.nm.clone()).collect();
    names.sort();
    let contents = list
        .into_iter()
        .filter_map(|a| Some((a.nm?, a.contents.unwrap_or_default())))
        .collect();
    Ok((names, contents))
}

#[test]
fn embed_original_twice_writes_each_annotation_once() -> TestResult {
    let fixture = Fixture::new()?;
    let kept = "<< /Type /Annot /Subtype /Square /NM (fremd-a) /Rect [20 20 80 60] /C [0 0 1] >>";
    let changed =
        "<< /Type /Annot /Subtype /Text /NM (fremd-b) /Rect [100 20 120 40] /Contents (Alt) >>";
    let deleted =
        "<< /Type /Annot /Subtype /Text /NM (fremd-c) /Rect [140 20 160 40] /Contents (Weg) >>";
    let path = fixture.root.join("Notizen.pdf");
    fs::write(&path, pdf_with_annots(&[kept, changed, deleted], None))?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    let document = fixture.document("Notizen.pdf")?;
    assert_eq!(counts(&markups.import_pdf(&handle, &document)?).0, 3);
    let doc = doc_of(&handle)?;
    let shown = markups.markups(&handle, &document)?;
    let by_note = |text: &str| {
        shown
            .iter()
            .find(|m| m.note.as_deref() == Some(text))
            .map(|m| m.id)
            .ok_or(format!("no markup {text}"))
    };
    let (changed_id, deleted_id) = (by_note("Alt")?, by_note("Weg")?);
    let note = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 200.0, y: 50.0 },
        "#BF5AF2",
        Some("Eins"),
        None,
    )?;
    let rect = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Rect,
        ShapeGeometry::Rect {
            left: 220.0,
            top: 100.0,
            right: 280.0,
            bottom: 150.0,
        },
        "#30D158",
        None,
        None,
    )?;
    let original = fs::read(&path)?;
    let first = markups.embed_original(&handle, &document)?;
    assert_eq!(
        first.embedded,
        Embedded {
            written: 2,
            skipped: 3,
            removed: 0
        }
    );
    let once = fs::read(&path)?;
    assert!(once.starts_with(&original));
    assert_eq!(first.sha256, annotate_store::sha256_hex(&once));
    // The file names the document, and the new version is a known one of it.
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Document(doc));
    assert!(!handle.is_new_version());
    assert_eq!(handle.facts().embedded, Some(doc));
    let document = fixture.document("Notizen.pdf")?;
    assert_eq!(counts(&markups.import_pdf(&handle, &document)?).0, 0);
    assert_eq!(markups.markups(&handle, &document)?.len(), 5);

    // The note of the app and one taken over changed, one of each deleted.
    markups.set_note(note.markup.id, Some("Zwei"), &[])?;
    markups.set_note(changed_id, Some("Neu"), &[])?;
    markups.delete(deleted_id)?;
    markups.delete(rect.markup.id)?;
    let second = markups.embed_original(&handle, &document)?;
    assert_eq!(
        second.embedded,
        Embedded {
            written: 2,
            skipped: 1,
            // The note and the rectangle of the app, the changed and the deleted original.
            removed: 4
        }
    );
    let twice = fs::read(&path)?;
    assert!(twice.starts_with(&once));
    if let Some(out) = std::env::var_os("AMISCARA_EMBED_OUT") {
        let out = PathBuf::from(out);
        fs::create_dir_all(&out)?;
        fs::write(out.join("zweimal.pdf"), &twice)?;
    }
    let (names, contents) = names_in(&fixture, &path)?;
    let note_nm = pdf_nm(note.markup.id);
    let mut expected = vec![note_nm.clone(), "fremd-a".into(), "fremd-b".into()];
    expected.sort();
    assert_eq!(names, expected, "every /NM once");
    assert_eq!(contents["fremd-b"], "Neu");
    assert_eq!(contents[&note_nm], "Zwei");
    // The one taken over and unchanged stands as it was, the same object: not written
    // again, in neither spelling.
    let fremd_a =
        |bytes: &[u8]| count_of(bytes, b"/NM (fremd-a)") + count_of(bytes, b"/NM(fremd-a)");
    assert_eq!(fremd_a(&original), 1);
    assert_eq!(fremd_a(&twice), 1);

    // Opened again, nothing is taken over and nothing shows twice.
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    let document = fixture.document("Notizen.pdf")?;
    let import = markups.import_pdf(&handle, &document)?;
    assert_eq!((import.added, import.known), (0, 3));
    assert_eq!(markups.markups(&handle, &document)?.len(), 3);
    // Nothing to change: no file, no line.
    let lines = fixture.logs_of(device.device());
    assert_eq!(
        markups.embed_original(&handle, &document)?.sha256,
        handle.facts().sha256
    );
    assert_eq!(fs::read(&path)?, twice);
    assert_eq!(fixture.logs_of(device.device()), lines);
    Ok(())
}

fn count_of(bytes: &[u8], part: &[u8]) -> usize {
    bytes
        .windows(part.len())
        .filter(|window| *window == part)
        .count()
}

#[test]
fn undo_embedding_cuts_off_or_takes_out_the_own_annotations() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    let original = fs::read(&path)?;
    assert_eq!(markups.undo_embedding(&handle)?, Undone::Nothing);

    // Nothing changed the file after embedding: cut off, byte for byte.
    markups.embed_original(&handle, &document)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(markups.undo_embedding(&handle)?, Undone::Cut);
    assert_eq!(fs::read(&path)?, original);
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Document(doc));
    assert!(!handle.is_new_version());

    // Another program appended an update: only the own annotations go.
    let document = fixture.document("Skript.pdf")?;
    markups.embed_original(&handle, &document)?;
    let foreign = annotate_pdfwrite::append_annotations(
        &fs::read(&path)?,
        &[annotate_pdfwrite::EmbedAnnotation {
            page: 0,
            nm: "fremd-x".into(),
            author: None,
            modified: None,
            color: [0.0, 0.0, 1.0],
            opacity: 1.0,
            contents: Some("Fremd".into()),
            subject: None,
            shape: annotate_pdfwrite::EmbedShape::Note { x: 30.0, y: 30.0 },
        }],
    )?;
    fs::write(&path, &foreign)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Document(doc));
    assert_eq!(markups.undo_embedding(&handle)?, Undone::Removed(1));
    let after = fs::read(&path)?;
    assert!(after.starts_with(&foreign));
    assert_eq!(names_in(&fixture, &path)?.0, ["fremd-x"]);
    // Taking out again finds nothing of the app.
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(markups.undo_embedding(&handle)?, Undone::Nothing);
    assert_eq!(fs::read(&path)?, after);
    Ok(())
}

#[test]
fn nothing_is_embedded_onto_a_page_the_engine_could_not_list() {
    let on = |page: u32| annotate_pdfwrite::EmbedAnnotation {
        page,
        nm: format!("aa-{page}"),
        author: None,
        modified: None,
        color: [0.0, 0.0, 1.0],
        opacity: 1.0,
        contents: None,
        subject: None,
        shape: annotate_pdfwrite::EmbedShape::Note { x: 30.0, y: 30.0 },
    };
    let mut items = vec![on(0), on(1), on(1), on(2)];
    let unread = std::collections::BTreeSet::from([1]);
    assert_eq!(super::embed::keep_read_pages(&mut items, &unread), 2);
    assert_eq!(
        items.iter().map(|item| item.page).collect::<Vec<_>>(),
        [0, 2]
    );
}

#[test]
fn an_embedded_annotation_deleted_for_good_goes_with_the_next_embedding() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let gone = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    markups.embed_original(&handle, &document)?;
    assert_eq!(names_in(&fixture, &path)?.0, [pdf_nm(gone.markup.id)]);
    markups.delete(gone.markup.id)?;
    markups
        .store
        .purge(ObjectType::Annotation, gone.markup.id, Some(doc))?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let again = markups.embed_original(&handle, &document)?;
    assert_eq!(again.embedded.removed, 1);
    assert!(names_in(&fixture, &path)?.0.is_empty());

    // Taken out after a foreign change as well.
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let later = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#30D158")?;
    markups.embed_original(&handle, &document)?;
    let foreign = annotate_pdfwrite::append_annotations(
        &fs::read(&path)?,
        &[annotate_pdfwrite::EmbedAnnotation {
            page: 0,
            nm: "fremd-x".into(),
            author: None,
            modified: None,
            color: [0.0, 0.0, 1.0],
            opacity: 1.0,
            contents: None,
            subject: None,
            shape: annotate_pdfwrite::EmbedShape::Note { x: 30.0, y: 30.0 },
        }],
    )?;
    fs::write(&path, &foreign)?;
    markups.delete(later.markup.id)?;
    markups
        .store
        .purge(ObjectType::Annotation, later.markup.id, Some(doc))?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(markups.undo_embedding(&handle)?, Undone::Removed(1));
    assert_eq!(names_in(&fixture, &path)?.0, ["fremd-x"]);
    Ok(())
}

#[test]
fn an_own_annotation_deleted_for_good_stays_in_a_file_naming_no_document() -> TestResult {
    stays_after_purge(None)?;
    // Nor one that names a document of another group.
    stays_after_purge(Some("urn:uuid:0190a000-0000-7000-8000-000000000001"))
}

/// An own annotation deleted for good, in the file of its document whose
/// `/AmiscaraDocID` is `named`, stays there when embedding again.
fn stays_after_purge(named: Option<&str>) -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let gone = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    markups.delete(gone.markup.id)?;
    markups
        .store
        .purge(ObjectType::Annotation, gone.markup.id, Some(doc))?;
    // The file carries its `/NM`, but not the id of this group: which document it came
    // from is not known, so it stays.
    let stray = format!(
        "<< /Type /Annot /Subtype /Square /NM ({}) /Rect [20 20 80 60] /C [0 0 1] >>",
        pdf_nm(gone.markup.id)
    );
    fs::write(&path, pdf_with_annots(&[&stray], named))?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle.status(), DocumentStatus::Document(doc));
    let document = fixture.document("Skript.pdf")?;
    let mine = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 200.0, y: 50.0 },
        "#BF5AF2",
        Some("Neu"),
        None,
    )?;
    let embedded = markups.embed_original(&handle, &document)?;
    assert_eq!(embedded.embedded.removed, 0);
    let mut expected = vec![pdf_nm(gone.markup.id), pdf_nm(mine.markup.id)];
    expected.sort();
    assert_eq!(names_in(&fixture, &path)?.0, expected);
    Ok(())
}

#[test]
fn a_file_changed_since_it_was_identified_is_not_written() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let mut other = fs::read(&path)?;
    other.extend_from_slice(b"\n% another program\n");
    fs::write(&path, &other)?;
    assert!(matches!(
        markups.embed_original(&handle, &document),
        Err(MarkupError::FileChanged)
    ));
    assert_eq!(fs::read(&path)?, other);

    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.embed_original(&handle, &document)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let mut changed = fs::read(&path)?;
    changed.extend_from_slice(b"\n% again\n");
    fs::write(&path, &changed)?;
    assert!(matches!(
        markups.undo_embedding(&handle),
        Err(MarkupError::FileChanged)
    ));
    assert_eq!(fs::read(&path)?, changed);
    Ok(())
}

/// The files of the library on the disk, where another program appends to the file
/// `armed` names right before it is read the second time after arming: between the read
/// the embedding builds on and the one right before replacing.
struct ChangedWhileWriting {
    inner: FsFiles,
    root: PathBuf,
    armed: std::sync::Mutex<Option<String>>,
    reads: AtomicUsize,
}

impl ChangedWhileWriting {
    fn arm(&self, path: &str) {
        self.reads.store(0, Ordering::SeqCst);
        if let Ok(mut armed) = self.armed.lock() {
            *armed = Some(path.to_owned());
        }
    }
}

impl LibraryFiles for ChangedWhileWriting {
    fn list(&self) -> Result<Vec<annotate_store::FileEntry>, FileError> {
        self.inner.list()
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        let armed = self
            .armed
            .lock()
            .ok()
            .is_some_and(|armed| armed.as_deref() == Some(path));
        if armed && self.reads.fetch_add(1, Ordering::SeqCst) == 1 {
            let mut bytes =
                fs::read(self.root.join(path)).map_err(|err| FileError::Io(err.to_string()))?;
            bytes.extend_from_slice(b"\n% saved meanwhile\n");
            fs::write(self.root.join(path), bytes).map_err(|err| FileError::Io(err.to_string()))?;
        }
        self.inner.read_from(path, offset)
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.inner.append(path, data)
    }

    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        self.inner.create_new(path, data)
    }

    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.inner.replace(path, data)
    }

    fn remove(&self, path: &str) -> Result<bool, FileError> {
        LibraryFiles::remove(&self.inner, path)
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        self.inner.start_download(path)
    }
}

#[test]
fn a_file_changed_while_embedding_is_not_replaced() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let device = fixture.device("a")?;
    let files = Arc::new(ChangedWhileWriting {
        inner: FsFiles::new(&fixture.root),
        root: fixture.root.clone(),
        armed: std::sync::Mutex::new(None),
        reads: AtomicUsize::new(0),
    });
    let shared: Arc<dyn LibraryFiles> = files.clone();
    let markups =
        library(device.open_library(shared, &fixture.dir.0.join("a-cache"), true, &defaults())?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    files.arm("Skript.pdf");
    assert!(matches!(
        markups.embed_original(&handle, &document),
        Err(MarkupError::FileChanged)
    ));
    let meanwhile = fs::read(&path)?;
    assert!(meanwhile.ends_with(b"% saved meanwhile\n"));
    assert!(!contains_nm(&meanwhile));

    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.embed_original(&handle, &document)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    files.arm("Skript.pdf");
    assert!(matches!(
        markups.undo_embedding(&handle),
        Err(MarkupError::FileChanged)
    ));
    assert!(fs::read(&path)?.ends_with(b"% saved meanwhile\n"));
    assert!(contains_nm(&fs::read(&path)?));
    Ok(())
}

/// The files of the library on the disk, where the steps after replacing a file fail, as on
/// a full disk: from then on only `room` more lines are appended until `mend`, and with
/// `late` the replacing itself reports an error after the new file stands there.
struct FailsAfterReplacing {
    inner: FsFiles,
    late: bool,
    room: usize,
    left: AtomicUsize,
}

impl FailsAfterReplacing {
    fn new(root: &Path, late: bool, room: usize) -> Self {
        Self {
            inner: FsFiles::new(root),
            late,
            room,
            left: AtomicUsize::new(usize::MAX),
        }
    }

    fn mend(&self) {
        self.left.store(usize::MAX, Ordering::SeqCst);
    }
}

impl LibraryFiles for FailsAfterReplacing {
    fn list(&self) -> Result<Vec<annotate_store::FileEntry>, FileError> {
        self.inner.list()
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        self.inner.read_from(path, offset)
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        match self.left.load(Ordering::SeqCst) {
            0 => return Err(FileError::Io("no space left".into())),
            usize::MAX => {}
            left => self.left.store(left - 1, Ordering::SeqCst),
        }
        self.inner.append(path, data)
    }

    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        self.inner.create_new(path, data)
    }

    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.inner.replace(path, data)?;
        if path.ends_with(".pdf") {
            self.left.store(self.room, Ordering::SeqCst);
            if self.late {
                return Err(FileError::Io("folder not synced".into()));
            }
        }
        Ok(())
    }

    fn remove(&self, path: &str) -> Result<bool, FileError> {
        LibraryFiles::remove(&self.inner, path)
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        self.inner.start_download(path)
    }
}

/// The file is replaced before its version goes into the log: what fails then is no failed
/// embedding (#329).
#[test]
fn a_failure_after_replacing_the_file_is_no_failed_embedding() -> TestResult {
    for late in [false, true] {
        let fixture = Fixture::new()?;
        let path = fixture.root.join("Skript.pdf");
        let device = fixture.device("a")?;
        let files = Arc::new(FailsAfterReplacing::new(&fixture.root, late, 0));
        let shared: Arc<dyn LibraryFiles> = files.clone();
        let markups = library(device.open_library(
            shared,
            &fixture.dir.0.join("a-cache"),
            true,
            &defaults(),
        )?)?;
        markups.set_auto_embed(true)?;
        let handle = markups.identify(&fixture.session, "Skript.pdf")?;
        let document = fixture.document("Skript.pdf")?;
        markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
        let doc = doc_of(&handle)?;
        let original = fs::read(&path)?;

        // Closing the document: written, as the file says, with a hint on the version.
        assert_eq!(
            markups.auto_embed_original(&handle, &document),
            AutoEmbedded::Written(1),
            "late: {late}"
        );
        let embedded = fs::read(&path)?;
        assert!(contains_nm(&embedded));
        // One for the version, with `late` one more for the replacing.
        assert_eq!(embed_hints(&device), 1 + usize::from(late));
        assert!(!markups.known_version(doc, &annotate_store::sha256_hex(&embedded))?);

        // Opened again it is the same document, and once there is space its version is noted.
        let handle = markups.identify(&fixture.session, "Skript.pdf")?;
        assert_eq!(doc_of(&handle)?, doc);
        assert!(!handle.is_new_version());
        let document = fixture.document("Skript.pdf")?;
        markups.reanchor(&handle, &document)?;
        assert!(!markups.known_version(doc, &annotate_store::sha256_hex(&embedded))?);
        files.mend();
        assert_eq!(markups.reanchor(&handle, &document)?.found, 1);
        assert!(markups.known_version(doc, &annotate_store::sha256_hex(&embedded))?);

        // The same by hand and when taking it back.
        markups.create_shape(
            &handle,
            &document,
            0,
            StyleKind::Note,
            ShapeGeometry::Point { x: 200.0, y: 50.0 },
            "#BF5AF2",
            Some("Notiz"),
            None,
        )?;
        let again = markups.embed_original(&handle, &document)?;
        assert_eq!(again.embedded.written, 1);
        assert_eq!(again.sha256, annotate_store::sha256_hex(&fs::read(&path)?));
        files.mend();
        let handle = markups.identify(&fixture.session, "Skript.pdf")?;
        assert_eq!(markups.undo_embedding(&handle)?, Undone::Cut);
        assert_eq!(fs::read(&path)?, embedded);
        files.mend();
        let handle = markups.identify(&fixture.session, "Skript.pdf")?;
        assert_eq!(markups.undo_embedding(&handle)?, Undone::Cut);
        assert_eq!(fs::read(&path)?, original);
    }
    Ok(())
}

/// The version is the first line after replacing: with room for only one, the file is a
/// known version though the other facts are still those before (#329).
#[test]
fn the_version_is_noted_before_the_facts_of_the_file() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let files: Arc<dyn LibraryFiles> = Arc::new(FailsAfterReplacing::new(&fixture.root, false, 1));
    let cache = fixture.dir.0.join("a-cache");
    let markups = library(device.open_library(files, &cache, true, &defaults())?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    let sha256 = markups.embed_original(&handle, &document)?.sha256;
    let rows = markups.store.documents()?;
    let row = rows.iter().find(|row| row.id == doc).ok_or("no document")?;
    assert!(row.versions.contains(&sha256));
    assert_eq!(row.sha256, handle.facts().sha256);
    assert_eq!(embed_hints(&device), 1);
    Ok(())
}

/// An error of the replacing alone, after the new file stands there, is a hint too (#329).
#[test]
fn a_late_error_of_replacing_the_file_is_a_hint() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let files: Arc<dyn LibraryFiles> =
        Arc::new(FailsAfterReplacing::new(&fixture.root, true, usize::MAX));
    let cache = fixture.dir.0.join("a-cache");
    let markups = library(device.open_library(files, &cache, true, &defaults())?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    let sha256 = markups.embed_original(&handle, &document)?.sha256;
    assert!(markups.known_version(doc, &sha256)?);
    assert_eq!(embed_hints(&device), 1);
    Ok(())
}

/// A document without a markup on text gets the version noted later as well (#329).
#[test]
fn a_document_of_notes_gets_its_embedded_version_noted_later() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let files = Arc::new(FailsAfterReplacing::new(&fixture.root, false, 0));
    let shared: Arc<dyn LibraryFiles> = files.clone();
    let cache = fixture.dir.0.join("a-cache");
    let markups = library(device.open_library(shared, &cache, true, &defaults())?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 200.0, y: 50.0 },
        "#BF5AF2",
        Some("Notiz"),
        None,
    )?;
    let doc = doc_of(&handle)?;
    let sha256 = markups.embed_original(&handle, &document)?.sha256;
    assert!(!markups.known_version(doc, &sha256)?);
    files.mend();
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(doc_of(&handle)?, doc);
    markups.reanchor(&handle, &fixture.document("Skript.pdf")?)?;
    assert!(markups.known_version(doc, &sha256)?);
    Ok(())
}

/// Whether `bytes` hold an `/NM` of the app.
fn contains_nm(bytes: &[u8]) -> bool {
    count_of(bytes, b"/NM(aa-") + count_of(bytes, b"/NM (aa-") > 0
}

#[test]
fn an_annotation_of_another_document_stays_in_the_file_it_was_copied_into() -> TestResult {
    let fixture = Fixture::new()?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    let theirs = markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let skript = doc_of(&handle)?;
    // A file with the annotation of `Skript.pdf`, as if a copy of it became a document of
    // its own.
    let copied = format!(
        "<< /Type /Annot /Subtype /Square /NM ({}) /Rect [20 20 80 60] /C [0 0 1] >>",
        pdf_nm(theirs.markup.id)
    );
    let path = fixture.root.join("Kopie.pdf");
    fs::write(&path, pdf_with_annots(&[&copied], None))?;
    let handle = markups.identify(&fixture.session, "Kopie.pdf")?;
    let document = fixture.document("Kopie.pdf")?;
    assert_eq!(counts(&markups.import_pdf(&handle, &document)?).0, 1);
    let mine = markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 200.0, y: 50.0 },
        "#BF5AF2",
        Some("Eigen"),
        None,
    )?;
    let first = markups.embed_original(&handle, &document)?;
    assert_eq!(first.embedded.removed, 0);
    let mut expected = vec![pdf_nm(theirs.markup.id), pdf_nm(mine.markup.id)];
    expected.sort();
    assert_eq!(names_in(&fixture, &path)?.0, expected);
    // Deleted for good in `Skript.pdf`, it stays an original here, though the file now
    // names this document.
    markups.delete(theirs.markup.id)?;
    markups
        .store
        .purge(ObjectType::Annotation, theirs.markup.id, Some(skript))?;
    let handle = markups.identify(&fixture.session, "Kopie.pdf")?;
    let document = fixture.document("Kopie.pdf")?;
    let again = markups.embed_original(&handle, &document)?;
    assert_eq!(again.embedded.removed, 0);
    assert_eq!(names_in(&fixture, &path)?.0, expected);
    // Taken out after a foreign change, only the own one goes.
    let foreign = annotate_pdfwrite::append_annotations(
        &fs::read(&path)?,
        &[annotate_pdfwrite::EmbedAnnotation {
            page: 0,
            nm: "fremd-x".into(),
            author: None,
            modified: None,
            color: [0.0, 0.0, 1.0],
            opacity: 1.0,
            contents: None,
            subject: None,
            shape: annotate_pdfwrite::EmbedShape::Note { x: 30.0, y: 30.0 },
        }],
    )?;
    fs::write(&path, &foreign)?;
    let handle = markups.identify(&fixture.session, "Kopie.pdf")?;
    assert_eq!(markups.undo_embedding(&handle)?, Undone::Removed(1));
    let mut expected = vec![pdf_nm(theirs.markup.id), "fremd-x".to_owned()];
    expected.sort();
    assert_eq!(names_in(&fixture, &path)?.0, expected);
    Ok(())
}

#[test]
fn a_signed_pdf_is_embedded_only_into_a_confirmed_copy() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Signiert.pdf");
    fs::write(
        &path,
        pdf_with(&[], None, "/AcroForm << /SigFlags 3 /Fields [] >> "),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Signiert.pdf")?;
    let document = fixture.document("Signiert.pdf")?;
    markups.create_shape(
        &handle,
        &document,
        0,
        StyleKind::Note,
        ShapeGeometry::Point { x: 100.0, y: 50.0 },
        "#BF5AF2",
        Some("Notiz"),
        None,
    )?;
    let original = fs::read(&path)?;
    assert_eq!(
        markups.embed_original(&handle, &document),
        Err(MarkupError::Signed)
    );
    assert_eq!(markups.undo_embedding(&handle), Err(MarkupError::Signed));
    assert_eq!(fs::read(&path)?, original);
    let target = fixture.dir.0.join("Signiert-Kopie.pdf");
    assert_eq!(
        markups.embed_copy(&handle, &document, &path, &target, false),
        Err(MarkupError::Signed)
    );
    assert!(!target.exists());
    assert_eq!(
        markups
            .embed_copy(&handle, &document, &path, &target, true)?
            .written,
        1
    );
    assert!(fs::read(&target)?.starts_with(&original));
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

#[test]
fn an_original_whose_double_nm_became_single_stays_known() -> TestResult {
    let fixture = Fixture::new()?;
    let first = "<< /Type /Annot /Subtype /Text /NM (doppelt) /Rect [20 20 40 40] /Contents (A) >>";
    let second =
        "<< /Type /Annot /Subtype /Text /NM (doppelt) /Rect [60 20 80 40] /Contents (B) >>";
    let path = fixture.root.join("Notizen.pdf");
    fs::write(&path, pdf_with_annots(&[first, second], None))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    let document = fixture.document("Notizen.pdf")?;
    assert_eq!(counts(&markups.import_pdf(&handle, &document)?).0, 2);
    let shown = markups.markups(&handle, &document)?;
    let a = shown
        .iter()
        .find(|m| m.note.as_deref() == Some("A"))
        .ok_or("no A")?;
    markups.delete(a.id)?;
    let embedded = markups.embed_original(&handle, &document)?;
    assert_eq!(
        embedded.embedded,
        Embedded {
            written: 0,
            skipped: 1,
            removed: 1
        }
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
    }
    // B now has its /NM alone: still known, neither taken over again nor written twice.
    let handle = markups.identify(&fixture.session, "Notizen.pdf")?;
    let document = fixture.document("Notizen.pdf")?;
    let import = markups.import_pdf(&handle, &document)?;
    assert_eq!((import.added, import.known), (0, 1));
    let bytes = fs::read(&path)?;
    let again = markups.embed_original(&handle, &document)?;
    assert_eq!(again.embedded.written, 0);
    assert_eq!(fs::read(&path)?, bytes);
    assert_eq!(names_in(&fixture, &path)?.0, ["doppelt"]);
    // A file the user made read-only stays as it is.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        markups.create_shape(
            &handle,
            &document,
            0,
            StyleKind::Note,
            ShapeGeometry::Point { x: 150.0, y: 50.0 },
            "#BF5AF2",
            Some("Neu"),
            None,
        )?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444))?;
        assert!(matches!(
            markups.embed_original(&handle, &document),
            Err(MarkupError::Document(_))
        ));
        assert_eq!(fs::read(&path)?, bytes);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Every file below the log folder of `device` with its bytes.
fn log_files(fixture: &Fixture, device: DeviceId) -> Vec<(PathBuf, Vec<u8>)> {
    let folder = fixture.root.join(format!("Amiscara Annotate/log/{device}"));
    let mut files: Vec<(PathBuf, Vec<u8>)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.path(), fs::read(entry.path()).ok()?)))
        .collect();
    files.sort();
    files
}

#[test]
fn the_embedding_device_is_the_creator_until_another_one_switches() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    first.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    assert_eq!(
        first.embed_device()?,
        EmbedDevice {
            device: Some(a.device()),
            this_device: true
        },
        "the device that created the library"
    );

    // Another device reads the same, and writes nothing into the original.
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    assert_eq!(
        second.embed_device()?,
        EmbedDevice {
            device: Some(a.device()),
            this_device: false
        }
    );
    let handle_b = second.identify(&fixture.session, "Skript.pdf")?;
    let original = fs::read(&path)?;
    let lines = fixture.logs_of(b.device());
    assert_eq!(
        second.embed_original(&handle_b, &document),
        Err(MarkupError::NotEmbedDevice)
    );
    assert_eq!(
        second.undo_embedding(&handle_b),
        Err(MarkupError::NotEmbedDevice)
    );
    let check = second.embed_check(&handle_b, &path)?;
    assert!(!check.writable && !check.undoable && !check.signed);
    assert!(!second.can_undo_embedding(&handle_b)?);
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(fixture.logs_of(b.device()), lines);
    // A copy it may write.
    let copy = fixture.dir.0.join("Kopie.pdf");
    assert_eq!(
        second
            .embed_copy(&handle_b, &document, &path, &copy, false)?
            .written,
        1
    );
    assert_eq!(
        second.embed_summary(&handle_b, &document)?,
        EmbedSummary {
            markups: 1,
            ..EmbedSummary::default()
        }
    );

    // The last switch counts, on every device.
    second.set_embed_device()?;
    assert!(second.embed_device()?.this_device);
    drop(first);
    let first = library(fixture.open(&a, "a-cache", false)?)?;
    assert_eq!(
        first.embed_device()?,
        EmbedDevice {
            device: Some(b.device()),
            this_device: false
        }
    );
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(
        first.embed_original(&handle, &document),
        Err(MarkupError::NotEmbedDevice)
    );
    assert!(!first.embed_check(&handle, &path)?.writable);
    assert_eq!(fs::read(&path)?, original);
    let check = second.embed_check(&handle_b, &path)?;
    assert!(check.writable && !check.undoable);
    second.embed_original(&handle_b, &document)?;
    let handle_b = second.identify(&fixture.session, "Skript.pdf")?;
    assert!(second.embed_check(&handle_b, &path)?.undoable);
    assert!(second.can_undo_embedding(&handle_b)?);
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    assert!(
        !first.can_undo_embedding(&handle)?,
        "not the embedding device"
    );
    Ok(())
}

#[test]
fn colors_set_before_the_settings_arrive_leave_the_creator_embedding() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    drop(first);
    // `library.json` reaches B before the lines of A with the settings.
    let folder = fixture
        .root
        .join(format!("Amiscara Annotate/log/{}", a.device()));
    let aside = fixture.dir.0.join("log-a");
    fs::rename(&folder, &aside)?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    assert_eq!(second.embed_device()?.device, None, "no settings yet");
    // Without settings no device writes into the original.
    let path = fixture.root.join("Skript.pdf");
    let original = fs::read(&path)?;
    let handle = second.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    second.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    assert_eq!(
        second.embed_original(&handle, &document),
        Err(MarkupError::NotEmbedDevice)
    );
    assert!(!second.embed_check(&handle, &path)?.writable);
    assert_eq!(fs::read(&path)?, original);
    let mut colors = second.colors()?;
    colors[0].meaning = Some("Zentral".into());
    second.set_colors(&colors)?;
    drop(second);
    fs::rename(&aside, &folder)?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    assert_eq!(
        second.embed_device()?,
        EmbedDevice {
            device: Some(a.device()),
            this_device: false
        },
        "the colors of B are a patch: the put of A still names it"
    );
    assert_eq!(second.colors()?[0].meaning.as_deref(), Some("Zentral"));
    Ok(())
}

#[test]
fn settings_from_before_the_field_name_the_device_of_their_put() -> TestResult {
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    drop(first);
    // A version before #48 on B wrote the settings anew, without `embed_device`.
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let id = second.library_id().ok_or("library id")?;
    let colors = second.colors()?;
    second.store.write(Change {
        op: Op::Put,
        t: ObjectType::Library,
        id,
        doc: None,
        base: None,
        data: Some(to_map(&LibrarySettings {
            colors: Some(colors),
            embed_device: None,
            auto_embed: None,
            extra: Map::new(),
        })?),
    })?;
    assert_eq!(
        second.embed_device()?,
        EmbedDevice {
            device: Some(b.device()),
            this_device: true
        },
        "the device of the latest put"
    );
    drop(second);
    let first = library(fixture.open(&a, "a-cache", false)?)?;
    assert_eq!(
        first.embed_device()?,
        EmbedDevice {
            device: Some(b.device()),
            this_device: false
        }
    );
    Ok(())
}

#[test]
fn another_device_takes_the_embedded_file_as_known_before_its_lines() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    first.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let doc = doc_of(&handle)?;
    let before = handle.facts().sha256.clone();
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let handle_b = second.identify(&fixture.session, "Skript.pdf")?;
    let placed = second.markups(&handle_b, &document)?;
    assert_eq!(placed.len(), 1);

    // A embeds; the file arrives on B, its lines do not.
    let logs = log_files(&fixture, a.device());
    first.embed_original(&handle, &document)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    assert_ne!(handle.facts().sha256, before);
    assert_eq!(handle.anchor_sha(), before, "A keeps the anchors as well");
    // A new markup on the embedded file anchors in the version before as well.
    let embedded = fixture.document("Skript.pdf")?;
    let added = first.create(&handle, &embedded, WORD, StyleKind::Underline, "#30D158")?;
    assert!(
        anchors_in(&first, doc, &before)
            .iter()
            .any(|anchor| anchor.annotation == added.markup.id)
    );
    assert!(anchors_in(&first, doc, &handle.facts().sha256).is_empty());
    for (file, bytes) in &logs {
        fs::write(file, bytes)?;
    }
    drop(second);
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let lines = fixture.logs_of(b.device());
    let handle_b = second.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(handle_b.status(), DocumentStatus::Document(doc));
    assert!(!handle_b.is_new_version(), "no new version");
    assert_eq!(handle_b.anchor_sha(), before);
    let document = fixture.document("Skript.pdf")?;
    let again = second.reanchor(&handle_b, &document)?;
    assert_eq!((again.found, again.anchored), (1, 0));
    assert!(!again.new_version);
    let import = second.import_pdf(&handle_b, &document)?;
    assert_eq!(import.added, 0, "the embedded one is its own");
    let shown = second.markups(&handle_b, &document)?;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].quads, placed[0].quads, "in its place");
    assert_eq!(fixture.logs_of(b.device()), lines, "no line written");

    // Another program appends after the embedding: a new version as before.
    let foreign = annotate_pdfwrite::append_annotations(
        &fs::read(&path)?,
        &[annotate_pdfwrite::EmbedAnnotation {
            page: 0,
            nm: "fremd-x".into(),
            author: None,
            modified: None,
            color: [0.0, 0.0, 1.0],
            opacity: 1.0,
            contents: Some("Fremd".into()),
            subject: None,
            shape: annotate_pdfwrite::EmbedShape::Note { x: 30.0, y: 30.0 },
        }],
    )?;
    fs::write(&path, &foreign)?;
    let handle_b = second.identify(&fixture.session, "Skript.pdf")?;
    assert!(handle_b.is_new_version());
    assert_eq!(handle_b.anchor_sha(), handle_b.facts().sha256);
    Ok(())
}

/// Timing for the target "change of another device visible after the sync service delivered
/// the file" (#52, docs/messwerte.md): device A writes 20 markups into a real folder, device B
/// reads after each one until it shows up. Prints median and maximum; the app adds the 300 ms
/// its folder observer waits. Runs only from `scripts/bench.sh`, in release mode:
///
/// `cargo test -p annotate-core --release --lib --locked bench_other_device_visible -- --ignored --nocapture`
#[test]
#[ignore = "timing, run by scripts/bench.sh"]
fn bench_other_device_visible() -> TestResult {
    use std::time::{Duration, Instant};

    const COUNT: usize = 20;
    let fixture = Fixture::new()?;
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    // One markup before the timing, so that device B knows the document.
    first.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    let other = second.identify(&fixture.session, "Skript.pdf")?;
    second.refresh()?;
    let mut times = Vec::with_capacity(COUNT);
    for round in 0..COUNT {
        first.create(&handle, &document, WORD, StyleKind::Highlight, "#0A84FF")?;
        let start = Instant::now();
        loop {
            second.refresh()?;
            if second.markups(&other, &document)?.len() == round + 2 {
                break;
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(format!("markup {round} not visible on device B after 5 s").into());
            }
        }
        times.push(start.elapsed());
    }
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let median = ms(times[COUNT / 2]);
    let maximum = ms(times[COUNT - 1]);
    println!(
        "Änderung eines anderen Geräts gelesen: Median {median:.1} ms, Maximum {maximum:.1} ms ({COUNT} Markierungen)"
    );
    Ok(())
}

/// Lines of kind `embed` in the error log of `device`.
fn embed_hints(device: &Annotator) -> usize {
    fs::read_to_string(device.error_log()).map_or(0, |log| {
        log.lines()
            .filter(|line| {
                line.contains("\"kind\":\"embed\"") && line.contains("\"level\":\"hint\"")
            })
            .count()
    })
}

#[test]
fn closing_embeds_only_once_the_library_asks_for_it() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let a = fixture.device("a")?;
    let first = library(fixture.open(&a, "a-cache", true)?)?;
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    first.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let original = fs::read(&path)?;
    assert!(!first.auto_embed()?, "off by default");
    assert_eq!(
        first.auto_embed_original(&handle, &document),
        AutoEmbedded::Off
    );
    assert_eq!(fs::read(&path)?, original);

    first.set_auto_embed(true)?;
    assert!(first.auto_embed()?);
    // Another device reads the setting and leaves the file to the embedding device.
    let b = fixture.device("b")?;
    let second = library(fixture.open(&b, "b-cache", false)?)?;
    assert!(second.auto_embed()?);
    let handle_b = second.identify(&fixture.session, "Skript.pdf")?;
    assert_eq!(
        second.auto_embed_original(&handle_b, &document),
        AutoEmbedded::Elsewhere
    );
    assert_eq!(fs::read(&path)?, original);

    assert_eq!(
        first.auto_embed_original(&handle, &document),
        AutoEmbedded::Written(1)
    );
    let embedded = fs::read(&path)?;
    assert!(embedded.starts_with(&original) && contains_nm(&embedded));
    let handle = first.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    assert_eq!(
        first.auto_embed_original(&handle, &document),
        AutoEmbedded::Nothing
    );
    assert_eq!(fs::read(&path)?, embedded);

    // It stays with the library when another device becomes the embedding device.
    second.set_embed_device()?;
    assert!(second.auto_embed()?);
    second.set_auto_embed(false)?;
    assert!(second.embed_device()?.this_device, "only its own field");
    assert_eq!(
        second.auto_embed_original(&handle_b, &document),
        AutoEmbedded::Off
    );
    assert_eq!(embed_hints(&a) + embed_hints(&b), 0);
    Ok(())
}

#[test]
fn closing_a_signed_or_encrypted_pdf_is_passed_over_silently() -> TestResult {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.root.join("Signiert.pdf"),
        pdf_with(&[], None, "/AcroForm << /SigFlags 3 /Fields [] >> "),
    )?;
    // Only the rights are restricted, so it opens without a password.
    fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../annotate-engine/tests/fixtures/owner-only.pdf"
        ),
        fixture.root.join("Geschützt.pdf"),
    )?;
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    markups.set_auto_embed(true)?;
    for name in ["Signiert.pdf", "Geschützt.pdf"] {
        let handle = markups.identify(&fixture.session, name)?;
        let document = fixture.document(name)?;
        markups.create_shape(
            &handle,
            &document,
            0,
            StyleKind::Note,
            ShapeGeometry::Point { x: 100.0, y: 50.0 },
            "#BF5AF2",
            Some("Notiz"),
            None,
        )?;
        let original = fs::read(fixture.root.join(name))?;
        assert_eq!(
            markups.auto_embed_original(&handle, &document),
            AutoEmbedded::Skipped,
            "{name}"
        );
        assert_eq!(fs::read(fixture.root.join(name))?, original);
    }
    assert_eq!(embed_hints(&device), 0);
    Ok(())
}

#[test]
fn closing_a_file_changed_meanwhile_leaves_a_hint() -> TestResult {
    let fixture = Fixture::new()?;
    let path = fixture.root.join("Skript.pdf");
    let device = fixture.device("a")?;
    let markups = library(fixture.open(&device, "a-cache", true)?)?;
    markups.set_auto_embed(true)?;
    let handle = markups.identify(&fixture.session, "Skript.pdf")?;
    let document = fixture.document("Skript.pdf")?;
    markups.create(&handle, &document, WORD, StyleKind::Highlight, "#FFD60A")?;
    let mut changed = fs::read(&path)?;
    changed.extend_from_slice(b"% saved meanwhile\n");
    fs::write(&path, &changed)?;
    assert_eq!(
        markups.auto_embed_original(&handle, &document),
        AutoEmbedded::Failed
    );
    assert_eq!(fs::read(&path)?, changed);
    assert_eq!(embed_hints(&device), 1);
    let log = fs::read_to_string(device.error_log())?;
    assert!(log.contains("\"path\":\"Skript.pdf\""), "{log}");
    Ok(())
}
