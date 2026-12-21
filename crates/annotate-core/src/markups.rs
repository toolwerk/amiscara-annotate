//! Markups on text: highlighting, underlining and striking out a selection, in a color
//! with a meaning and with a note in Markdown (concept, section 6.2; data concept, sections
//! 3, 5.1 to 5.3; `docs/app.md`, section „Markierungen“). Notes, text boxes and shapes
//! are markups as well, placed by a geometry instead of an anchor (`shapes`), and so is
//! ink, placed by its strokes (`ink`).
//!
//! [`Annotator`] holds the id of this device, one for the app. [`Annotator::open_library`]
//! opens the store of one library as [`LibraryMarkups`]; the companion folder
//! `Amiscara Annotate/` comes into being only with the first markup of a library
//! (`create`). [`LibraryMarkups::identify`] tells which document an open file is
//! ([`DocumentHandle`]); every change goes through the store into the own log and is on
//! the disk before the call returns. A file outside every library gets its markups in the
//! store of single files in the data folder of the app ([`LibraryMarkups::identify_single`],
//! data concept 10), and of several documents a file may be the user chooses one
//! ([`LibraryMarkups::choose`], #164).
//!
//! Reading never writes: a markup whose anchor belongs to another version of the file is
//! found again by its quote on its page, without a new anchor. Anchoring again in a new
//! version writes, but only through [`LibraryMarkups::reanchor`] (#37, `reanchor`).

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use annotate_anchor::{AnchorError, Resolution, mark, resolve};
use annotate_engine::{EngineError, PDFIUM_VERSION, PageText};
use annotate_model::library::{AUTO_EMBED, COLORS, EMBED_DEVICE};
use annotate_model::{
    Anchor, Annotation, Body, ColorMeaning, Creator, DeviceId, Hlc, InkTool, LibrarySettings,
    Motivation, ObjectId, ObjectStatus, ObjectType, Op, PdfOrigin, PdfRef, Selector, Style,
    StyleKind, Target, default_context,
};
use annotate_store::{
    BACKUP_FOLDER, Change, DeviceError, DeviceIdentity, DocumentFacts, LIBRARY_FILE,
    LibraryCreation, LibraryStore, Recognition, StoreError, SystemClock, WallClock, companion_data,
    create_library_files, normalize_path, read_library_id, time_of,
};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::documents::DocumentError;
use crate::errorlog::ErrorLog;
use crate::library::{FileError, LibraryFiles};
use crate::removed_devices::RemovedDevices;
use crate::session::{Document, Session};
use crate::settings::SettingsStore;

mod backup;
mod bookmarks;
mod choose;
mod embed;
mod export;
mod import;
mod ink;
mod list;
mod live;
mod reading;
mod reanchor;
mod shapes;
mod sync;
mod tags;
mod undo;

pub use backup::{LibraryBackup, RestoredBackup, library_key};
pub use bookmarks::{Bookmark, CreatedBookmark};
pub use choose::Candidate;
pub use embed::{
    AutoEmbedded, EmbedCheck, EmbedDevice, EmbedSummary, Embedded, EmbeddedOriginal, Undone,
};
pub use import::{PDF_LINE_COLOR, PDF_LINE_WIDTH, PdfImport, fallback_key, pdf_time};
pub use ink::{InkPoint, InkStroke, MARKER_OPACITY, stores_tilt};
use ink::{ink_opacity, ink_top};
pub use list::{
    AuthorKey, Facet, Facets, KindGroup, ListFilter, ListItem, ListResult, filter_list,
};
pub use live::{LiveProblem, LiveProblemKind, LiveReport};
pub use reading::{READING_OFFSET_STEP, ReadPlace, ReadingNews};
pub use reanchor::{Orphan, OrphanReason, Reanchoring, Suggestion};
use reanchor::{Placed, text_quote};
use shapes::{Class, class_of, shown_class};
pub use shapes::{SHAPE_LINE_WIDTH, ShapeGeometry, TEXTBOX_FONT_SIZE};
pub use tags::normalize_tag;
pub use undo::{Applied, UndoStep};

/// Opacity of a highlight; underline and strike-out are drawn opaque.
pub const HIGHLIGHT_OPACITY: f64 = 0.4;

/// Color of a markup whose style names none.
pub const DEFAULT_COLOR: &str = "#FFD60A";

/// Why a markup could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkupError {
    /// The store failed; [`StoreError::NotDownloaded`] for an evicted file of the library.
    Store(StoreError),
    /// The facts of the file could not be read.
    Document(DocumentError),
    /// The engine could not read the page.
    Engine(EngineError),
    /// The selection cannot be marked.
    Anchor(AnchorError),
    /// The device id could not be read.
    Device(DeviceError),
    /// The file cannot get markups yet: a copy not taken over, or a file that may be one
    /// of several documents.
    NotMarkable,
    /// No markup has this id.
    UnknownMarkup,
    /// The library has no readable id in `library.json`, so its settings have no object.
    NoLibraryId,
    /// The change breaks a rule of the format.
    Invalid(String),
    /// A file of the app in its data folder, or a file to embed into, could not be read or
    /// written.
    Io(String),
    /// The file is no longer the version it was recognized as: changed since it was opened.
    FileChanged,
    /// The PDF cannot take the embedded annotations (encrypted, unreadable, ...).
    Embed(String),
    /// The PDF is signed: embedding writes it never into the original and into a copy only
    /// once the user confirmed it (#47).
    Signed,
    /// This device is not the embedding device of the library: only that one writes into
    /// the files of the library (data concept 5.4, #48).
    NotEmbedDevice,
}

impl fmt::Display for MarkupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(err) => err.fmt(f),
            Self::Document(err) => err.fmt(f),
            Self::Engine(err) => err.fmt(f),
            Self::Anchor(err) => err.fmt(f),
            Self::Device(err) => err.fmt(f),
            Self::NotMarkable => f.write_str("the file cannot get markups yet"),
            Self::UnknownMarkup => f.write_str("no markup has this id"),
            Self::NoLibraryId => f.write_str("the library has no readable library.json"),
            Self::Invalid(detail) => write!(f, "invalid markup: {detail}"),
            Self::Io(detail) => f.write_str(detail),
            Self::FileChanged => f.write_str("the file changed since it was opened"),
            Self::Embed(detail) => write!(f, "cannot embed: {detail}"),
            Self::Signed => f.write_str("the PDF is signed"),
            Self::NotEmbedDevice => {
                f.write_str("another device embeds into the files of this library")
            }
        }
    }
}

impl std::error::Error for MarkupError {}

impl MarkupError {
    /// Whether a file of the library is not on the device yet: its download has been
    /// asked for, and the same call works once it is there.
    #[must_use]
    pub const fn is_not_downloaded(&self) -> bool {
        matches!(
            self,
            Self::Store(StoreError::NotDownloaded(_) | StoreError::File(FileError::NotDownloaded))
                | Self::Document(DocumentError::File(FileError::NotDownloaded))
        )
    }

    /// Whether the selection holds no drawn character.
    #[must_use]
    pub const fn is_empty_selection(&self) -> bool {
        matches!(self, Self::Anchor(AnchorError::EmptySelection))
    }

    /// Whether the library is open read-only: `library.json` names a newer format version
    /// (#158), and nothing was written. The markups can be shown, but changed only after an
    /// update of the app.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        matches!(self, Self::Store(StoreError::ReadOnly(_)))
    }

    /// Whether the companion folder of the library is not there, so the library is not
    /// reachable (#238): nothing was written, and the device id stayed.
    #[must_use]
    pub const fn is_unreachable(&self) -> bool {
        matches!(self, Self::Store(StoreError::Unreachable))
    }

    /// Whether playing back a backup found `library.json` missing or changed since the
    /// library was opened (#255): open it again and try once more.
    #[must_use]
    pub fn is_library_changed(&self) -> bool {
        matches!(self, Self::Store(StoreError::Backup(detail)) if detail == annotate_store::LIBRARY_CHANGED)
    }
}

impl From<StoreError> for MarkupError {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

impl From<DocumentError> for MarkupError {
    fn from(err: DocumentError) -> Self {
        Self::Document(err)
    }
}

impl From<EngineError> for MarkupError {
    fn from(err: EngineError) -> Self {
        Self::Engine(err)
    }
}

impl From<AnchorError> for MarkupError {
    fn from(err: AnchorError) -> Self {
        Self::Anchor(err)
    }
}

impl From<DeviceError> for MarkupError {
    fn from(err: DeviceError) -> Self {
        Self::Device(err)
    }
}

impl From<FileError> for MarkupError {
    fn from(err: FileError) -> Self {
        Self::Store(StoreError::File(err))
    }
}

/// The id of this device, one for the app, and the clock the markups are written with.
pub struct Annotator {
    identity: Arc<DeviceIdentity>,
    clock: Arc<dyn WallClock>,
    /// `errors.jsonl` in the data folder, shared by every library (#36).
    error_log: Arc<ErrorLog>,
    /// `removed-devices.json` in the data folder, shared by every library (#36).
    removed: Arc<RemovedDevices>,
    /// Folder of the daily backups in the data folder, shared by every library (#39).
    backups: PathBuf,
    /// The settings of the app, for the author name of new annotations (#50).
    settings: SettingsStore,
}

impl Annotator {
    /// Reads the id of this device from `device.json` in `data_folder`, the data folder of
    /// the app, or gives it a new one, and drops the lines of the error log there that are
    /// older than 90 days ([`crate::ERROR_LOG_DAYS`]).
    ///
    /// # Errors
    ///
    /// [`MarkupError::Device`] if the file cannot be read or written, or comes from a
    /// newer version.
    pub fn open(data_folder: &Path) -> Result<Self, MarkupError> {
        Self::with_clock(data_folder, Arc::new(SystemClock))
    }

    /// Like [`Annotator::open`] with another clock, for tests.
    ///
    /// # Errors
    ///
    /// As [`Annotator::open`].
    pub fn with_clock(data_folder: &Path, clock: Arc<dyn WallClock>) -> Result<Self, MarkupError> {
        let error_log = Arc::new(ErrorLog::new(data_folder));
        error_log.prune(clock.now_ms());
        Ok(Self {
            identity: Arc::new(DeviceIdentity::open(data_folder)?),
            clock,
            error_log,
            removed: Arc::new(RemovedDevices::new(data_folder)),
            backups: data_folder.join(BACKUP_FOLDER),
            settings: SettingsStore::open(data_folder),
        })
    }

    /// Path of the error log `errors.jsonl` in the data folder (#36). It exists once the
    /// first event is written; on the Mac the app shows it in the Finder.
    #[must_use]
    pub fn error_log(&self) -> PathBuf {
        self.error_log.path().to_path_buf()
    }

    /// Path of `device.json`, for the shell to exclude it from backups. A new id replaces
    /// the file, so the shell sets the exclusion again whenever [`Annotator::device`] names
    /// another id: after a write ([`Written::device_changed`]), but also after opening or
    /// refreshing a library, which can renew the id as well.
    #[must_use]
    pub fn device_file(&self) -> PathBuf {
        self.identity.path()
    }

    /// The current id of this device.
    #[must_use]
    pub fn device(&self) -> DeviceId {
        self.identity.id()
    }

    /// Opens the library behind `files` with its local state in `cache_dir`, the cache
    /// folder of this library.
    ///
    /// Without `library.json` and without a device entry or log of any device in the
    /// companion folder the library has no companion data yet: then `None` unless
    /// `create` is set, and nothing is written. With `create` the store creates the
    /// companion folder, and the device whose store created `library.json` writes
    /// `colors` as the settings of the library once (data concept, section 3); a device
    /// that finds `library.json`, or loses the creation to another one, writes none (#157).
    ///
    /// If devices have written in the companion folder but `library.json` is missing (not
    /// arrived yet on a new device, or lost), the library opens without it, with or without
    /// `create`, and no device creates it by itself (#193): the markups of all devices show,
    /// new ones are written, the settings wait for the id ([`MarkupError::NoLibraryId`]).
    /// [`LibraryMarkups::create_library`] creates it when the user asks.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] with the errors of [`LibraryStore::open`], of listing the
    /// companion folder and of writing the settings; [`StoreError::NotDownloaded`] if a file
    /// of the library is evicted (open again once it is local).
    pub fn open_library(
        &self,
        files: Arc<dyn LibraryFiles>,
        cache_dir: &Path,
        create: bool,
        colors: &[ColorMeaning],
    ) -> Result<Option<LibraryMarkups>, MarkupError> {
        self.open_markups(files, cache_dir, create, colors, false)
    }

    /// Opens like [`Self::open_library`] a folder that only this device writes in, such as
    /// the store of single files in the data folder of the app (`single/`, #164): no sync
    /// service brings a `library.json` of another device there, so a missing one is lost
    /// and the store creates it again at once, with the colors (#193).
    ///
    /// # Errors
    ///
    /// As [`Self::open_library`].
    pub fn open_library_alone(
        &self,
        files: Arc<dyn LibraryFiles>,
        cache_dir: &Path,
        create: bool,
        colors: &[ColorMeaning],
    ) -> Result<Option<LibraryMarkups>, MarkupError> {
        self.open_markups(files, cache_dir, create, colors, true)
    }

    fn open_markups(
        &self,
        files: Arc<dyn LibraryFiles>,
        cache_dir: &Path,
        create: bool,
        colors: &[ColorMeaning],
        alone: bool,
    ) -> Result<Option<LibraryMarkups>, MarkupError> {
        let existed = match files.read_from(LIBRARY_FILE, 0) {
            Ok(_) | Err(FileError::NotDownloaded) => true,
            Err(FileError::NotFound) => false,
            Err(err) => return Err(err.into()),
        };
        if !existed && !create && !companion_data(&*files).map_err(StoreError::from)? {
            return Ok(None);
        }
        let creation = if alone {
            LibraryCreation::Always
        } else if create {
            LibraryCreation::IfUnused
        } else {
            LibraryCreation::Never
        };
        let store = LibraryStore::open_with_backups(
            Arc::clone(&files),
            Arc::clone(&self.identity),
            Arc::clone(&self.clock),
            cache_dir,
            creation,
            Some(&self.backups),
        )?;
        let library = library_object(&*files);
        let markups = LibraryMarkups {
            store,
            files,
            identity: Arc::clone(&self.identity),
            clock: Arc::clone(&self.clock),
            opened_library: library,
            defaults: colors.to_vec(),
            registering: Mutex::new(()),
            reanchoring: Mutex::new(()),
            reanchored: Mutex::new(HashMap::new()),
            error_log: Arc::clone(&self.error_log),
            removed: Arc::clone(&self.removed),
            reported: Mutex::new(sync::Reported::default()),
            backups: self.backups.clone(),
            settings: self.settings.clone(),
            live_exporting: Mutex::new(HashMap::new()),
        };
        // What the pass at opening put into quarantine is new only there.
        if let Some(pass) = markups.store.take_opening_pass() {
            markups.report(&pass);
        }
        if markups.store.created_library()
            && let Some(id) = library
            && markups.store.object(&ObjectType::Library, id)?.is_none()
        {
            markups.put_colors(id, colors)?;
        }
        Ok(Some(markups))
    }
}

/// What a file of the library is to the markups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentStatus {
    /// A document of the library (also renamed, moved or in a new version).
    Document(ObjectId),
    /// No document yet: it becomes one with its first markup.
    Unknown,
    /// A second file of a document whose original still lies at its path. It gets
    /// markups once it is taken over ([`LibraryMarkups::adopt_copy`]).
    Copy { original: ObjectId },
    /// May be one of several documents: the user chooses one
    /// ([`LibraryMarkups::candidates`], [`LibraryMarkups::choose`]).
    Ambiguous { candidates: Vec<ObjectId> },
}

/// An open file of a library as the markups know it: its facts and which document it is.
pub struct DocumentHandle {
    facts: DocumentFacts,
    status: Mutex<DocumentStatus>,
    /// Recognized as a version of the document that no version had before (#37), or
    /// chosen as the new version of a missing document (#164).
    new_version: AtomicBool,
    /// The document as it was before it was chosen for this file (#164).
    chosen: OnceLock<Chosen>,
    /// A single file outside every library ([`LibraryMarkups::identify_single`]): its PDF
    /// is not a file of the library the markups write to.
    single: bool,
    /// [`DocumentFacts::content_base`] if the document knows that version (#48): its anchors
    /// hold in this file, which only has embedded annotations appended.
    anchor_base: Option<String>,
}

/// Pages and hash of a document before [`LibraryMarkups::choose`] pointed it to a file:
/// [`LibraryMarkups::reanchor`] starts from that version.
#[derive(Debug, Clone)]
struct Chosen {
    pages: Option<u32>,
    sha256: Option<String>,
}

impl DocumentHandle {
    /// Whether the file was recognized as a new version of its document: changed by
    /// another program, found by PDF id, fingerprint, embedded id or path with a hash no
    /// version had, or chosen as the new version of a missing document
    /// ([`LibraryMarkups::choose`]). [`LibraryMarkups::reanchor`] anchors its markups again.
    #[must_use]
    pub fn is_new_version(&self) -> bool {
        self.new_version.load(Ordering::Relaxed)
    }

    /// Which document the file is.
    #[must_use]
    pub fn status(&self) -> DocumentStatus {
        self.lock().clone()
    }

    /// The facts the file was recognized by.
    #[must_use]
    pub const fn facts(&self) -> &DocumentFacts {
        &self.facts
    }

    /// The file version the anchors of this file are stored for (#48): the version the app
    /// embedded into, if the file has only embedded annotations appended to a version the
    /// document knows, else the SHA-256 of the file. Checking the file and taking its
    /// version go by [`DocumentFacts::sha256`].
    #[must_use]
    pub fn anchor_sha(&self) -> &str {
        self.anchor_base.as_deref().unwrap_or(&self.facts.sha256)
    }

    /// The status is a plain value that a panic cannot leave half written.
    fn lock(&self) -> MutexGuard<'_, DocumentStatus> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn new(facts: DocumentFacts, recognition: Recognition) -> Self {
        let new_version = matches!(
            recognition,
            Recognition::NewVersion { .. }
                | Recognition::Moved {
                    new_version: true,
                    ..
                }
        );
        let status = match recognition {
            Recognition::Known { doc }
            | Recognition::Moved { doc, .. }
            | Recognition::NewVersion { doc } => DocumentStatus::Document(doc),
            Recognition::Copy { original } => DocumentStatus::Copy { original },
            Recognition::Ambiguous { candidates } => DocumentStatus::Ambiguous { candidates },
            Recognition::Unknown => DocumentStatus::Unknown,
        };
        Self {
            facts,
            status: Mutex::new(status),
            new_version: AtomicBool::new(new_version),
            chosen: OnceLock::new(),
            single: false,
            anchor_base: None,
        }
    }
}

/// One markup on text as the app shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Markup {
    /// Id of the annotation.
    pub id: ObjectId,
    /// Highlight, underline, strike-out, squiggly, or a kind of a newer version.
    pub kind: StyleKind,
    /// Color as `#RRGGBB`.
    pub color: String,
    /// Opacity from 0 to 1.
    pub opacity: f64,
    /// Page index from 0 in the file shown.
    pub page: u32,
    /// Quadrilaterals in points of the displayed page `[x1, y1, ..., x4, y4]`: corners top
    /// left, top right, bottom left, bottom right as the page shows them.
    pub quads: Vec<[f32; 8]>,
    /// Characters of the page text, end exclusive.
    pub chars: [u32; 2],
    /// The marked text.
    pub quote: String,
    /// Note in Markdown; `None` without a note.
    pub note: Option<String>,
    /// Other versions of the note written in parallel on another device, latest first.
    pub other_notes: Vec<OtherNote>,
    /// Time of the last change, else of creation, as written (`yyyy-mm-ddThh:mm:ssZ`).
    pub time: String,
    /// Author name, if the annotation carries one.
    pub author: Option<String>,
    /// Whether this device created it; one taken over from the PDF has the author of the
    /// PDF, although this device wrote it (#242).
    pub own: bool,
    /// Whether it was taken over from the PDF (`aa:pdf.origin` `pdf`, data concept 5.4):
    /// the width of its ink is then the width of the line in the PDF.
    pub from_pdf: bool,
    /// Place of a note, text box or shape on the displayed page; `None` for a markup on
    /// text, whose place are the quads.
    pub geometry: Option<ShapeGeometry>,
    /// Line width of a shape in PDF points.
    pub line_width: Option<f64>,
    /// Font size of a text box in PDF points.
    pub font_size: Option<f64>,
    /// Strokes of an ink annotation on the displayed page; `None` for any other markup.
    pub ink: Option<Vec<InkStroke>>,
    /// Kind of pencil of an ink annotation, a pen without one in the style.
    pub tool: Option<InkTool>,
    /// Tags, ordered by the time each was first added.
    pub tags: Vec<String>,
}

/// Another version of a note ("Andere Fassung", data concept 6.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherNote {
    /// The version, to name when dropping it.
    pub version: Hlc,
    /// Its text; `None` if the other device removed the note.
    pub text: Option<String>,
}

impl OtherNote {
    /// The version as text `<millis>-<counter>-<device>`, for the shell to hand back when
    /// dropping it ([`parse_version`]).
    #[must_use]
    pub fn key(&self) -> String {
        let Hlc {
            millis,
            counter,
            device,
        } = self.version;
        format!("{millis}-{counter}-{device}")
    }
}

/// A version written by [`OtherNote::key`]; `None` for any other text.
#[must_use]
pub fn parse_version(key: &str) -> Option<Hlc> {
    let mut parts = key.splitn(3, '-');
    let millis = parts.next()?.parse().ok()?;
    let counter = parts.next()?.parse().ok()?;
    let device = parts.next()?.parse().ok()?;
    Some(Hlc {
        millis,
        counter,
        device,
    })
}

/// What a change did besides writing.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    /// The device id changed while writing (the store found lines in its own log it did
    /// not write): the shell excludes the new `device.json` from backups again.
    pub device_changed: bool,
    /// What takes the change back ([`LibraryMarkups::apply`]); `None` for a change that is
    /// no step of its own (the text of a note or text box, the colors of the library,
    /// taking over a copy) and for a change that wrote nothing.
    pub undo: Option<UndoStep>,
}

/// A markup just created.
#[derive(Debug, Clone, PartialEq)]
pub struct Created {
    pub markup: Markup,
    pub written: Written,
}

/// The markups of one library: its store and the file access of the shell.
pub struct LibraryMarkups {
    store: LibraryStore,
    files: Arc<dyn LibraryFiles>,
    identity: Arc<DeviceIdentity>,
    clock: Arc<dyn WallClock>,
    /// Id of the settings object, from `library.json` as it was at opening; see
    /// [`Self::library_id`].
    opened_library: Option<ObjectId>,
    /// Colors when the library has none stored.
    defaults: Vec<ColorMeaning>,
    /// Held while a file becomes a document, so two handles of the same file (two halves
    /// of a window) register it once.
    registering: Mutex<()>,
    /// Held while anchoring again, so two handles of the same file search once (#37).
    reanchoring: Mutex<()>,
    /// What anchoring again found and did not store, by file version (SHA-256) and
    /// annotation: anchors of a library open read-only and orphaned markups (#37).
    reanchored: Mutex<HashMap<String, HashMap<ObjectId, Placed>>>,
    /// The error log of the app (#36).
    error_log: Arc<ErrorLog>,
    /// The devices removed from the view "Sync" on this device (#36).
    removed: Arc<RemovedDevices>,
    /// What the error log already holds from the passes before (#36).
    reported: Mutex<sync::Reported>,
    /// Folder of the daily backups in the data folder of the app (#39, #255).
    backups: PathBuf,
    /// The settings of the app: the author name of new annotations (#50).
    settings: SettingsStore,
    /// Held while the live export runs, one run at a time per library (#43); keeps the
    /// problem of each document by target path and document, with the fingerprint it had,
    /// so an unchanged document with a problem is not read again.
    live_exporting: Mutex<HashMap<(String, ObjectId), (String, LiveProblem)>>,
}

/// Id of the settings object of the library: the id in `library.json` as a URN. `None` if
/// the file cannot be read or holds no id.
fn library_object(files: &dyn LibraryFiles) -> Option<ObjectId> {
    read_library_id(files)
        .ok()
        .flatten()
        .and_then(|id| format!("urn:uuid:{id}").parse::<ObjectId>().ok())
}

fn new_id() -> ObjectId {
    ObjectId::from_uuid(Uuid::now_v7())
}

/// `aa:pdf.nm` of a new annotation: `aa-` and all 32 hex digits of its id, so it is as
/// unique as the id (data concept 5.1). Values written before #167 hold only the first
/// 12 digits, the time of the UUIDv7; they stay as they are.
fn pdf_nm(id: ObjectId) -> String {
    format!("aa-{}", id.as_uuid().simple())
}

/// Whether `annotation` was taken over from the PDF.
fn from_pdf(annotation: &Annotation) -> bool {
    annotation
        .pdf
        .as_ref()
        .is_some_and(|pdf| pdf.origin == PdfOrigin::Pdf)
}

/// Whether this device created `annotation`. One taken over from the PDF is not its own:
/// the device that read it in is its writer, its author the one of the PDF, or none (#242).
/// Read from `aa:pdf.origin`, so it also holds for those taken over before.
fn is_own(annotation: &Annotation, device: ObjectId) -> bool {
    annotation.creator.device == device && !from_pdf(annotation)
}

/// Opacity of a markup of `kind`.
fn opacity_of(kind: &StyleKind) -> f64 {
    if *kind == StyleKind::Highlight {
        HIGHLIGHT_OPACITY
    } else {
        1.0
    }
}

fn object(value: Value) -> Result<Map<String, Value>, MarkupError> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(MarkupError::Invalid("fields are no JSON object".into())),
    }
}

fn to_map<T: serde::Serialize>(value: &T) -> Result<Map<String, Value>, MarkupError> {
    serde_json::to_value(value)
        .map_err(|err| MarkupError::Invalid(err.to_string()))
        .and_then(object)
}

/// The text of a note body (`body` as stored): the value of the first body with one.
fn note_of(body: Option<&Value>) -> Option<String> {
    let bodies: Vec<Body> = serde_json::from_value(body?.clone()).ok()?;
    bodies.into_iter().find_map(|body| body.value)
}

/// The quads of an anchor in PDF page space as points of the displayed page.
fn display_quads(text: &PageText, quads: &[[f64; 8]]) -> Vec<[f32; 8]> {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "points of a page, far inside the range of f32"
    )]
    let point = |x: f64, y: f64| text.frame.to_display(x as f32, y as f32);
    quads
        .iter()
        .map(|q| {
            let (x1, y1) = point(q[0], q[1]);
            let (x2, y2) = point(q[2], q[3]);
            let (x3, y3) = point(q[4], q[5]);
            let (x4, y4) = point(q[6], q[7]);
            [x1, y1, x2, y2, x3, y3, x4, y4]
        })
        .collect()
}

/// Page index from 0 of a page selector `page=<n>`, `n` from 1.
fn selector_page(value: &str) -> Option<u32> {
    value
        .strip_prefix("page=")?
        .parse::<u32>()
        .ok()?
        .checked_sub(1)
}

impl LibraryMarkups {
    /// Which document the file at `path` (relative to the library) is. Reads the whole
    /// file and the text of its first pages through the render worker of `session` at the
    /// lowest priority, so a document on screen is not held up. A file that moved gets its new
    /// path in the log; nothing else is written.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Document`] if the file cannot be read (also evicted or too large),
    /// [`MarkupError::Store`] if the listing or the store fails.
    pub fn identify(&self, session: &Session, path: &str) -> Result<DocumentHandle, MarkupError> {
        let facts = session.document_facts(&*self.files, path)?;
        let listing = self.files.list().map_err(DocumentError::File)?;
        let recognition = self.store.recognize(&facts, &listing)?;
        self.with_anchor_base(DocumentHandle::new(facts, recognition))
    }

    /// `handle` with its anchor version ([`DocumentHandle::anchor_sha`]).
    fn with_anchor_base(&self, handle: DocumentHandle) -> Result<DocumentHandle, MarkupError> {
        let (DocumentStatus::Document(doc), Some(base)) =
            (handle.status(), handle.facts.content_base.as_deref())
        else {
            return Ok(handle);
        };
        let canonical = self.store.canonical(doc)?;
        if !self.known_version(canonical, base)? {
            return Ok(handle);
        }
        Ok(DocumentHandle {
            anchor_base: Some(base.to_owned()),
            ..handle
        })
    }

    /// Which document the file `name` read through `file` is, for a file outside every
    /// library: `self` is then the store of single files in the data folder of the app
    /// (data concept 10, `single/`). The path of its document is the name alone (data
    /// concept 4), so a file renamed outside the app keeps its markups and no path of the
    /// device goes into the log. It is never a copy: two equal single files share their
    /// markups. A renamed file gets its new name in the log; nothing else is written.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for a name with a folder in it; else as [`Self::identify`].
    pub fn identify_single(
        &self,
        session: &Session,
        file: &dyn LibraryFiles,
        name: &str,
    ) -> Result<DocumentHandle, MarkupError> {
        // A name only: neither a folder of the device nor a step out of the folder of `file`.
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            return Err(MarkupError::Invalid(format!("{name:?} is no file name")));
        }
        let facts = session.document_facts(file, name)?;
        let recognition = self.store.recognize_single(&facts)?;
        self.with_anchor_base(DocumentHandle {
            single: true,
            ..DocumentHandle::new(facts, recognition)
        })
    }

    /// The markups of the document of `handle` on the pages of `document`, the open file:
    /// markups on text, notes, text boxes and shapes.
    ///
    /// The anchor of the local file version applies where it still quotes the text (or
    /// was computed by this engine); without one the anchor that [`Self::reanchor`]
    /// computed and could not store, else the quote is looked for on the page of the
    /// annotation. A markup whose quote is not on its page is left out, as is a markup
    /// [`Self::reanchor`] found orphaned and a note, text box, shape or ink on a page the
    /// file does not have. Stamps and kinds of a newer version are not shown yet. Nothing
    /// is written. Ordered by page and upper edge.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails. A page the engine cannot read
    /// leaves its markups out.
    pub fn markups(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> Result<Vec<Markup>, MarkupError> {
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok(Vec::new());
        };
        let sha256 = handle.anchor_sha();
        let anchors: Vec<Anchor> = self
            .store
            .anchors(doc)?
            .into_iter()
            .filter_map(|state| {
                let fields = state.fields()?;
                serde_json::from_value::<Anchor>(Value::Object(fields)).ok()
            })
            .filter(|anchor| anchor.sha256 == sha256)
            .collect();
        let computed = self.reanchored_in(sha256);
        let device = self.identity.id().to_urn();
        let mut markups = Vec::new();
        for state in self.store.annotations(doc)? {
            let Some(annotation) = state.annotation() else {
                continue;
            };
            // What `reanchor` computed exists only where no stored anchor holds, so it goes
            // first.
            // Orphaned only while it is a markup on text: kept as a note (#221), also by a
            // step taken back again, it shows before the next run.
            let anchor = match computed.get(&annotation.id) {
                Some(Placed::Anchor { anchor, .. }) => Some(anchor),
                Some(Placed::Orphan { .. }) if text_quote(&annotation).is_some() => continue,
                Some(Placed::Orphan { .. }) | None => anchors
                    .iter()
                    .find(|anchor| anchor.annotation == annotation.id),
            };
            let placed = self
                .place(&state, &annotation, anchor, document, device)
                .or_else(|| Self::place_shape(&state, &annotation, document, device))
                .or_else(|| Self::place_ink(&state, &annotation, document, device));
            if let Some(markup) = placed {
                markups.push(markup);
            }
        }
        markups.sort_by(|a, b| {
            let top = |m: &Markup| {
                if let Some(strokes) = &m.ink {
                    return ink_top(strokes);
                }
                m.geometry
                    .as_ref()
                    .map_or_else(|| m.quads.first().map_or(0.0, |q| q[1]), ShapeGeometry::top)
            };
            a.page
                .cmp(&b.page)
                .then(top(a).total_cmp(&top(b)))
                .then(a.chars.cmp(&b.chars))
        });
        Ok(markups)
    }

    /// Where `annotation` lies in `document`, as a markup; `None` if it is no markup on
    /// text or its quote is not on its page.
    fn place(
        &self,
        state: &annotate_model::ObjectState,
        annotation: &Annotation,
        anchor: Option<&Anchor>,
        document: &Document,
        device: ObjectId,
    ) -> Option<Markup> {
        if annotation.motivation != Motivation::Highlighting {
            return None;
        }
        let selectors = annotation.target.selector.as_deref().unwrap_or_default();
        let quote = selectors.iter().find_map(|selector| match selector {
            Selector::TextQuote(quote) => Some(quote),
            _ => None,
        })?;
        let page = anchor.map(|anchor| anchor.page).or_else(|| {
            selectors.iter().find_map(|selector| match selector {
                Selector::Fragment(fragment) => selector_page(&fragment.value),
                _ => None,
            })
        })?;
        if page >= document.page_count() {
            return None;
        }
        let text = document.page_text(page).ok()?;
        let (chars, quads) = match resolve(&text, page, quote, anchor, PDFIUM_VERSION) {
            Resolution::Exact { chars } => (chars, anchor?.quads.clone()),
            Resolution::Found { chars, quads } => (chars, quads),
            Resolution::NotFound => return None,
        };
        let style = &annotation.style;
        Some(Markup {
            id: annotation.id,
            kind: style.kind.clone(),
            color: style
                .color
                .clone()
                .unwrap_or_else(|| DEFAULT_COLOR.to_owned()),
            opacity: style.opacity.unwrap_or_else(|| opacity_of(&style.kind)),
            page,
            quads: display_quads(&text, &quads),
            chars,
            quote: quote.exact.clone(),
            note: annotation
                .body
                .as_ref()
                .and_then(|bodies| bodies.iter().find_map(|body| body.value.clone())),
            other_notes: state
                .other_versions()
                .into_iter()
                .map(|(version, value)| OtherNote {
                    version,
                    text: note_of(value.as_ref()),
                })
                .collect(),
            time: annotation
                .modified
                .clone()
                .unwrap_or_else(|| annotation.created.clone()),
            author: annotation.creator.name.clone(),
            own: is_own(annotation, device),
            from_pdf: from_pdf(annotation),
            geometry: None,
            line_width: None,
            font_size: None,
            ink: None,
            tool: None,
            tags: annotation.tags.clone().unwrap_or_default(),
        })
    }

    /// Marks the characters `start..end` of page `page` of `document` (the open file of
    /// `handle`) as `kind` in `color` (`#RRGGBB`). A file that is no document yet becomes
    /// one. Writes the annotation, then its anchor for this version of the file; both are
    /// on the disk when the call returns.
    ///
    /// # Errors
    ///
    /// [`MarkupError::NotMarkable`] for a copy not taken over and an ambiguous file,
    /// [`MarkupError::Anchor`] if the selection holds no drawn character,
    /// [`MarkupError::Engine`] if the page cannot be read, [`MarkupError::Store`] if
    /// writing fails (also for a color that is no `#RRGGBB`).
    pub fn create(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        selection: Selection,
        kind: StyleKind,
        color: &str,
    ) -> Result<Created, MarkupError> {
        let Selection { page, start, end } = selection;
        let text = document.page_text(page)?;
        let id = new_id();
        let marked = mark(
            &text,
            page,
            start,
            end,
            id,
            handle.anchor_sha(),
            PDFIUM_VERSION,
        )?;
        let before = self.identity.id();
        let doc = self.document_for_writing(handle)?;
        let style = Style {
            kind: kind.clone(),
            color: Some(color.to_owned()),
            opacity: Some(opacity_of(&kind)),
            width: None,
            font_size: None,
            tool: None,
            extra: Map::new(),
        };
        let author = self.settings.author();
        let annotation = Annotation {
            context: default_context(),
            id,
            kind: "Annotation".into(),
            motivation: Motivation::Highlighting,
            created: time_of(self.clock.now_ms()),
            modified: None,
            creator: Creator {
                kind: Some("Person".into()),
                name: author.clone(),
                device: self.identity.id().to_urn(),
                extra: Map::new(),
            },
            body: None,
            tags: None,
            target: Target {
                source: doc,
                selector: Some(vec![
                    Selector::Fragment(marked.page_selector.clone()),
                    Selector::TextQuote(marked.quote.clone()),
                ]),
                extra: Map::new(),
            },
            style,
            geometry: None,
            ink: None,
            pdf: Some(PdfRef {
                nm: pdf_nm(id),
                origin: PdfOrigin::App,
                extra: Map::new(),
            }),
            generator: None,
            extra: Map::new(),
        };
        annotation
            .validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        // The creator names the device that writes; a new id while writing the annotation
        // changes nothing about that, as both are this device.
        self.store.write(Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base: None,
            data: Some(to_map(&annotation)?),
        })?;
        self.store.write(Change {
            op: Op::Put,
            t: ObjectType::Anchor,
            id: marked.anchor.object_id(),
            doc: Some(doc),
            base: None,
            data: Some(to_map(&marked.anchor)?),
        })?;
        let markup = Markup {
            id,
            kind,
            color: color.to_owned(),
            opacity: opacity_of(&annotation.style.kind),
            page,
            quads: display_quads(&text, &marked.anchor.quads),
            chars: marked.anchor.chars,
            quote: marked.quote.exact,
            note: None,
            other_notes: Vec::new(),
            time: annotation.created,
            author,
            own: true,
            from_pdf: false,
            geometry: None,
            line_width: None,
            font_size: None,
            ink: None,
            tool: None,
            tags: Vec::new(),
        };
        Ok(Created {
            markup,
            written: Written {
                device_changed: self.identity.id() != before,
                undo: Some(UndoStep::delete(id, doc)),
            },
        })
    }

    /// The document id to write under: the document of `handle`, or a new one for a file
    /// that is none yet. Another handle of this library may have made the same file a
    /// document in the meantime (the file in two halves, also when opening takes over the
    /// annotations of the PDF): under a lock, a document with this path and version is
    /// taken instead of registering a second one.
    fn document_for_writing(&self, handle: &DocumentHandle) -> Result<ObjectId, MarkupError> {
        let mut status = handle.lock();
        match &*status {
            DocumentStatus::Document(doc) => Ok(*doc),
            DocumentStatus::Unknown => {
                let _registering = self
                    .registering
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let doc = match self.registered(&handle.facts)? {
                    Some(doc) => doc,
                    None => self.store.register(&handle.facts)?,
                };
                *status = DocumentStatus::Document(doc);
                Ok(doc)
            }
            DocumentStatus::Copy { .. } | DocumentStatus::Ambiguous { .. } => {
                Err(MarkupError::NotMarkable)
            }
        }
    }

    /// The document that counts for a document with the path and version of `facts`, if
    /// there is one: the file registered or taken over through another handle.
    fn registered(&self, facts: &DocumentFacts) -> Result<Option<ObjectId>, MarkupError> {
        let here = normalize_path(&facts.path);
        let row = self
            .store
            .documents()?
            .into_iter()
            .find(|row| row.path_nfc == here && row.knows(&facts.sha256));
        Ok(row.map(|row| self.store.canonical(row.id)).transpose()?)
    }

    /// The live annotation `id`, its document and its fields, all from one reading.
    fn annotation(
        &self,
        id: ObjectId,
    ) -> Result<(Annotation, ObjectId, Map<String, Value>), MarkupError> {
        let state = self
            .store
            .object(&ObjectType::Annotation, id)?
            .filter(|state| state.status() == ObjectStatus::Live)
            .ok_or(MarkupError::UnknownMarkup)?;
        let annotation = state.annotation().ok_or(MarkupError::UnknownMarkup)?;
        let doc = state.doc().unwrap_or(annotation.target.source);
        let fields = state.fields().unwrap_or_default();
        Ok((annotation, doc, fields))
    }

    /// Writes a `patch` of the annotation `id` with `data` and the time of the change.
    /// With `before`, the fields as read before the change, [`Written::undo`] sets the
    /// fields of `data` back to them.
    fn patch(
        &self,
        id: ObjectId,
        doc: ObjectId,
        mut data: Map<String, Value>,
        base: Option<Vec<Hlc>>,
        before: Option<&Map<String, Value>>,
    ) -> Result<Written, MarkupError> {
        let device = self.identity.id();
        data.insert("modified".into(), Value::from(time_of(self.clock.now_ms())));
        let undo_data = before.map(|_| data.clone());
        let written = self.store.write(Change {
            op: Op::Patch,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base,
            data: Some(data),
        })?;
        let after = written
            .state
            .as_ref()
            .and_then(annotate_model::ObjectState::fields);
        let undo = before
            .zip(undo_data)
            .map(|(before, data)| UndoStep::patch(id, doc, &data, before, after.as_ref()));
        Ok(Written {
            device_changed: self.identity.id() != device,
            undo,
        })
    }

    /// Gives the markup `id` the kind `kind` and the color `color`. The kind changes only
    /// within its class: among the markups on text, between rectangle and ellipse, between
    /// line and arrow. Line width, font size, the pencil of ink and fields of a newer
    /// version in its style stay; ink keeps the opacity of its pencil.
    ///
    /// # Errors
    ///
    /// [`MarkupError::UnknownMarkup`] if there is no such markup outside the trash,
    /// [`MarkupError::Invalid`] for a kind of another class, [`MarkupError::Store`] if
    /// writing fails.
    pub fn set_style(
        &self,
        id: ObjectId,
        kind: StyleKind,
        color: &str,
    ) -> Result<Written, MarkupError> {
        let (annotation, doc, fields) = self.annotation(id)?;
        // A kind of a newer version on text counts as a markup on text.
        // A markup on text kept as a note counts as a note (#221).
        let current = shown_class(&annotation)
            .or_else(|| (annotation.motivation == Motivation::Highlighting).then_some(Class::Text));
        let same_class = kind == annotation.style.kind
            || class_of(&kind).is_some_and(|class| Some(class) == current);
        if !same_class {
            return Err(MarkupError::Invalid(format!(
                "{} cannot become {}",
                annotation.style.kind.as_str(),
                kind.as_str()
            )));
        }
        let opacity = if kind == StyleKind::Ink {
            ink_opacity(annotation.style.tool.as_ref())
        } else {
            opacity_of(&kind)
        };
        let style = Style {
            opacity: Some(opacity),
            kind,
            color: Some(color.to_owned()),
            width: annotation.style.width,
            font_size: annotation.style.font_size,
            tool: annotation.style.tool,
            extra: annotation.style.extra,
        };
        let mut data = Map::new();
        data.insert("aa:style".into(), Value::Object(to_map(&style)?));
        self.patch(id, doc, data, None, Some(&fields))
    }

    /// Sets the note of the markup `id` to `text` (Markdown); empty or only white space
    /// removes it. The note is the first body with a text, as [`Markup::note`] shows it:
    /// its other fields stay, and other bodies (of another program or a newer version)
    /// stay as they are. `dropped` are other versions the user discards (data concept 6.3);
    /// the store adds the versions this change replaces.
    ///
    /// # Errors
    ///
    /// As [`LibraryMarkups::set_style`].
    pub fn set_note(
        &self,
        id: ObjectId,
        text: Option<&str>,
        dropped: &[Hlc],
    ) -> Result<Written, MarkupError> {
        let (annotation, doc, _) = self.annotation(id)?;
        let mut bodies = annotation.body.unwrap_or_default();
        let at = bodies.iter().position(|body| body.value.is_some());
        match (text.filter(|text| !text.trim().is_empty()), at) {
            (Some(text), Some(at)) => bodies[at].value = Some(text.to_owned()),
            (Some(text), None) => bodies.push(Body {
                kind: Some("TextualBody".into()),
                format: Some("text/markdown".into()),
                purpose: Some("commenting".into()),
                value: Some(text.to_owned()),
                extra: Map::new(),
            }),
            (None, Some(at)) => {
                bodies.remove(at);
            }
            (None, None) => {}
        }
        let body = if bodies.is_empty() {
            Value::Null
        } else {
            serde_json::to_value(&bodies).map_err(|err| MarkupError::Invalid(err.to_string()))?
        };
        let mut data = Map::new();
        data.insert("body".into(), body);
        let base = (!dropped.is_empty()).then(|| dropped.to_vec());
        self.patch(id, doc, data, base, None)
    }

    /// Moves the markup `id` to the trash.
    ///
    /// # Errors
    ///
    /// As [`LibraryMarkups::set_style`].
    pub fn delete(&self, id: ObjectId) -> Result<Written, MarkupError> {
        let (_, doc, _) = self.annotation(id)?;
        let before = self.identity.id();
        self.store.delete(ObjectType::Annotation, id, Some(doc))?;
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: UndoStep::restore(vec![(id, doc)]),
        })
    }

    /// Id of the settings object, read from `library.json` anew on every call: if two
    /// devices created the library before they synced, the sync service keeps one
    /// `library.json`, and a running app follows it at once (#157). The id from opening if
    /// the file cannot be read now (evicted, half, gone).
    fn library_id(&self) -> Option<ObjectId> {
        library_object(&*self.files).or(self.opened_library)
    }

    /// The id of the library from `library.json` as a UUID, as links name it (#45); `None`
    /// while the library has none.
    #[must_use]
    pub fn library_uuid(&self) -> Option<Uuid> {
        self.library_id().map(|id| *id.as_uuid())
    }

    /// Path (relative to the library) of the live document `doc` or of the document that
    /// counts for it after two ids were joined (#45, a link from the export); `None` for an
    /// unknown document or one in the trash.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn document_path(&self, doc: ObjectId) -> Result<Option<String>, MarkupError> {
        let canonical = self.store.canonical(doc)?;
        Ok(self.store.document(canonical)?.map(|row| row.path))
    }

    /// The colors of the library with their meanings; the colors passed at opening if the
    /// library has none stored.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn colors(&self) -> Result<Vec<ColorMeaning>, MarkupError> {
        let Some(id) = self.library_id() else {
            return Ok(self.defaults.clone());
        };
        let stored = self
            .store
            .object(&ObjectType::Library, id)?
            .and_then(|state| state.fields())
            .and_then(|mut fields| fields.shift_remove(COLORS))
            .and_then(|value| serde_json::from_value::<Vec<ColorMeaning>>(value).ok())
            .filter(|colors| !colors.is_empty());
        Ok(stored.unwrap_or_else(|| self.defaults.clone()))
    }

    /// Creates `library.json` (and `LIESMICH.txt`) with a new id while the library has
    /// none, on the explicit wish of the user (#193): `library.json` of another device has
    /// not come and may be lost. The device that creates it writes the colors passed at
    /// opening as the settings, as at the creation of a library. If `library.json` is
    /// there, evicted or not, or another creator was faster, nothing is written.
    ///
    /// Returns whether this call created `library.json`. The local state takes the new id
    /// when the library is opened again; the colors follow it at once.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] with [`StoreError::ReadOnly`] if `library.json` is missing
    /// and the library is open read-only all the same, [`StoreError::Unreachable`] without
    /// the companion folder, the error of the file access or of writing the settings.
    pub fn create_library(&self) -> Result<bool, MarkupError> {
        // A library open read-only has its `library.json`: then there is nothing to create.
        match self.files.read_from(LIBRARY_FILE, 0) {
            Ok(_) | Err(FileError::NotDownloaded) => return Ok(false),
            Err(FileError::NotFound) => {}
            Err(err) => return Err(StoreError::from(err).into()),
        }
        if let Some(newer) = self.store.newer_format() {
            return Err(StoreError::ReadOnly(newer).into());
        }
        // Without the companion folder the library is not reachable: no new library at the
        // old place (#238).
        self.store.reachable()?;
        if !create_library_files(&*self.files).map_err(StoreError::from)? {
            return Ok(false);
        }
        if let Some(id) = library_object(&*self.files)
            && self.store.object(&ObjectType::Library, id)?.is_none()
        {
            self.put_colors(id, &self.defaults)?;
        }
        Ok(true)
    }

    /// Stores `colors` as the colors of the library, for every device.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for colors against the rules of the format,
    /// [`MarkupError::NoLibraryId`] without a readable `library.json`,
    /// [`MarkupError::Store`] if writing fails.
    pub fn set_colors(&self, colors: &[ColorMeaning]) -> Result<Written, MarkupError> {
        let id = self.library_id().ok_or(MarkupError::NoLibraryId)?;
        let before = self.identity.id();
        if let Some(state) = self.store.object(&ObjectType::Library, id)? {
            // Fields of a newer version in a color stay with that color, also when the
            // caller does not know them.
            let stored: Vec<ColorMeaning> = state
                .fields()
                .and_then(|mut fields| fields.shift_remove(COLORS))
                .and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or_default();
            let colors = colors
                .iter()
                .map(|color| {
                    let mut color = color.clone();
                    if color.extra.is_empty()
                        && let Some(known) = stored
                            .iter()
                            .find(|known| known.color.eq_ignore_ascii_case(&color.color))
                    {
                        color.extra.clone_from(&known.extra);
                    }
                    color
                })
                .collect();
            let settings = LibrarySettings {
                colors: Some(colors),
                embed_device: None,
                auto_embed: None,
                extra: Map::new(),
            };
            settings
                .validate()
                .map_err(|err| MarkupError::Invalid(err.to_string()))?;
            self.store.write(Change {
                op: Op::Patch,
                t: ObjectType::Library,
                id,
                doc: None,
                base: None,
                data: Some(to_map(&settings)?),
            })?;
        } else {
            // The settings of the creator are on their way (`library.json` came first): a
            // `patch`, so its `put` still names the embedding device (#48) and the later
            // colors win field by field.
            self.write_colors(id, colors, Op::Patch)?;
        }
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: None,
        })
    }

    /// Which device embeds into the files of the library (data concept 5.4, #48): the one
    /// the settings name in `embed_device`, else the device whose `put` created them, as
    /// every device reads it alike from the companion data. `None` while the library has no
    /// settings yet (no `library.json`, or its creation broke off before the `put`).
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn embed_device(&self) -> Result<EmbedDevice, MarkupError> {
        let state = match self.library_id() {
            Some(id) => self.store.object(&ObjectType::Library, id)?,
            None => None,
        };
        let device = state.and_then(|state| {
            state
                .fields()
                .and_then(|fields| {
                    fields
                        .get(EMBED_DEVICE)
                        .and_then(Value::as_str)
                        .and_then(|text| text.parse::<DeviceId>().ok())
                })
                .or_else(|| state.put_time().map(|hlc| hlc.device))
        });
        let this_device = device.is_some_and(|device| self.identity.ids().contains(&device));
        Ok(EmbedDevice {
            device,
            this_device,
        })
    }

    /// Makes this device the embedding device of the library, for every device: a `patch`
    /// of the settings with its id. The last switch counts.
    ///
    /// # Errors
    ///
    /// [`MarkupError::NoLibraryId`] without a readable `library.json`,
    /// [`MarkupError::Store`] if writing fails ([`StoreError::ReadOnly`] in a library open
    /// read-only).
    pub fn set_embed_device(&self) -> Result<Written, MarkupError> {
        self.patch_setting(EMBED_DEVICE, Value::from(self.identity.id().to_string()))
    }

    /// Whether the embedding device embeds into the file of a document of the library when
    /// it is closed (data concept 5.4, #49): `auto_embed` of the settings, `false` without
    /// it.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn auto_embed(&self) -> Result<bool, MarkupError> {
        let state = match self.library_id() {
            Some(id) => self.store.object(&ObjectType::Library, id)?,
            None => None,
        };
        Ok(state
            .as_ref()
            .and_then(|state| state.fields()?.get(AUTO_EMBED)?.as_bool())
            .unwrap_or(false))
    }

    /// Switches embedding on close on or off for the library, for every device: a `patch`
    /// of the settings with this field alone. The last switch counts.
    ///
    /// # Errors
    ///
    /// As [`Self::set_embed_device`].
    pub fn set_auto_embed(&self, on: bool) -> Result<Written, MarkupError> {
        self.patch_setting(AUTO_EMBED, Value::from(on))
    }

    /// Writes `field` of the settings of the library as a `patch` with nothing else.
    fn patch_setting(&self, field: &str, value: Value) -> Result<Written, MarkupError> {
        let id = self.library_id().ok_or(MarkupError::NoLibraryId)?;
        let before = self.identity.id();
        let mut data = Map::new();
        data.insert(field.into(), value);
        self.store.write(Change {
            op: Op::Patch,
            t: ObjectType::Library,
            id,
            doc: None,
            base: None,
            data: Some(data),
        })?;
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: None,
        })
    }

    /// The settings of a library this device just created: `colors`, and this device as the
    /// embedding device (#48), named so that no later `put` can move it.
    fn put_colors(&self, id: ObjectId, colors: &[ColorMeaning]) -> Result<(), MarkupError> {
        self.write_colors(id, colors, Op::Put)
    }

    /// Writes `colors` as the settings of the library with `op`; a `put` names this device
    /// as the embedding device.
    fn write_colors(
        &self,
        id: ObjectId,
        colors: &[ColorMeaning],
        op: Op,
    ) -> Result<(), MarkupError> {
        let settings = LibrarySettings {
            colors: Some(colors.to_vec()),
            embed_device: matches!(op, Op::Put).then(|| self.identity.id().to_string()),
            auto_embed: None,
            extra: Map::new(),
        };
        settings
            .validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        self.store.write(Change {
            op,
            t: ObjectType::Library,
            id,
            doc: None,
            base: None,
            data: Some(to_map(&settings)?),
        })?;
        Ok(())
    }

    /// Takes the copy of `handle` over as a document of its own, with copies of the
    /// markups of the original (data concept, section 4). Afterwards `handle` names the
    /// new document.
    ///
    /// # Errors
    ///
    /// [`MarkupError::NotMarkable`] if the file is no copy, [`MarkupError::Store`] if
    /// writing fails.
    pub fn adopt_copy(&self, handle: &DocumentHandle) -> Result<Written, MarkupError> {
        let mut status = handle.lock();
        let DocumentStatus::Copy { original } = &*status else {
            return Err(MarkupError::NotMarkable);
        };
        let _registering = self
            .registering
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Taken over through another handle of the same file in the meantime.
        if let Some(doc) = self.registered(&handle.facts)? {
            *status = DocumentStatus::Document(doc);
            return Ok(Written {
                device_changed: false,
                undo: None,
            });
        }
        let before = self.identity.id();
        let doc = self.store.adopt_copy(*original, &handle.facts)?;
        *status = DocumentStatus::Document(doc);
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: None,
        })
    }

    /// Reads what is new in the logs of all devices: how many lines changed an object and
    /// how many logs could not be read yet.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if reading fails.
    pub fn refresh(&self) -> Result<MarkupsRefreshed, MarkupError> {
        let refreshed = self.store.refresh()?;
        self.report(&refreshed);
        Ok(MarkupsRefreshed {
            changed: refreshed.changed,
            evicted: refreshed.evicted.len(),
            waiting: refreshed.waiting.len(),
            quarantined: refreshed.quarantined,
        })
    }
}

/// What one [`LibraryMarkups::refresh`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkupsRefreshed {
    /// Lines that changed an object; only then does an open document draw again.
    pub changed: usize,
    /// Logs that are not on the device yet. Their download is asked for; the shell looks
    /// again a little later, since the system does not always report the arrival (#35).
    pub evicted: usize,
    /// Logs of other devices whose reading waits at a line that may still be in transfer.
    pub waiting: usize,
    /// Lines that went into quarantine in this pass; each is in the error log.
    pub quarantined: usize,
}

/// A selection on one page: characters `start..end` of its text, end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub page: u32,
    pub start: u32,
    pub end: u32,
}

#[cfg(test)]
mod tests;
