//! UniFFI shell of Amiscara Annotate for the native apps.
//!
//! Contains no logic of its own, only the bridge to the core: every type here mirrors one
//! of `annotate-core` and every call passes straight through.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

uniffi::setup_scaffolding!();

/// Version of the core, passed through from `annotate-core` (Swift: `coreVersion()`).
#[uniffi::export]
#[must_use]
pub fn core_version() -> String {
    annotate_core::version().to_owned()
}

/// Smallest move inside a page that counts for the reading position across devices,
/// `annotate_core::READING_OFFSET_STEP` (Swift: `readingOffsetStep()`); the app keeps the
/// same value as `ReadingPlace.offsetStep`, the Swift smoke test compares both.
#[uniffi::export]
#[must_use]
pub const fn reading_offset_step() -> f32 {
    annotate_core::READING_OFFSET_STEP
}

/// Size of a displayed page in points, mirrors `annotate_core::PageSize`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

impl From<annotate_core::PageSize> for PageSize {
    fn from(size: annotate_core::PageSize) -> Self {
        Self {
            width: size.width,
            height: size.height,
        }
    }
}

impl From<PageSize> for annotate_core::PageSize {
    fn from(size: PageSize) -> Self {
        Self {
            width: size.width,
            height: size.height,
        }
    }
}

/// A rectangular part of a page at `scale` pixels per point, mirrors
/// `annotate_core::TileRequest`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct TileRequest {
    pub page: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl From<annotate_core::TileRequest> for TileRequest {
    fn from(request: annotate_core::TileRequest) -> Self {
        Self {
            page: request.page,
            x: request.x,
            y: request.y,
            width: request.width,
            height: request.height,
            scale: request.scale,
        }
    }
}

impl From<TileRequest> for annotate_core::TileRequest {
    fn from(request: TileRequest) -> Self {
        Self {
            page: request.page,
            x: request.x,
            y: request.y,
            width: request.width,
            height: request.height,
            scale: request.scale,
        }
    }
}

/// Rendered pixels of a tile: RGBA8, rows top to bottom, stride `width * 4`,
/// mirrors `annotate_core::Tile`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Tile {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl From<annotate_core::Tile> for Tile {
    fn from(tile: annotate_core::Tile) -> Self {
        Self {
            width: tile.width,
            height: tile.height,
            rgba: tile.rgba,
        }
    }
}

impl From<Tile> for annotate_core::Tile {
    fn from(tile: Tile) -> Self {
        Self {
            width: tile.width,
            height: tile.height,
            rgba: tile.rgba,
        }
    }
}

/// One entry of the document outline, flat: UniFFI has no recursive records. Mirrors
/// `annotate_core::OutlineEntry` with the target spread into `page` and `top`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct OutlineEntry {
    /// Title, empty if the PDF has none.
    pub title: String,
    /// Depth in the tree, 0 for the top entries. A child directly follows its parent.
    pub level: u32,
    /// Target page (from 0), `None` if the entry leads nowhere in this document.
    pub page: Option<u32>,
    /// Top edge of the target in points of the displayed page, `None` for the top of the page.
    pub top: Option<f32>,
}

impl From<annotate_core::OutlineEntry> for OutlineEntry {
    fn from(entry: annotate_core::OutlineEntry) -> Self {
        Self {
            title: entry.title,
            level: entry.level,
            page: entry.target.map(|t| t.page),
            top: entry.target.and_then(|t| t.top),
        }
    }
}

/// How a page is coloured, mirrors `annotate_core::PageStyle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PageStyle {
    /// Colours of the PDF.
    Normal,
    /// Warm paper, images tinted too.
    Sepia,
    /// Dark page with light text, images unchanged.
    Night,
}

impl From<annotate_core::PageStyle> for PageStyle {
    fn from(style: annotate_core::PageStyle) -> Self {
        match style {
            annotate_core::PageStyle::Normal => Self::Normal,
            annotate_core::PageStyle::Sepia => Self::Sepia,
            annotate_core::PageStyle::Night => Self::Night,
        }
    }
}

impl From<PageStyle> for annotate_core::PageStyle {
    fn from(style: PageStyle) -> Self {
        match style {
            PageStyle::Normal => Self::Normal,
            PageStyle::Sepia => Self::Sepia,
            PageStyle::Night => Self::Night,
        }
    }
}

/// Where a link leads, mirrors `annotate_core::LinkTarget`.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LinkTarget {
    /// A place in the document: `left` and `top` belong at the top left of the view, in
    /// points of the displayed page; `None` keeps that axis of the view.
    Page {
        page: u32,
        left: Option<f32>,
        top: Option<f32>,
    },
    /// A web or mail address (`http`, `https`, `mailto`), to be opened only after asking.
    Web { uri: String },
}

impl From<annotate_core::LinkTarget> for LinkTarget {
    fn from(target: annotate_core::LinkTarget) -> Self {
        match target {
            annotate_core::LinkTarget::Page { page, left, top } => Self::Page { page, left, top },
            annotate_core::LinkTarget::Uri(uri) => Self::Web { uri },
        }
    }
}

/// A link of a page with its text, mirrors `annotate_core::LinkEntry`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LinkEntry {
    /// Empty for a link without text, as on a picture.
    pub text: String,
    pub target: LinkTarget,
}

/// Error of a session or document, mirrors `annotate_core::EngineError`.
///
/// Flat: in Swift every case carries `message`, the text of the core error (`Display`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
#[uniffi(flat_error)]
pub enum AnnotateError {
    /// The engine library could not be loaded.
    LibraryNotFound { detail: String },
    /// The PDF file does not exist or cannot be read.
    FileNotFound,
    /// The data is not a readable PDF.
    InvalidPdf,
    /// The document needs a password, or the given password is wrong.
    Password,
    /// No open document has this id.
    UnknownDocument,
    /// The page index is not below the page count.
    PageOutOfRange,
    /// The tile request is out of bounds (size or scale).
    InvalidTile { detail: String },
    /// Any other engine failure.
    Engine { detail: String },
    /// Data of the app could not be saved (e.g. the reading positions).
    Storage { detail: String },
    /// The full-text index failed.
    Index { detail: String },
    /// The tile was cancelled (`AnnotateTileJob.cancel`) or taken already.
    Cancelled,
}

impl From<annotate_core::EngineError> for AnnotateError {
    fn from(err: annotate_core::EngineError) -> Self {
        use annotate_core::EngineError as E;
        match err {
            E::LibraryNotFound(detail) => Self::LibraryNotFound { detail },
            E::FileNotFound => Self::FileNotFound,
            E::InvalidPdf => Self::InvalidPdf,
            E::Password => Self::Password,
            E::UnknownDocument => Self::UnknownDocument,
            E::PageOutOfRange => Self::PageOutOfRange,
            E::InvalidTile(detail) => Self::InvalidTile { detail },
            E::Engine(detail) => Self::Engine { detail },
        }
    }
}

impl From<AnnotateError> for annotate_core::EngineError {
    fn from(err: AnnotateError) -> Self {
        match err {
            AnnotateError::LibraryNotFound { detail } => Self::LibraryNotFound(detail),
            AnnotateError::FileNotFound => Self::FileNotFound,
            AnnotateError::InvalidPdf => Self::InvalidPdf,
            AnnotateError::Password => Self::Password,
            AnnotateError::UnknownDocument => Self::UnknownDocument,
            AnnotateError::PageOutOfRange => Self::PageOutOfRange,
            AnnotateError::InvalidTile { detail } => Self::InvalidTile(detail),
            AnnotateError::Engine { detail }
            | AnnotateError::Storage { detail }
            | AnnotateError::Index { detail } => Self::Engine(detail),
            AnnotateError::Cancelled => {
                Self::Engine(annotate_core::JobError::Cancelled.to_string())
            }
        }
    }
}

impl From<annotate_core::JobError> for AnnotateError {
    fn from(err: annotate_core::JobError) -> Self {
        use annotate_core::JobError as J;
        match err {
            J::Cancelled => Self::Cancelled,
            J::Engine(err) => err.into(),
            J::UnknownDocument => Self::UnknownDocument,
            J::InvalidRequest(detail) => Self::InvalidTile { detail },
            other @ (J::Stopped | J::EnginePanicked) => Self::Engine {
                detail: other.to_string(),
            },
        }
    }
}

impl From<annotate_core::IndexError> for AnnotateError {
    fn from(err: annotate_core::IndexError) -> Self {
        Self::Index { detail: err.0 }
    }
}

impl std::fmt::Display for AnnotateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Index { detail } => annotate_core::IndexError(detail.clone()).fmt(f),
            other => annotate_core::EngineError::from(other.clone()).fmt(f),
        }
    }
}

impl std::error::Error for AnnotateError {}

impl From<annotate_core::ReadingError> for AnnotateError {
    fn from(err: annotate_core::ReadingError) -> Self {
        Self::Storage {
            detail: err.to_string(),
        }
    }
}

impl From<annotate_core::SettingsError> for AnnotateError {
    fn from(err: annotate_core::SettingsError) -> Self {
        Self::Storage {
            detail: err.to_string(),
        }
    }
}

impl From<annotate_core::ToolError> for AnnotateError {
    fn from(err: annotate_core::ToolError) -> Self {
        Self::Storage {
            detail: err.to_string(),
        }
    }
}

/// A session of the app, wraps `annotate_core::Session`.
#[derive(uniffi::Object)]
pub struct AnnotateSession {
    inner: annotate_core::Session,
}

#[uniffi::export]
impl AnnotateSession {
    /// Starts a session with PDFium from `pdfium_library`, the full path of the library file.
    #[uniffi::constructor]
    pub fn new(pdfium_library: String) -> Result<Arc<Self>, AnnotateError> {
        Ok(Arc::new(Self {
            inner: annotate_core::Session::new(Path::new(&pdfium_library))?,
        }))
    }

    /// Opens a PDF file. `password` unlocks an encrypted document.
    pub fn open(
        &self,
        path: String,
        password: Option<String>,
    ) -> Result<Arc<AnnotateDocument>, AnnotateError> {
        Ok(Arc::new(AnnotateDocument {
            inner: self.inner.open(Path::new(&path), password.as_deref())?,
        }))
    }

    /// Opens the full-text index of the library behind `files` in the cache folder `dir`
    /// (full path, the folder belongs to the index alone). Indexing starts with the first
    /// `update`.
    pub fn open_index(
        &self,
        files: Arc<dyn LibraryFiles>,
        dir: String,
    ) -> Result<Arc<AnnotateLibraryIndex>, AnnotateError> {
        Ok(Arc::new(AnnotateLibraryIndex {
            inner: self
                .inner
                .open_index(Arc::new(ForeignFiles { files }), Path::new(&dir))?,
        }))
    }

    /// Renders the first page of the PDF at `path` whole, its longer edge `max_edge_px`
    /// pixels long, for the grid of the library.
    pub fn thumbnail(&self, path: String, max_edge_px: u32) -> Result<Tile, AnnotateError> {
        Ok(self.inner.thumbnail(Path::new(&path), max_edge_px)?.into())
    }

    /// Renders `page` of the PDF at `path` whole, its longer edge `max_edge_px` pixels
    /// long, for the preview of a search hit; with `hit` (characters of the page text) also
    /// the boxes of the hit, one per line.
    pub fn page_preview(
        &self,
        path: String,
        page: u32,
        max_edge_px: u32,
        hit: Option<CharRange>,
    ) -> Result<PagePreview, AnnotateError> {
        Ok(self
            .inner
            .page_preview(Path::new(&path), page, max_edge_px, hit.map(Into::into))?
            .into())
    }
}

/// A box on a page in points of the displayed page, mirrors `annotate_core::Rect`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct PageRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl From<annotate_core::Rect> for PageRect {
    fn from(rect: annotate_core::Rect) -> Self {
        Self {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }
}

/// A line of the page text, mirrors `annotate_core::TextLine`: one character in `text` and
/// two values in `edges` (left, right) for each character `start..end`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PageLine {
    pub start: u32,
    pub end: u32,
    pub rect: PageRect,
    pub text: String,
    pub edges: Vec<f32>,
}

impl From<annotate_core::TextLine> for PageLine {
    fn from(line: annotate_core::TextLine) -> Self {
        Self {
            start: line.start,
            end: line.end,
            rect: line.rect.into(),
            text: line.text,
            edges: line.edges,
        }
    }
}

/// Where a step of one line ends, mirrors `annotate_core::LineStep`: `x` goes to the next
/// step.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct LineStep {
    pub index: u32,
    pub x: f32,
}

impl From<annotate_core::LineStep> for LineStep {
    fn from(step: annotate_core::LineStep) -> Self {
        Self {
            index: step.index,
            x: step.x,
        }
    }
}

/// A page rendered whole with the boxes of a hit, mirrors `annotate_core::PagePreview`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PagePreview {
    pub tile: Tile,
    /// Width of the displayed page in points.
    pub width: f32,
    /// Height of the displayed page in points.
    pub height: f32,
    /// Boxes of the hit in points of the displayed page, one per line.
    pub rects: Vec<PageRect>,
}

impl From<annotate_core::PagePreview> for PagePreview {
    fn from(preview: annotate_core::PagePreview) -> Self {
        Self {
            tile: preview.tile.into(),
            width: preview.size.width,
            height: preview.size.height,
            rects: preview.rects.into_iter().map(Into::into).collect(),
        }
    }
}

/// Urgency of a tile, mirrors `annotate_core::Priority`. Named apart from the priority of
/// the app's own queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AnnotatePriority {
    /// Tiles on screen. Highest.
    Visible,
    /// Thumbnails of the sidebar and tiles of the view ahead of what is on screen.
    Thumbnail,
    /// Everything else. Lowest.
    Background,
}

impl From<AnnotatePriority> for annotate_core::Priority {
    fn from(priority: AnnotatePriority) -> Self {
        match priority {
            AnnotatePriority::Visible => Self::Visible,
            AnnotatePriority::Thumbnail => Self::Thumbnail,
            AnnotatePriority::Background => Self::Background,
        }
    }
}

/// A tile asked for with `AnnotateDocument.request_tile`, wraps `annotate_core::TileJob`.
/// Keeps its document open until released.
#[derive(uniffi::Object)]
pub struct AnnotateTileJob {
    inner: annotate_core::TileJob,
}

#[uniffi::export]
impl AnnotateTileJob {
    /// Blocks until the tile is there. Once only: a second call and every call after
    /// `cancel` fail with `Cancelled`.
    pub fn wait(&self) -> Result<Tile, AnnotateError> {
        Ok(self.inner.wait()?.into())
    }

    /// Cancels the tile, also while another thread waits in `wait`. A tile that renders
    /// already still goes into the cache.
    pub fn cancel(&self) {
        self.inner.cancel();
    }
}

/// An open document, wraps `annotate_core::Document`. Released, it closes the document.
#[derive(uniffi::Object)]
pub struct AnnotateDocument {
    inner: annotate_core::Document,
}

#[uniffi::export]
impl AnnotateDocument {
    /// Number of pages.
    pub fn page_count(&self) -> u32 {
        self.inner.page_count()
    }

    /// Size of the displayed page in points. Page indexes start at 0.
    pub fn page_size(&self, page: u32) -> Result<PageSize, AnnotateError> {
        Ok(self.inner.page_size(page)?.into())
    }

    /// The outline (bookmarks) of the document, flat in reading order. Empty if the PDF has
    /// none.
    pub fn outline(&self) -> Result<Vec<OutlineEntry>, AnnotateError> {
        Ok(self
            .inner
            .outline()?
            .into_iter()
            .map(OutlineEntry::from)
            .collect())
    }

    /// Boxes of the characters `start .. start + count` of the text of `page`, one per
    /// line, in points of the displayed page; character indexes as in a hit of the index.
    pub fn text_rects(
        &self,
        page: u32,
        start: u32,
        count: u32,
    ) -> Result<Vec<PageRect>, AnnotateError> {
        Ok(self
            .inner
            .text_rects(page, start, count)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// The boundary between two characters of the text of `page` at the point `x`, `y`
    /// (points of the displayed page), or at the nearest character at most `tolerance`
    /// points away; `None` without text there. For selecting text.
    pub fn text_position(
        &self,
        page: u32,
        x: f32,
        y: f32,
        tolerance: f32,
    ) -> Result<Option<u32>, AnnotateError> {
        Ok(self.inner.text_position(page, x, y, tolerance)?)
    }

    /// The characters `start..end` of the text of `page` with unified white space, as a
    /// selection is copied.
    pub fn selection_text(&self, page: u32, start: u32, end: u32) -> Result<String, AnnotateError> {
        Ok(self.inner.selection_text(page, start, end)?)
    }

    /// The lines of the text of `page`, for VoiceOver; empty for a page without text.
    pub fn page_lines(&self, page: u32) -> Result<Vec<PageLine>, AnnotateError> {
        Ok(self
            .inner
            .page_lines(page)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// The next stop of a cursor in the text of `page` after `index` (`forward`) or before
    /// it, for selecting with the keyboard.
    pub fn char_boundary(
        &self,
        page: u32,
        index: u32,
        forward: bool,
    ) -> Result<u32, AnnotateError> {
        Ok(self.inner.char_boundary(page, index, forward)?)
    }

    /// The end of the next word (`forward`) or the start of the previous one.
    pub fn word_boundary(
        &self,
        page: u32,
        index: u32,
        forward: bool,
    ) -> Result<u32, AnnotateError> {
        Ok(self.inner.word_boundary(page, index, forward)?)
    }

    /// The position one line below (`down`) or above, nearest to `x`, the value of the step
    /// before; `None` at the edge of the page.
    pub fn line_neighbor(
        &self,
        page: u32,
        index: u32,
        down: bool,
        x: Option<f32>,
    ) -> Result<Option<LineStep>, AnnotateError> {
        Ok(self
            .inner
            .line_neighbor(page, index, down, x)?
            .map(Into::into))
    }

    /// Whether the PDF allows copying its text (bit 5 of `/P`; opened with the owner
    /// password always), see `annotate_core::Document::may_copy`: a permission that cannot
    /// be read counts as denied. The app locks "Copy" for text from the PDF with it.
    pub fn copy_allowed(&self) -> bool {
        self.inner.may_copy()
    }

    /// Renders a tile of a page as RGBA pixels.
    pub fn render_tile(&self, request: TileRequest) -> Result<Tile, AnnotateError> {
        Ok(self.inner.render_tile(&request.into())?.into())
    }

    /// Renders a tile of a page as RGBA pixels, coloured in `style`.
    pub fn render_tile_styled(
        &self,
        request: TileRequest,
        style: PageStyle,
    ) -> Result<Tile, AnnotateError> {
        Ok(self
            .inner
            .render_tile_styled(&request.into(), style.into())?
            .into())
    }

    /// Asks for a tile coloured in `style` at `priority` and returns at once. `wait` on the
    /// job blocks until the tile is there, `cancel` drops it while it waits. A tile of the
    /// grid of 512 pixels comes from the tile cache once the size of its page was asked for.
    pub fn request_tile(
        &self,
        request: TileRequest,
        style: PageStyle,
        priority: AnnotatePriority,
    ) -> Arc<AnnotateTileJob> {
        Arc::new(AnnotateTileJob {
            inner: self
                .inner
                .request_tile(&request.into(), style.into(), priority.into()),
        })
    }

    /// Target of the link at the point `x`, `y` of `page` (points of the displayed page),
    /// or the nearest link at most `tolerance` points away; `None` without one.
    pub fn link_at(
        &self,
        page: u32,
        x: f32,
        y: f32,
        tolerance: f32,
    ) -> Result<Option<LinkTarget>, AnnotateError> {
        Ok(self.inner.link_at(page, x, y, tolerance)?.map(Into::into))
    }

    /// Links of `page` the app opens, with their text, in the order of the page.
    pub fn links(&self, page: u32) -> Result<Vec<LinkEntry>, AnnotateError> {
        Ok(self
            .inner
            .links(page)?
            .into_iter()
            .map(|link| LinkEntry {
                text: link.text,
                target: link.target.into(),
            })
            .collect())
    }
}

/// Folder of the log files inside a library, relative to its root, passed through from
/// `annotate-core` (Swift: `libraryLogFolder()`).
///
/// The shell builds the path of its own log from it instead of spelling it out again:
/// `AnnotateLibrary.append_line` takes nothing else.
#[uniffi::export]
#[must_use]
pub fn library_log_folder() -> String {
    annotate_core::LOG_FOLDER.to_owned()
}

/// Companion folder of a library, relative to its root, passed through from `annotate-core`
/// (Swift: `libraryDataFolder()`). Everything the app writes beside the PDFs lies below it.
#[uniffi::export]
#[must_use]
pub fn library_data_folder() -> String {
    annotate_core::DATA_FOLDER.to_owned()
}

/// Whether a file of the library lies on the device, mirrors `annotate_core::FileState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FileState {
    /// The content lies on the device and can be read.
    Local,
    /// Only the placeholder lies on the device, the content has to be fetched.
    NotDownloaded,
    /// The download has been asked for and has not arrived yet.
    Downloading,
}

impl From<annotate_core::FileState> for FileState {
    fn from(state: annotate_core::FileState) -> Self {
        match state {
            annotate_core::FileState::Local => Self::Local,
            annotate_core::FileState::NotDownloaded => Self::NotDownloaded,
            annotate_core::FileState::Downloading => Self::Downloading,
        }
    }
}

impl From<FileState> for annotate_core::FileState {
    fn from(state: FileState) -> Self {
        match state {
            FileState::Local => Self::Local,
            FileState::NotDownloaded => Self::NotDownloaded,
            FileState::Downloading => Self::Downloading,
        }
    }
}

/// One file of the library, mirrors `annotate_core::FileEntry`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileEntry {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// Size in bytes, `0` while the file is not downloaded.
    pub size: u64,
    /// Time of the last change in milliseconds since 1970-01-01 UTC, `0` if unknown.
    pub modified: u64,
    pub state: FileState,
}

impl From<annotate_core::FileEntry> for FileEntry {
    fn from(entry: annotate_core::FileEntry) -> Self {
        Self {
            path: entry.path,
            size: entry.size,
            modified: entry.modified,
            state: entry.state.into(),
        }
    }
}

impl From<FileEntry> for annotate_core::FileEntry {
    fn from(entry: FileEntry) -> Self {
        Self {
            path: entry.path,
            size: entry.size,
            modified: entry.modified,
            state: entry.state.into(),
        }
    }
}

/// Error of a file access, mirrors `annotate_core::FileError`.
///
/// Not flat: the shell throws it from its own implementation of [`LibraryFiles`], so every
/// case has to arrive on the Rust side as itself.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum FileAccessError {
    /// No file lies at this path.
    NotFound,
    /// The file is known but its content is not on the device yet.
    NotDownloaded,
    /// Any other failure of the file system or of the shell.
    Io { detail: String },
}

impl From<annotate_core::FileError> for FileAccessError {
    fn from(err: annotate_core::FileError) -> Self {
        use annotate_core::FileError as E;
        match err {
            E::NotFound => Self::NotFound,
            E::NotDownloaded => Self::NotDownloaded,
            E::Io(detail) => Self::Io { detail },
        }
    }
}

impl From<FileAccessError> for annotate_core::FileError {
    fn from(err: FileAccessError) -> Self {
        match err {
            FileAccessError::NotFound => Self::NotFound,
            FileAccessError::NotDownloaded => Self::NotDownloaded,
            FileAccessError::Io { detail } => Self::Io(detail),
        }
    }
}

/// An error the shell did not declare (any other exception in Swift) becomes `Io`.
impl From<uniffi::UnexpectedUniFFICallbackError> for FileAccessError {
    fn from(err: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Io { detail: err.reason }
    }
}

impl std::fmt::Display for FileAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        annotate_core::FileError::from(self.clone()).fmt(f)
    }
}

impl std::error::Error for FileAccessError {}

/// File access of one library, implemented by the shell (Swift: protocol `LibraryFiles`).
///
/// Mirrors `annotate_core::LibraryFiles`. The core calls these methods while it holds its
/// own lock, so an implementation must never call back into [`AnnotateLibrary`].
#[uniffi::export(foreign)]
pub trait LibraryFiles: Send + Sync {
    /// All files of the library, folders walked recursively, folders themselves left out.
    fn list(&self) -> Result<Vec<FileEntry>, FileAccessError>;

    /// The files below `folder` (relative to the root, ends in `/`), walked recursively,
    /// paths relative to the root. A folder that does not exist yields no files.
    fn list_folder(&self, folder: String) -> Result<Vec<FileEntry>, FileAccessError>;

    /// Whether the folder `folder` (relative to the root, ends in `/`) lies in the library,
    /// also with only evicted files in it; `false` if it or the root is missing. Looks at
    /// the folder alone, without walking it: the store asks before every write whether the
    /// companion folder is reachable (#238).
    fn folder_exists(&self, folder: String) -> Result<bool, FileAccessError>;

    /// Reads the file from `offset` to its end. A file that is not downloaded is not
    /// fetched but reported as `NotDownloaded`.
    fn read_from(&self, path: String, offset: u64) -> Result<Vec<u8>, FileAccessError>;

    /// Appends `data` to the file, creating it and its folders if needed. The bytes are on
    /// the disk when the call returns.
    fn append(&self, path: String, data: Vec<u8>) -> Result<(), FileAccessError>;

    /// Creates the file with `data`, and its folders if needed, only if nothing lies at
    /// `path`, an evicted file (iCloud placeholder) included. `true` if this call created
    /// it, with the bytes on the disk; `false` if something was there, nothing written. Of
    /// two calls at the same time exactly one gets `true` (#157).
    fn create_new(&self, path: String, data: Vec<u8>) -> Result<bool, FileAccessError>;

    /// Puts `data` as the whole content of the file, creating it and its folders if
    /// needed, also over an evicted file: first into a temporary file in the same folder,
    /// then in its place, so a reader never sees a piece. The bytes are on the disk when
    /// the call returns. The file keeps its permissions; a read-only one is not replaced
    /// (error). Only for the device entry (#36), the files of the live export in its target
    /// folder (#43) and a PDF the embedding device embeds into (#47).
    fn replace(&self, path: String, data: Vec<u8>) -> Result<(), FileAccessError>;

    /// Deletes the file, an evicted file (iCloud placeholder) included; folders stay.
    /// `true` if this call deleted it, with the deletion on the disk; `false` if nothing
    /// was there. Only for conflict copies of the own log and the compacted state of an
    /// earlier id of this device (#186).
    fn remove(&self, path: String) -> Result<bool, FileAccessError>;

    /// Asks the system to fetch the content of an evicted file.
    fn start_download(&self, path: String) -> Result<(), FileAccessError>;
}

/// What one refresh of the markups found, mirrors `annotate_core::MarkupsRefreshed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MarkupRefresh {
    /// Lines that changed an object; only then does an open document draw again.
    pub changed: u64,
    /// Logs that are not on the device yet; the shell looks again a little later.
    pub evicted: u32,
    /// Logs of other devices that wait at a line still in transfer.
    pub waiting: u32,
    /// Lines that went into quarantine in this pass.
    pub quarantined: u32,
}

impl From<annotate_core::MarkupsRefreshed> for MarkupRefresh {
    fn from(refreshed: annotate_core::MarkupsRefreshed) -> Self {
        Self {
            changed: u64::try_from(refreshed.changed).unwrap_or(u64::MAX),
            evicted: u32::try_from(refreshed.evicted).unwrap_or(u32::MAX),
            waiting: u32::try_from(refreshed.waiting).unwrap_or(u32::MAX),
            quarantined: u32::try_from(refreshed.quarantined).unwrap_or(u32::MAX),
        }
    }
}

/// What the entry of a device in `devices/` says, mirrors `annotate_core::EntryState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AnnotateEntryState {
    Ok,
    /// The device has logs but no entry.
    Missing,
    /// Not on this device yet; its download is asked for.
    Evicted,
    Unreadable,
}

impl From<annotate_core::EntryState> for AnnotateEntryState {
    fn from(state: annotate_core::EntryState) -> Self {
        match state {
            annotate_core::EntryState::Ok => Self::Ok,
            annotate_core::EntryState::Missing => Self::Missing,
            annotate_core::EntryState::Evicted => Self::Evicted,
            annotate_core::EntryState::Unreadable => Self::Unreadable,
        }
    }
}

/// Why a line is in quarantine, mirrors `annotate_core::QuarantineReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AnnotateQuarantineReason {
    /// The rest of a write that broke off; nothing is missing.
    Rest,
    /// A broken line.
    Damaged,
    /// A line against the format.
    Format,
    /// A line of a newer version, read after an update.
    Newer,
    /// A line more than 24 hours in the future, read at its time.
    Future,
}

impl From<annotate_core::QuarantineReason> for AnnotateQuarantineReason {
    fn from(reason: annotate_core::QuarantineReason) -> Self {
        match reason {
            annotate_core::QuarantineReason::Rest => Self::Rest,
            annotate_core::QuarantineReason::Damaged => Self::Damaged,
            annotate_core::QuarantineReason::Format => Self::Format,
            annotate_core::QuarantineReason::Newer => Self::Newer,
            annotate_core::QuarantineReason::Future => Self::Future,
        }
    }
}

/// Missing changes between two month files of a device, mirrors `annotate_core::LogGap`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AnnotateLogGap {
    /// Month of the earlier file, `yyyy-mm`.
    pub after: String,
    /// Month of the later file, `yyyy-mm`.
    pub before: String,
}

/// One device of a library, mirrors `annotate_core::DeviceStatus`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AnnotateDeviceStatus {
    /// Device id (UUID).
    pub device: String,
    /// The id this device writes under.
    pub is_this_device: bool,
    pub entry: AnnotateEntryState,
    /// `macos`, `ios`, `windows`, `linux`, `android` or what a newer version writes.
    pub platform: Option<String>,
    /// The day in UTC it was last active, `yyyy-mm-dd`.
    pub active: Option<String>,
    /// Whole days from `active` to today in UTC.
    pub inactive_days: Option<u32>,
    /// Latest time of the lines read from its logs, milliseconds since 1970.
    pub latest_ms: Option<u64>,
    /// Size of its logs on this device in bytes.
    pub bytes: u64,
    pub logs: u32,
    /// Logs not on this device yet.
    pub evicted: u32,
    /// Logs that wait at a line in transfer.
    pub waiting: u32,
    pub gaps: Vec<AnnotateLogGap>,
    /// Silent for 7 to 179 days: the app shows a hint.
    pub silent: bool,
}

impl From<annotate_core::DeviceStatus> for AnnotateDeviceStatus {
    fn from(status: annotate_core::DeviceStatus) -> Self {
        let count = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        Self {
            device: status.device.to_string(),
            is_this_device: status.this,
            entry: status.entry.into(),
            platform: status.platform,
            active: status.active,
            inactive_days: status
                .inactive_days
                .map(|days| u32::try_from(days).unwrap_or(u32::MAX)),
            latest_ms: status.latest_ms,
            bytes: status.bytes,
            logs: count(status.logs),
            evicted: count(status.evicted),
            waiting: count(status.waiting),
            gaps: status
                .gaps
                .into_iter()
                .map(|gap| AnnotateLogGap {
                    after: gap.after,
                    before: gap.before,
                })
                .collect(),
            silent: status.silent,
        }
    }
}

/// A line in quarantine, mirrors `annotate_core::QuarantineEntry`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AnnotateQuarantineEntry {
    /// The log, relative to the root of the library.
    pub path: String,
    /// The device of the log, from its path.
    pub device: Option<String>,
    /// Where the line starts in the log.
    pub offset: u64,
    pub reason: AnnotateQuarantineReason,
    /// When it went into quarantine, milliseconds since 1970.
    pub since_ms: u64,
}

impl From<annotate_core::QuarantineEntry> for AnnotateQuarantineEntry {
    fn from(entry: annotate_core::QuarantineEntry) -> Self {
        let device = entry
            .path
            .strip_prefix(annotate_core::LOG_FOLDER)
            .and_then(|rest| rest.split_once('/'))
            .and_then(|(device, _)| device.parse::<annotate_core::DeviceId>().ok())
            .map(|device| device.to_string());
        Self {
            path: entry.path,
            device,
            offset: entry.offset,
            reason: entry.reason.into(),
            since_ms: entry.since,
        }
    }
}

/// The devices of a library and its lines in quarantine, for the view "Sync"
/// (`annotate_core::SyncStatus`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AnnotateSyncStatus {
    /// This device first, then by the day last active.
    pub devices: Vec<AnnotateDeviceStatus>,
    /// Latest first.
    pub quarantine: Vec<AnnotateQuarantineEntry>,
    /// The newer format version of `library.json` if the library is open read-only (#158).
    pub newer_format: Option<u64>,
    /// `library.json` is not in the library, not even evicted (#193).
    pub library_missing: bool,
    /// Names of the conflict copies of `library.json` in the companion folder.
    pub library_copies: Vec<String>,
    /// Why the daily backup failed in the last pass (#255), `None` without error.
    pub backup_error: Option<String>,
}

impl From<annotate_core::SyncStatus> for AnnotateSyncStatus {
    fn from(status: annotate_core::SyncStatus) -> Self {
        Self {
            devices: status.devices.into_iter().map(Into::into).collect(),
            quarantine: status.quarantine.into_iter().map(Into::into).collect(),
            newer_format: status.newer_format,
            library_missing: status.library_missing,
            library_copies: status.library_copies,
            backup_error: status.backup_error,
        }
    }
}

/// A daily backup of one library for the view "Sync" (#255,
/// `annotate_core::LibraryBackup`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AnnotateLibraryBackup {
    /// Day it was written, `yyyy-mm-dd` in UTC.
    pub date: String,
    /// Id of the library as in `library.json`.
    pub library: String,
    /// Full path of the file, for `AnnotateLibraryMarkups.restore_backup`.
    pub path: String,
    /// Size of the file in bytes.
    pub size: u64,
    /// The backup is of the id the library had before it lost its companion folder.
    pub earlier: bool,
}

impl From<annotate_core::LibraryBackup> for AnnotateLibraryBackup {
    fn from(backup: annotate_core::LibraryBackup) -> Self {
        Self {
            date: backup.entry.date,
            library: backup.entry.library,
            path: backup.entry.path.to_string_lossy().into_owned(),
            size: backup.entry.size,
            earlier: backup.earlier,
        }
    }
}

/// What playing back a backup did (`annotate_core::RestoredBackup`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AnnotateRestoredBackup {
    /// Objects written back into the own log.
    pub written: u64,
    /// Objects passed over: still known to the library, deleted for good, or of a type
    /// that is not played back.
    pub skipped: u64,
    /// Logs that were not read yet: then nothing was written, try again later.
    pub waiting: Vec<String>,
    /// Whether the colors of the backup became the colors of the library.
    pub colors: bool,
    /// Own log lines brought back from the backup of the own logs of the same day (#58).
    pub lines: u64,
}

impl From<annotate_core::RestoredBackup> for AnnotateRestoredBackup {
    fn from(restored: annotate_core::RestoredBackup) -> Self {
        Self {
            written: restored.written as u64,
            skipped: restored.skipped as u64,
            waiting: restored.waiting,
            colors: restored.colors,
            lines: restored.lines as u64,
        }
    }
}

/// The id in `library.json` of the library behind `files` (#255), `None` if the file is
/// missing, not downloaded or holds no id; reads only that file
/// (`annotate_core::library_key`).
#[uniffi::export]
#[must_use]
pub fn library_key(files: Arc<dyn LibraryFiles>) -> Option<String> {
    annotate_core::library_key(&ForeignFiles { files })
}

/// Passes the foreign trait through to the core, the only place that converts the types.
struct ForeignFiles {
    files: Arc<dyn LibraryFiles>,
}

impl annotate_core::LibraryFiles for ForeignFiles {
    fn list(&self) -> Result<Vec<annotate_core::FileEntry>, annotate_core::FileError> {
        Ok(self
            .files
            .list()?
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>())
    }

    fn list_folder(
        &self,
        folder: &str,
    ) -> Result<Vec<annotate_core::FileEntry>, annotate_core::FileError> {
        Ok(self
            .files
            .list_folder(folder.to_owned())?
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>())
    }

    fn folder_exists(&self, folder: &str) -> Result<bool, annotate_core::FileError> {
        Ok(self.files.folder_exists(folder.to_owned())?)
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, annotate_core::FileError> {
        Ok(self.files.read_from(path.to_owned(), offset)?)
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), annotate_core::FileError> {
        Ok(self.files.append(path.to_owned(), data.to_vec())?)
    }

    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, annotate_core::FileError> {
        Ok(self.files.create_new(path.to_owned(), data.to_vec())?)
    }

    fn replace(&self, path: &str, data: &[u8]) -> Result<(), annotate_core::FileError> {
        Ok(self.files.replace(path.to_owned(), data.to_vec())?)
    }

    fn remove(&self, path: &str) -> Result<bool, annotate_core::FileError> {
        Ok(self.files.remove(path.to_owned())?)
    }

    fn start_download(&self, path: &str) -> Result<(), annotate_core::FileError> {
        Ok(self.files.start_download(path.to_owned())?)
    }
}

/// Last lines of one log file, mirrors `annotate_core::LogTail`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LogTail {
    /// Path of the log file relative to the root of the library.
    pub path: String,
    /// The last lines that have been read, oldest first, at most 20.
    pub lines: Vec<String>,
    /// Offset of the first byte that has not been read yet.
    pub read_offset: u64,
}

impl From<annotate_core::LogTail> for LogTail {
    fn from(tail: annotate_core::LogTail) -> Self {
        Self {
            path: tail.path,
            lines: tail.lines,
            read_offset: tail.read_offset,
        }
    }
}

impl From<LogTail> for annotate_core::LogTail {
    fn from(tail: LogTail) -> Self {
        Self {
            path: tail.path,
            lines: tail.lines,
            read_offset: tail.read_offset,
        }
    }
}

/// What the library looks like right now, mirrors `annotate_core::LibrarySnapshot`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibrarySnapshot {
    /// All files, sorted by path.
    pub files: Vec<FileEntry>,
    /// One entry per log file that has been read, sorted by path.
    pub logs: Vec<LogTail>,
}

impl From<annotate_core::LibrarySnapshot> for LibrarySnapshot {
    fn from(snapshot: annotate_core::LibrarySnapshot) -> Self {
        Self {
            files: snapshot.files.into_iter().map(Into::into).collect(),
            logs: snapshot.logs.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<LibrarySnapshot> for annotate_core::LibrarySnapshot {
    fn from(snapshot: LibrarySnapshot) -> Self {
        Self {
            files: snapshot.files.into_iter().map(Into::into).collect(),
            logs: snapshot.logs.into_iter().map(Into::into).collect(),
        }
    }
}

/// What `append_line` did, mirrors `annotate_core::AppendResult`.
///
/// The line is written whenever the call returns without throwing. `snapshot` is `nil` only
/// when the refresh after the write failed; `refreshError` then carries its text. A caller
/// who treated that as "not written" would write the line twice.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppendResult {
    pub snapshot: Option<LibrarySnapshot>,
    pub refresh_error: Option<String>,
}

impl From<annotate_core::AppendResult> for AppendResult {
    fn from(result: annotate_core::AppendResult) -> Self {
        Self {
            snapshot: result.snapshot.map(Into::into),
            refresh_error: result.refresh_error,
        }
    }
}

impl From<AppendResult> for annotate_core::AppendResult {
    fn from(result: AppendResult) -> Self {
        Self {
            snapshot: result.snapshot.map(Into::into),
            refresh_error: result.refresh_error,
        }
    }
}

/// One library of the app, wraps `annotate_core::Library`.
#[derive(uniffi::Object)]
pub struct AnnotateLibrary {
    inner: annotate_core::Library,
}

#[uniffi::export]
impl AnnotateLibrary {
    /// Opens a library on the file access `files` of the shell.
    #[uniffi::constructor]
    pub fn new(files: Arc<dyn LibraryFiles>) -> Arc<Self> {
        Arc::new(Self {
            inner: annotate_core::Library::new(Arc::new(ForeignFiles { files })),
        })
    }

    /// Lists the library and reads what came in since the last refresh.
    pub fn refresh(&self) -> Result<LibrarySnapshot, FileAccessError> {
        Ok(self.inner.refresh()?.into())
    }

    /// Appends `text` as one line to the log file at `path` and refreshes afterwards.
    ///
    /// Throws only when the line was not written.
    pub fn append_line(&self, path: String, text: String) -> Result<AppendResult, FileAccessError> {
        Ok(self.inner.append_line(&path, &text)?.into())
    }

    /// Asks the system to fetch the content of the file at `path`.
    pub fn download(&self, path: String) -> Result<(), FileAccessError> {
        Ok(self.inner.download(&path)?)
    }
}

/// How the pages stand, mirrors `annotate_core::ReadingView`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReadingView {
    /// All pages below each other, scrolled.
    Continuous,
    /// All pages side by side, scrolled sideways.
    ContinuousHorizontal,
    /// One page at a time, flipped.
    SinglePage,
    /// Two pages side by side, flipped.
    TwoPages,
}

impl From<annotate_core::ReadingView> for ReadingView {
    fn from(view: annotate_core::ReadingView) -> Self {
        match view {
            annotate_core::ReadingView::Continuous => Self::Continuous,
            annotate_core::ReadingView::ContinuousHorizontal => Self::ContinuousHorizontal,
            annotate_core::ReadingView::SinglePage => Self::SinglePage,
            annotate_core::ReadingView::TwoPages => Self::TwoPages,
        }
    }
}

impl From<ReadingView> for annotate_core::ReadingView {
    fn from(view: ReadingView) -> Self {
        match view {
            ReadingView::Continuous => Self::Continuous,
            ReadingView::ContinuousHorizontal => Self::ContinuousHorizontal,
            ReadingView::SinglePage => Self::SinglePage,
            ReadingView::TwoPages => Self::TwoPages,
        }
    }
}

/// Zoom of the view, mirrors `annotate_core::ReadingZoom`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum ReadingZoom {
    /// The widest row fills the width.
    FitWidth,
    /// The current row fits the window.
    FitPage,
    /// Fixed screen points per PDF point, 1 is 100 %.
    Free { zoom: f32 },
}

impl From<annotate_core::ReadingZoom> for ReadingZoom {
    fn from(zoom: annotate_core::ReadingZoom) -> Self {
        match zoom {
            annotate_core::ReadingZoom::FitWidth => Self::FitWidth,
            annotate_core::ReadingZoom::FitPage => Self::FitPage,
            annotate_core::ReadingZoom::Free(zoom) => Self::Free { zoom },
        }
    }
}

impl From<ReadingZoom> for annotate_core::ReadingZoom {
    fn from(zoom: ReadingZoom) -> Self {
        match zoom {
            ReadingZoom::FitWidth => Self::FitWidth,
            ReadingZoom::FitPage => Self::FitPage,
            ReadingZoom::Free { zoom } => Self::Free(zoom),
        }
    }
}

/// Where a document was left, mirrors `annotate_core::ReadingPosition`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct ReadingPosition {
    /// Page at the leading edge of the view (top, side by side left), index from 0.
    pub page: u32,
    /// Leading edge of the view inside `page`, 0 to 1: the top edge in heights of the
    /// page, side by side the left edge in widths of the page.
    pub offset: f32,
    pub view: ReadingView,
    /// Two pages: the first page stands alone.
    pub cover_alone: bool,
    pub zoom: ReadingZoom,
}

impl From<annotate_core::ReadingPosition> for ReadingPosition {
    fn from(position: annotate_core::ReadingPosition) -> Self {
        Self {
            page: position.page,
            offset: position.offset,
            view: position.view.into(),
            cover_alone: position.cover_alone,
            zoom: position.zoom.into(),
        }
    }
}

impl From<ReadingPosition> for annotate_core::ReadingPosition {
    fn from(position: ReadingPosition) -> Self {
        Self {
            page: position.page,
            offset: position.offset,
            view: position.view.into(),
            cover_alone: position.cover_alone,
            zoom: position.zoom.into(),
        }
    }
}

/// The latest reading position of a document over all devices, mirrors
/// `annotate_core::ReadingNews`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ReadingNews {
    /// Page index from 0.
    pub page: u32,
    /// Leading edge inside the page, 0 to 1, along the axis of `view`.
    pub offset: f32,
    /// How the pages stood there; `None` for a view of a newer version.
    pub view: Option<ReadingView>,
    /// Id of the device that wrote it.
    pub device: String,
    /// Whether that is this device.
    pub own: bool,
    /// Platform from the entry of that device (`macos`, `ios`, ...), if readable.
    pub platform: Option<String>,
    /// When it was written, milliseconds since 1970.
    pub time_ms: u64,
}

impl From<annotate_core::ReadingNews> for ReadingNews {
    fn from(news: annotate_core::ReadingNews) -> Self {
        Self {
            page: news.page,
            offset: news.offset,
            view: news.view.map(Into::into),
            device: news.device.to_string(),
            own: news.own,
            platform: news.platform,
            time_ms: news.time_ms,
        }
    }
}

/// Reading positions of this device, wraps `annotate_core::ReadingStore`.
#[derive(uniffi::Object)]
pub struct AnnotateReadingStore {
    inner: annotate_core::ReadingStore,
}

#[uniffi::export]
impl AnnotateReadingStore {
    /// Reads the positions from `data_folder`, the data folder of the app. Never fails: a
    /// missing or broken file gives an empty store.
    #[uniffi::constructor]
    pub fn new(data_folder: String) -> Arc<Self> {
        Arc::new(Self {
            inner: annotate_core::ReadingStore::open(Path::new(&data_folder)),
        })
    }

    /// Position of the document at `path`, if one is known.
    pub fn position(&self, path: String) -> Option<ReadingPosition> {
        self.inner.position(&path).map(Into::into)
    }

    /// Sets the position of the document at `path` and writes the file. Throws `Storage`
    /// when the file was not written; the store keeps the value for this run.
    pub fn set_position(
        &self,
        path: String,
        position: ReadingPosition,
    ) -> Result<(), AnnotateError> {
        Ok(self.inner.set_position(&path, position.into())?)
    }
}

/// A tool with a width or a favorite, mirrors `annotate_core::Tool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ToolKind {
    Pen,
    Marker,
    Fountain,
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Note,
    Textbox,
}

impl From<annotate_core::Tool> for ToolKind {
    fn from(tool: annotate_core::Tool) -> Self {
        use annotate_core::Tool as T;
        match tool {
            T::Pen => Self::Pen,
            T::Marker => Self::Marker,
            T::Fountain => Self::Fountain,
            T::Highlight => Self::Highlight,
            T::Underline => Self::Underline,
            T::Strikeout => Self::Strikeout,
            T::Squiggly => Self::Squiggly,
            T::Rect => Self::Rect,
            T::Ellipse => Self::Ellipse,
            T::Line => Self::Line,
            T::Arrow => Self::Arrow,
            T::Note => Self::Note,
            T::Textbox => Self::Textbox,
        }
    }
}

impl From<ToolKind> for annotate_core::Tool {
    fn from(tool: ToolKind) -> Self {
        match tool {
            ToolKind::Pen => Self::Pen,
            ToolKind::Marker => Self::Marker,
            ToolKind::Fountain => Self::Fountain,
            ToolKind::Highlight => Self::Highlight,
            ToolKind::Underline => Self::Underline,
            ToolKind::Strikeout => Self::Strikeout,
            ToolKind::Squiggly => Self::Squiggly,
            ToolKind::Rect => Self::Rect,
            ToolKind::Ellipse => Self::Ellipse,
            ToolKind::Line => Self::Line,
            ToolKind::Arrow => Self::Arrow,
            ToolKind::Note => Self::Note,
            ToolKind::Textbox => Self::Textbox,
        }
    }
}

/// Width of a tool, mirrors `annotate_core::ToolWidth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ToolWidth {
    Thin,
    Medium,
    Thick,
}

impl From<annotate_core::ToolWidth> for ToolWidth {
    fn from(width: annotate_core::ToolWidth) -> Self {
        match width {
            annotate_core::ToolWidth::Thin => Self::Thin,
            annotate_core::ToolWidth::Medium => Self::Medium,
            annotate_core::ToolWidth::Thick => Self::Thick,
        }
    }
}

impl From<ToolWidth> for annotate_core::ToolWidth {
    fn from(width: ToolWidth) -> Self {
        match width {
            ToolWidth::Thin => Self::Thin,
            ToolWidth::Medium => Self::Medium,
            ToolWidth::Thick => Self::Thick,
        }
    }
}

/// The width of one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ToolWidthEntry {
    pub tool: ToolKind,
    pub width: ToolWidth,
}

/// A favorite, mirrors `annotate_core::ToolFavorite`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ToolFavorite {
    pub tool: ToolKind,
    /// `#RRGGBB`.
    pub color: String,
    pub width: ToolWidth,
}

/// Widths and favorites of this device, mirrors `annotate_core::ToolSettings`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ToolSettings {
    /// Tools without an entry are medium.
    pub widths: Vec<ToolWidthEntry>,
    pub favorites: Vec<ToolFavorite>,
}

/// The tools of this device in `settings.toml`, wraps `annotate_core::ToolStore`.
#[derive(uniffi::Object)]
pub struct AnnotateToolStore {
    inner: annotate_core::ToolStore,
}

#[uniffi::export]
impl AnnotateToolStore {
    /// Reads the tools from `data_folder`, the data folder of the app. Never fails: a
    /// missing or broken file gives the defaults.
    #[uniffi::constructor]
    pub fn new(data_folder: String) -> Arc<Self> {
        Arc::new(Self {
            inner: annotate_core::ToolStore::open(Path::new(&data_folder)),
        })
    }

    /// The widths and favorites.
    pub fn settings(&self) -> ToolSettings {
        let settings = self.inner.settings();
        ToolSettings {
            widths: settings
                .widths
                .into_iter()
                .map(|(tool, width)| ToolWidthEntry {
                    tool: tool.into(),
                    width: width.into(),
                })
                .collect(),
            favorites: settings
                .favorites
                .into_iter()
                .map(|favorite| ToolFavorite {
                    tool: favorite.tool.into(),
                    color: favorite.color,
                    width: favorite.width.into(),
                })
                .collect(),
        }
    }

    /// Sets the width of `tool` and writes the file. Throws `Storage` when the file was not
    /// written; the store keeps the value for this run.
    pub fn set_width(&self, tool: ToolKind, width: ToolWidth) -> Result<(), AnnotateError> {
        Ok(self.inner.set_width(tool.into(), width.into())?)
    }

    /// Replaces the favorites (at most 12) and writes the file. Throws `Storage` when they
    /// break a rule (nothing changes) or the file was not written.
    pub fn set_favorites(&self, favorites: Vec<ToolFavorite>) -> Result<(), AnnotateError> {
        let favorites: Vec<annotate_core::ToolFavorite> = favorites
            .into_iter()
            .map(|favorite| annotate_core::ToolFavorite {
                tool: favorite.tool.into(),
                color: favorite.color,
                width: favorite.width.into(),
            })
            .collect();
        Ok(self.inner.set_favorites(&favorites)?)
    }
}

/// Author name and page theme in `settings.toml`, wraps `annotate_core::SettingsStore`.
#[derive(uniffi::Object)]
pub struct AnnotateSettings {
    inner: annotate_core::SettingsStore,
}

#[uniffi::export]
impl AnnotateSettings {
    /// The settings in `data_folder`, the data folder of the app.
    #[uniffi::constructor]
    pub fn new(data_folder: String) -> Arc<Self> {
        Arc::new(Self {
            inner: annotate_core::SettingsStore::open(Path::new(&data_folder)),
        })
    }

    /// The name new annotations carry, none without one.
    pub fn author(&self) -> Option<String> {
        self.inner.author()
    }

    /// Sets the name of new annotations, trimmed and at most 100 characters; an empty one or
    /// none removes it. Throws `Storage` when the file was not written.
    pub fn set_author(&self, name: Option<String>) -> Result<(), AnnotateError> {
        Ok(self.inner.set_author(name.as_deref())?)
    }

    /// The page theme of every document without its own, none if none is stored.
    pub fn page_theme(&self) -> Option<String> {
        self.inner.page_theme()
    }

    /// Stores the page theme. Throws `Storage` when the file was not written.
    pub fn set_page_theme(&self, theme: String) -> Result<(), AnnotateError> {
        Ok(self.inner.set_page_theme(&theme)?)
    }
}

/// A range of characters, mirrors `annotate_core::CharRange`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CharRange {
    pub start: u32,
    pub count: u32,
}

impl From<annotate_core::CharRange> for CharRange {
    fn from(range: annotate_core::CharRange) -> Self {
        Self {
            start: range.start,
            count: range.count,
        }
    }
}

impl From<CharRange> for annotate_core::CharRange {
    fn from(range: CharRange) -> Self {
        Self {
            start: range.start,
            count: range.count,
        }
    }
}

/// One page with a hit, mirrors `annotate_core::PageHit`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageHit {
    /// Page index, starting at 0.
    pub page: u32,
    /// Index of the first character of the first hit in the page text of the engine.
    pub char_start: u32,
    /// Number of characters of the first hit.
    pub char_count: u32,
    /// Text around the first hit, on one line, with `…` where it was cut.
    pub snippet: String,
    /// The hits inside `snippet`, as character ranges (Unicode scalar values) of `snippet`.
    pub highlights: Vec<CharRange>,
}

impl From<annotate_core::PageHit> for PageHit {
    fn from(hit: annotate_core::PageHit) -> Self {
        Self {
            page: hit.page,
            char_start: hit.char_start,
            char_count: hit.char_count,
            snippet: hit.snippet,
            highlights: hit.highlights.into_iter().map(Into::into).collect(),
        }
    }
}

/// The hits of one document, mirrors `annotate_core::DocumentHits`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DocumentHits {
    /// Path of the file relative to the root of the library.
    pub path: String,
    /// Number of pages with a hit.
    pub page_count: u32,
    /// The first hit pages, at most three, ascending.
    pub pages: Vec<PageHit>,
}

impl From<annotate_core::DocumentHits> for DocumentHits {
    fn from(hits: annotate_core::DocumentHits) -> Self {
        Self {
            path: hits.path,
            page_count: hits.page_count,
            pages: hits.pages.into_iter().map(Into::into).collect(),
        }
    }
}

/// Result of a search in the library, mirrors `annotate_core::LibrarySearchResult`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibrarySearchResult {
    /// Documents with hits, more hit pages first, then by path.
    pub documents: Vec<DocumentHits>,
    /// Number of all documents with a hit, also those beyond the limit.
    pub document_count: u32,
    /// Number of all pages with a hit.
    pub page_count: u32,
    /// PDFs the search could not look into: pending, failed, and not downloaded without an
    /// older text in the index.
    pub not_searched: u32,
}

impl From<annotate_core::LibrarySearchResult> for LibrarySearchResult {
    fn from(result: annotate_core::LibrarySearchResult) -> Self {
        Self {
            documents: result.documents.into_iter().map(Into::into).collect(),
            document_count: result.document_count,
            page_count: result.page_count,
            not_searched: result.not_searched,
        }
    }
}

/// How far the index is, mirrors `annotate_core::IndexStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct IndexStatus {
    /// PDFs whose current text is in the index.
    pub indexed: u32,
    /// PDFs on the device that still have to be read.
    pub pending: u32,
    /// PDFs whose text cannot be read (password, broken, too large).
    pub failed: u32,
    /// PDFs that are not on the device.
    pub not_downloaded: u32,
    /// `true` while the index works.
    pub busy: bool,
}

impl From<annotate_core::IndexStatus> for IndexStatus {
    fn from(status: annotate_core::IndexStatus) -> Self {
        Self {
            indexed: status.indexed,
            pending: status.pending,
            failed: status.failed,
            not_downloaded: status.not_downloaded,
            busy: status.busy,
        }
    }
}

/// Full-text index of one library, wraps `annotate_core::LibraryIndex`. Released, it stops
/// indexing.
#[derive(uniffi::Object)]
pub struct AnnotateLibraryIndex {
    inner: annotate_core::LibraryIndex,
}

#[uniffi::export]
impl AnnotateLibraryIndex {
    /// Hands in the current files of the library, as `AnnotateLibrary.refresh` lists them.
    /// Returns at once, the index works in the background.
    pub fn update(&self, files: Vec<FileEntry>) {
        self.inner
            .update(files.into_iter().map(Into::into).collect());
    }

    /// Searches all indexed pages, up to `max_documents` documents with their first three
    /// hit pages.
    pub fn search(
        &self,
        query: String,
        max_documents: u32,
    ) -> Result<LibrarySearchResult, AnnotateError> {
        Ok(self.inner.search(&query, max_documents)?.into())
    }

    /// All hit pages of the document at `path`, ascending.
    pub fn search_document(
        &self,
        query: String,
        path: String,
    ) -> Result<Vec<PageHit>, AnnotateError> {
        Ok(self
            .inner
            .search_document(&query, &path)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// How far the index is.
    pub fn status(&self) -> IndexStatus {
        self.inner.status().into()
    }
}

// --- Library view: catalog, shelf, thumbnail ---

/// One PDF of a library, mirrors `annotate_core::CatalogDocument`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CatalogDocument {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// File name without the ending `.pdf`.
    pub name: String,
    /// Folder relative to the root, `""` for the root itself.
    pub folder: String,
    /// Size in bytes, `0` while the file is not downloaded.
    pub size: u64,
    /// Time of the last change in milliseconds since 1970, `0` if unknown.
    pub modified_ms: u64,
    pub state: FileState,
}

impl From<annotate_core::CatalogDocument> for CatalogDocument {
    fn from(document: annotate_core::CatalogDocument) -> Self {
        Self {
            path: document.path,
            name: document.name,
            folder: document.folder,
            size: document.size,
            modified_ms: document.modified_ms,
            state: document.state.into(),
        }
    }
}

impl From<CatalogDocument> for annotate_core::CatalogDocument {
    fn from(document: CatalogDocument) -> Self {
        Self {
            path: document.path,
            name: document.name,
            folder: document.folder,
            size: document.size,
            modified_ms: document.modified_ms,
            state: document.state.into(),
        }
    }
}

/// One folder of a library with PDFs in or below it, mirrors `annotate_core::CatalogFolder`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CatalogFolder {
    pub path: String,
    pub name: String,
    /// `0` for a folder in the root.
    pub depth: u32,
    /// Number of PDFs in the folder and below.
    pub count: u32,
}

impl From<annotate_core::CatalogFolder> for CatalogFolder {
    fn from(folder: annotate_core::CatalogFolder) -> Self {
        Self {
            path: folder.path,
            name: folder.name,
            depth: folder.depth,
            count: folder.count,
        }
    }
}

/// What the documents are sorted by, mirrors `annotate_core::SortKey`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SortKey {
    Name,
    /// Last opening on this device, never opened ones last.
    LastOpened,
    Modified,
    Size,
}

impl From<SortKey> for annotate_core::SortKey {
    fn from(key: SortKey) -> Self {
        match key {
            SortKey::Name => Self::Name,
            SortKey::LastOpened => Self::LastOpened,
            SortKey::Modified => Self::Modified,
            SortKey::Size => Self::Size,
        }
    }
}

/// The PDFs of a listing (Swift: `catalogDocuments(files:)`), see `annotate_core::catalog`.
#[uniffi::export]
#[must_use]
pub fn catalog_documents(files: Vec<FileEntry>) -> Vec<CatalogDocument> {
    let files: Vec<annotate_core::FileEntry> = files.into_iter().map(Into::into).collect();
    annotate_core::catalog::documents(&files)
        .into_iter()
        .map(Into::into)
        .collect()
}

/// The folders holding `documents`, sorted like a tree (Swift: `catalogFolders(documents:)`).
#[uniffi::export]
#[must_use]
pub fn catalog_folders(documents: Vec<CatalogDocument>) -> Vec<CatalogFolder> {
    let documents: Vec<annotate_core::CatalogDocument> =
        documents.into_iter().map(Into::into).collect();
    annotate_core::catalog::folders(&documents)
        .into_iter()
        .map(Into::into)
        .collect()
}

/// `documents` sorted by `key` (Swift: `catalogSort(...)`); `last_opened` maps a path to the
/// time of its last opening in ms.
#[uniffi::export]
#[must_use]
pub fn catalog_sort(
    documents: Vec<CatalogDocument>,
    key: SortKey,
    ascending: bool,
    last_opened: HashMap<String, u64>,
) -> Vec<CatalogDocument> {
    let mut documents: Vec<annotate_core::CatalogDocument> =
        documents.into_iter().map(Into::into).collect();
    annotate_core::catalog::sort(&mut documents, key.into(), ascending, &last_opened);
    documents.into_iter().map(Into::into).collect()
}

/// Error of the shelf, mirrors `annotate_core::ShelfError`.
///
/// Not flat, unlike [`AnnotateError`]: the app names the library of [`ShelfError::Nested`]
/// in its message, so the name has to arrive as a field.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum ShelfError {
    /// Written by a newer version of the app.
    NewerFormat,
    /// The folder or identifier is already a library.
    AlreadyKnown,
    /// Nested with the library `name`.
    Nested { name: String },
    /// No library has this identifier.
    UnknownLibrary,
    /// Reading or writing a file failed.
    Io { detail: String },
}

impl From<annotate_core::ShelfError> for ShelfError {
    fn from(err: annotate_core::ShelfError) -> Self {
        use annotate_core::ShelfError as E;
        match err {
            E::NewerFormat => Self::NewerFormat,
            E::AlreadyKnown => Self::AlreadyKnown,
            E::Nested { name } => Self::Nested { name },
            E::UnknownLibrary => Self::UnknownLibrary,
            E::Io(detail) => Self::Io { detail },
        }
    }
}

impl From<ShelfError> for annotate_core::ShelfError {
    fn from(err: ShelfError) -> Self {
        match err {
            ShelfError::NewerFormat => Self::NewerFormat,
            ShelfError::AlreadyKnown => Self::AlreadyKnown,
            ShelfError::Nested { name } => Self::Nested { name },
            ShelfError::UnknownLibrary => Self::UnknownLibrary,
            ShelfError::Io { detail } => Self::Io(detail),
        }
    }
}

impl std::fmt::Display for ShelfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        annotate_core::ShelfError::from(self.clone()).fmt(f)
    }
}

impl std::error::Error for ShelfError {}

/// A library the app knows, mirrors `annotate_core::LibraryRecord`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryRecord {
    pub id: String,
    pub name: String,
    /// Path of the folder when it was last resolved.
    pub path: String,
    pub bookmark: Vec<u8>,
}

impl From<annotate_core::LibraryRecord> for LibraryRecord {
    fn from(record: annotate_core::LibraryRecord) -> Self {
        Self {
            id: record.id,
            name: record.name,
            path: record.path,
            bookmark: record.bookmark,
        }
    }
}

/// A favorite, mirrors `annotate_core::Favorite`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Favorite {
    pub library: String,
    pub path: String,
}

impl From<annotate_core::Favorite> for Favorite {
    fn from(favorite: annotate_core::Favorite) -> Self {
        Self {
            library: favorite.library,
            path: favorite.path,
        }
    }
}

/// What a "Recent" entry points at, mirrors `annotate_core::RecentTarget`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RecentTarget {
    /// A document of a library, by its path inside it.
    Library { library: String, path: String },
    /// A file opened on its own, by its bookmark.
    Single { name: String, bookmark: Vec<u8> },
}

impl From<annotate_core::RecentTarget> for RecentTarget {
    fn from(target: annotate_core::RecentTarget) -> Self {
        match target {
            annotate_core::RecentTarget::Library { library, path } => {
                Self::Library { library, path }
            }
            annotate_core::RecentTarget::Single { name, bookmark } => {
                Self::Single { name, bookmark }
            }
        }
    }
}

impl From<RecentTarget> for annotate_core::RecentTarget {
    fn from(target: RecentTarget) -> Self {
        match target {
            RecentTarget::Library { library, path } => Self::Library { library, path },
            RecentTarget::Single { name, bookmark } => Self::Single { name, bookmark },
        }
    }
}

/// One entry of "Recent", mirrors `annotate_core::Recent`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Recent {
    pub target: RecentTarget,
    pub size: u64,
    pub modified_ms: u64,
    pub opened_ms: u64,
}

impl From<annotate_core::Recent> for Recent {
    fn from(recent: annotate_core::Recent) -> Self {
        Self {
            target: recent.target.into(),
            size: recent.size,
            modified_ms: recent.modified_ms,
            opened_ms: recent.opened_ms,
        }
    }
}

impl From<Recent> for annotate_core::Recent {
    fn from(recent: Recent) -> Self {
        Self {
            target: recent.target.into(),
            size: recent.size,
            modified_ms: recent.modified_ms,
            opened_ms: recent.opened_ms,
        }
    }
}

/// Libraries, favorites and "Recent" of this device, wraps `annotate_core::Shelf`.
#[derive(uniffi::Object)]
pub struct AnnotateShelf {
    inner: annotate_core::Shelf,
}

#[uniffi::export]
impl AnnotateShelf {
    /// Reads the shelf from the data folder of the app.
    #[uniffi::constructor]
    pub fn open(data_folder: String) -> Result<Arc<Self>, ShelfError> {
        Ok(Arc::new(Self {
            inner: annotate_core::Shelf::open(Path::new(&data_folder))?,
        }))
    }

    pub fn libraries(&self) -> Result<Vec<LibraryRecord>, ShelfError> {
        Ok(self
            .inner
            .libraries()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn add_library(
        &self,
        id: String,
        name: String,
        path: String,
        bookmark: Vec<u8>,
    ) -> Result<(), ShelfError> {
        Ok(self.inner.add_library(&id, &name, &path, bookmark)?)
    }

    pub fn update_library(
        &self,
        id: String,
        path: String,
        bookmark: Vec<u8>,
    ) -> Result<(), ShelfError> {
        Ok(self.inner.update_library(&id, &path, bookmark)?)
    }

    pub fn remove_library(&self, id: String) -> Result<(), ShelfError> {
        Ok(self.inner.remove_library(&id)?)
    }

    pub fn set_favorite(
        &self,
        library: String,
        path: String,
        favorite: bool,
    ) -> Result<(), ShelfError> {
        Ok(self.inner.set_favorite(&library, &path, favorite)?)
    }

    pub fn favorites(&self) -> Result<Vec<Favorite>, ShelfError> {
        Ok(self
            .inner
            .favorites()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn note_opened(&self, recent: Recent) -> Result<(), ShelfError> {
        Ok(self.inner.note_opened(recent.into())?)
    }

    pub fn recent(&self) -> Result<Vec<Recent>, ShelfError> {
        Ok(self.inner.recent()?.into_iter().map(Into::into).collect())
    }

    pub fn last_opened(&self, library: String) -> Result<HashMap<String, u64>, ShelfError> {
        Ok(self.inner.last_opened(&library)?)
    }
}

// Markups on text (`annotate_core::markups`).

/// Error of the markups, mirrors `annotate_core::MarkupError`.
///
/// Flat: in Swift every case carries `message`, the text of the core error.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
#[uniffi(flat_error)]
pub enum MarkupError {
    /// A file of the library is not on the device yet; its download has been asked for.
    NotDownloaded { detail: String },
    /// The file cannot get markups yet: a copy not taken over or an ambiguous file.
    NotMarkable { detail: String },
    /// No markup outside the trash has this id.
    UnknownMarkup { detail: String },
    /// The selection holds no drawn character.
    EmptySelection { detail: String },
    /// The library is open read-only: `library.json` names a newer format version (#158).
    /// Nothing was written; the markups can be changed after an update of the app.
    ReadOnly { detail: String },
    /// The library has no `library.json` on this device yet (not arrived or lost, #193):
    /// its settings, such as the meanings of the colors, wait for the id.
    NoLibraryId { detail: String },
    /// The library folder is not reachable (unmounted volume, folder moved away, #238):
    /// nothing was written, the device id stayed.
    Unreachable { detail: String },
    /// Playing back a backup found `library.json` missing or changed since opening (#255):
    /// open the library again and try once more.
    LibraryChanged { detail: String },
    /// The PDF is signed: never written into the original, into a copy only with
    /// `allow_signed` (#47, #48).
    Signed { detail: String },
    /// Another device is the embedding device of the library: nothing was written (#48).
    NotEmbedDevice { detail: String },
    /// The file changed since it was opened: nothing was written; open it again (#47).
    FileChanged { detail: String },
    /// Any other failure (store, engine, device id, format).
    Failed { detail: String },
}

impl From<annotate_core::MarkupError> for MarkupError {
    fn from(err: annotate_core::MarkupError) -> Self {
        let detail = err.to_string();
        if err.is_not_downloaded() {
            return Self::NotDownloaded { detail };
        }
        if err.is_empty_selection() {
            return Self::EmptySelection { detail };
        }
        if err.is_read_only() {
            return Self::ReadOnly { detail };
        }
        if err.is_unreachable() {
            return Self::Unreachable { detail };
        }
        if err.is_library_changed() {
            return Self::LibraryChanged { detail };
        }
        match err {
            annotate_core::MarkupError::NotMarkable => Self::NotMarkable { detail },
            annotate_core::MarkupError::UnknownMarkup => Self::UnknownMarkup { detail },
            annotate_core::MarkupError::NoLibraryId => Self::NoLibraryId { detail },
            annotate_core::MarkupError::Signed => Self::Signed { detail },
            annotate_core::MarkupError::NotEmbedDevice => Self::NotEmbedDevice { detail },
            annotate_core::MarkupError::FileChanged => Self::FileChanged { detail },
            _ => Self::Failed { detail },
        }
    }
}

impl std::fmt::Display for MarkupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDownloaded { detail }
            | Self::NotMarkable { detail }
            | Self::UnknownMarkup { detail }
            | Self::EmptySelection { detail }
            | Self::ReadOnly { detail }
            | Self::NoLibraryId { detail }
            | Self::Unreachable { detail }
            | Self::LibraryChanged { detail }
            | Self::Signed { detail }
            | Self::NotEmbedDevice { detail }
            | Self::FileChanged { detail }
            | Self::Failed { detail } => f.write_str(detail),
        }
    }
}

impl std::error::Error for MarkupError {}

fn invalid_id(id: &str) -> MarkupError {
    MarkupError::UnknownMarkup {
        detail: format!("{id:?} is no markup id"),
    }
}

fn markup_id(id: &str) -> Result<annotate_core::ObjectId, MarkupError> {
    id.parse().map_err(|_| invalid_id(id))
}

/// Kind of a markup, mirrors `annotate_model::StyleKind` for markups on text, notes,
/// text boxes and shapes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MarkupKind {
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    Note,
    Textbox,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Ink,
    /// A kind of a newer version or of another tool, kept as written.
    Other {
        name: String,
    },
}

impl From<annotate_core::StyleKind> for MarkupKind {
    fn from(kind: annotate_core::StyleKind) -> Self {
        use annotate_core::StyleKind as K;
        match kind {
            K::Highlight => Self::Highlight,
            K::Underline => Self::Underline,
            K::Strikeout => Self::Strikeout,
            K::Squiggly => Self::Squiggly,
            K::Note => Self::Note,
            K::Textbox => Self::Textbox,
            K::Rect => Self::Rect,
            K::Ellipse => Self::Ellipse,
            K::Line => Self::Line,
            K::Arrow => Self::Arrow,
            K::Ink => Self::Ink,
            other => Self::Other {
                name: other.as_str().to_owned(),
            },
        }
    }
}

impl From<MarkupKind> for annotate_core::StyleKind {
    fn from(kind: MarkupKind) -> Self {
        match kind {
            MarkupKind::Highlight => Self::Highlight,
            MarkupKind::Underline => Self::Underline,
            MarkupKind::Strikeout => Self::Strikeout,
            MarkupKind::Squiggly => Self::Squiggly,
            MarkupKind::Note => Self::Note,
            MarkupKind::Textbox => Self::Textbox,
            MarkupKind::Rect => Self::Rect,
            MarkupKind::Ellipse => Self::Ellipse,
            MarkupKind::Line => Self::Line,
            MarkupKind::Arrow => Self::Arrow,
            MarkupKind::Ink => Self::Ink,
            MarkupKind::Other { name } => Self::parse(&name),
        }
    }
}

/// A color of the library and its meaning, mirrors `annotate_model::ColorMeaning`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ColorMeaning {
    /// `#RRGGBB`.
    pub color: String,
    pub meaning: Option<String>,
}

impl From<annotate_core::ColorMeaning> for ColorMeaning {
    fn from(color: annotate_core::ColorMeaning) -> Self {
        Self {
            color: color.color,
            meaning: color.meaning,
        }
    }
}

impl From<ColorMeaning> for annotate_core::ColorMeaning {
    fn from(color: ColorMeaning) -> Self {
        Self {
            color: color.color,
            meaning: color.meaning,
            extra: Default::default(),
        }
    }
}

/// A quadrilateral in points of the displayed page: corners top left, top right, bottom
/// left and bottom right as the page shows them.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct MarkupQuad {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub x3: f32,
    pub y3: f32,
    pub x4: f32,
    pub y4: f32,
}

impl From<[f32; 8]> for MarkupQuad {
    fn from([x1, y1, x2, y2, x3, y3, x4, y4]: [f32; 8]) -> Self {
        Self {
            x1,
            y1,
            x2,
            y2,
            x3,
            y3,
            x4,
            y4,
        }
    }
}

/// Place of a note, text box or shape in points of the displayed page, mirrors
/// `annotate_core::ShapeGeometry`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum MarkupGeometry {
    Point {
        x: f32,
        y: f32,
    },
    Rect {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    },
    /// From the start to the end (the head of an arrow).
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
}

impl From<annotate_core::ShapeGeometry> for MarkupGeometry {
    fn from(geometry: annotate_core::ShapeGeometry) -> Self {
        use annotate_core::ShapeGeometry as G;
        match geometry {
            G::Point { x, y } => Self::Point { x, y },
            G::Rect {
                left,
                top,
                right,
                bottom,
            } => Self::Rect {
                left,
                top,
                right,
                bottom,
            },
            G::Line { x1, y1, x2, y2 } => Self::Line { x1, y1, x2, y2 },
        }
    }
}

impl From<MarkupGeometry> for annotate_core::ShapeGeometry {
    fn from(geometry: MarkupGeometry) -> Self {
        match geometry {
            MarkupGeometry::Point { x, y } => Self::Point { x, y },
            MarkupGeometry::Rect {
                left,
                top,
                right,
                bottom,
            } => Self::Rect {
                left,
                top,
                right,
                bottom,
            },
            MarkupGeometry::Line { x1, y1, x2, y2 } => Self::Line { x1, y1, x2, y2 },
        }
    }
}

/// Kind of pencil of an ink annotation, mirrors `annotate_model::InkTool`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MarkupInkTool {
    Pen,
    Marker,
    Fountain,
    /// A pencil of a newer version, kept as written.
    Other {
        name: String,
    },
}

impl From<annotate_core::InkTool> for MarkupInkTool {
    fn from(tool: annotate_core::InkTool) -> Self {
        use annotate_core::InkTool as T;
        match tool {
            T::Pen => Self::Pen,
            T::Marker => Self::Marker,
            T::Fountain => Self::Fountain,
            T::Other(name) => Self::Other { name },
        }
    }
}

impl From<MarkupInkTool> for annotate_core::InkTool {
    fn from(tool: MarkupInkTool) -> Self {
        match tool {
            MarkupInkTool::Pen => Self::Pen,
            MarkupInkTool::Marker => Self::Marker,
            MarkupInkTool::Fountain => Self::Fountain,
            MarkupInkTool::Other { name } => Self::parse(&name),
        }
    }
}

/// One point of a stroke in points of the displayed page, mirrors
/// `annotate_core::InkPoint`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct MarkupInkPoint {
    pub x: f32,
    pub y: f32,
    /// Share of the width of the stroke at this point, from 0 to 1.
    pub pressure: f32,
    /// Milliseconds since the start of the first stroke.
    pub time_ms: f64,
    /// From 0 to 2π, from the x axis towards the y axis of the displayed page.
    pub azimuth: f32,
    /// From 0 (flat) to π/2 (upright).
    pub altitude: f32,
}

impl From<annotate_core::InkPoint> for MarkupInkPoint {
    fn from(point: annotate_core::InkPoint) -> Self {
        let annotate_core::InkPoint {
            x,
            y,
            pressure,
            time_ms,
            azimuth,
            altitude,
        } = point;
        Self {
            x,
            y,
            pressure,
            time_ms,
            azimuth,
            altitude,
        }
    }
}

impl From<MarkupInkPoint> for annotate_core::InkPoint {
    fn from(point: MarkupInkPoint) -> Self {
        let MarkupInkPoint {
            x,
            y,
            pressure,
            time_ms,
            azimuth,
            altitude,
        } = point;
        Self {
            x,
            y,
            pressure,
            time_ms,
            azimuth,
            altitude,
        }
    }
}

/// One stroke in points of the displayed page with its largest visible width and height,
/// mirrors `annotate_core::InkStroke`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MarkupInkStroke {
    pub points: Vec<MarkupInkPoint>,
    pub width: f32,
    pub height: f32,
}

impl From<annotate_core::InkStroke> for MarkupInkStroke {
    fn from(stroke: annotate_core::InkStroke) -> Self {
        Self {
            points: stroke.points.into_iter().map(Into::into).collect(),
            width: stroke.width,
            height: stroke.height,
        }
    }
}

impl From<MarkupInkStroke> for annotate_core::InkStroke {
    fn from(stroke: MarkupInkStroke) -> Self {
        Self {
            points: stroke.points.into_iter().map(Into::into).collect(),
            width: stroke.width,
            height: stroke.height,
        }
    }
}

/// Another version of a note, mirrors `annotate_core::OtherNote`; `version` is handed back
/// to drop it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OtherNote {
    pub version: String,
    pub text: Option<String>,
}

/// One markup on text, note, text box or shape, mirrors `annotate_core::Markup`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Markup {
    /// Id of the annotation as `urn:uuid:`.
    pub id: String,
    pub kind: MarkupKind,
    /// `#RRGGBB`.
    pub color: String,
    pub opacity: f64,
    /// Page index from 0.
    pub page: u32,
    pub quads: Vec<MarkupQuad>,
    /// Characters of the page text, end exclusive.
    pub char_start: u32,
    pub char_end: u32,
    pub quote: String,
    /// Note in Markdown; the plain text of a text box.
    pub note: Option<String>,
    pub other_notes: Vec<OtherNote>,
    /// Time of the last change, else of creation, `yyyy-mm-ddThh:mm:ssZ`.
    pub time: String,
    pub author: Option<String>,
    /// Whether this device created it; not one taken over from the PDF (#242).
    pub own: bool,
    /// Whether it was taken over from the PDF; the width of its ink is the width of the
    /// line in the PDF.
    pub from_pdf: bool,
    /// Place of a note, text box or shape; `None` for a markup on text.
    pub geometry: Option<MarkupGeometry>,
    /// Line width of a shape in PDF points.
    pub line_width: Option<f64>,
    /// Font size of a text box in PDF points.
    pub font_size: Option<f64>,
    /// Strokes of an ink annotation; `None` for any other markup.
    pub ink: Option<Vec<MarkupInkStroke>>,
    /// Kind of pencil of an ink annotation.
    pub ink_tool: Option<MarkupInkTool>,
    /// Tags, ordered by the time each was first added.
    pub tags: Vec<String>,
}

impl From<annotate_core::Markup> for Markup {
    fn from(markup: annotate_core::Markup) -> Self {
        Self {
            id: markup.id.to_string(),
            kind: markup.kind.into(),
            color: markup.color,
            opacity: markup.opacity,
            page: markup.page,
            quads: markup.quads.into_iter().map(Into::into).collect(),
            char_start: markup.chars[0],
            char_end: markup.chars[1],
            quote: markup.quote,
            note: markup.note,
            other_notes: markup
                .other_notes
                .iter()
                .map(|other| OtherNote {
                    version: other.key(),
                    text: other.text.clone(),
                })
                .collect(),
            time: markup.time,
            author: markup.author,
            own: markup.own,
            from_pdf: markup.from_pdf,
            geometry: markup.geometry.map(Into::into),
            line_width: markup.line_width,
            font_size: markup.font_size,
            ink: markup
                .ink
                .map(|strokes| strokes.into_iter().map(Into::into).collect()),
            ink_tool: markup.tool.map(Into::into),
            tags: markup.tags,
        }
    }
}

/// A bookmark of a whole page, mirrors `annotate_core::Bookmark`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DocumentBookmark {
    /// Id of the annotation as `urn:uuid:`.
    pub id: String,
    /// Page index from 0.
    pub page: u32,
    /// The name; empty if the annotation has none (the shell shows the page then).
    pub name: String,
    /// Time of creation, `yyyy-mm-ddThh:mm:ssZ`.
    pub created: String,
    /// Time of the last change, else of creation.
    pub time: String,
    pub author: Option<String>,
    /// Whether this device created it.
    pub own: bool,
    pub tags: Vec<String>,
}

impl From<annotate_core::Bookmark> for DocumentBookmark {
    fn from(bookmark: annotate_core::Bookmark) -> Self {
        Self {
            id: bookmark.id.to_string(),
            page: bookmark.page,
            name: bookmark.name,
            created: bookmark.created,
            time: bookmark.time,
            author: bookmark.author,
            own: bookmark.own,
            tags: bookmark.tags,
        }
    }
}

/// A bookmark just set, mirrors `annotate_core::CreatedBookmark`.
#[derive(Clone, uniffi::Record)]
pub struct CreatedBookmark {
    pub bookmark: DocumentBookmark,
    /// The device id changed while writing: exclude `device.json` from backups again.
    pub device_changed: bool,
    /// What removes it again.
    pub undo: Option<Arc<AnnotateUndoStep>>,
}

impl From<annotate_core::CreatedBookmark> for CreatedBookmark {
    fn from(created: annotate_core::CreatedBookmark) -> Self {
        Self {
            bookmark: created.bookmark.into(),
            device_changed: created.written.device_changed,
            undo: undo_step(created.written.undo),
        }
    }
}

/// Kind of an annotation as the list groups it, mirrors `annotate_core::KindGroup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MarkupListKind {
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    Note,
    Textbox,
    /// Rectangle, ellipse, line, arrow, polygon and cloud.
    Shape,
    Ink,
    Bookmark,
    /// Stamps, images, links and kinds of a newer version.
    Other,
}

impl From<annotate_core::KindGroup> for MarkupListKind {
    fn from(group: annotate_core::KindGroup) -> Self {
        use annotate_core::KindGroup as G;
        match group {
            G::Highlight => Self::Highlight,
            G::Underline => Self::Underline,
            G::Strikeout => Self::Strikeout,
            G::Squiggly => Self::Squiggly,
            G::Note => Self::Note,
            G::Textbox => Self::Textbox,
            G::Shape => Self::Shape,
            G::Ink => Self::Ink,
            G::Bookmark => Self::Bookmark,
            G::Other => Self::Other,
        }
    }
}

impl From<MarkupListKind> for annotate_core::KindGroup {
    fn from(kind: MarkupListKind) -> Self {
        match kind {
            MarkupListKind::Highlight => Self::Highlight,
            MarkupListKind::Underline => Self::Underline,
            MarkupListKind::Strikeout => Self::Strikeout,
            MarkupListKind::Squiggly => Self::Squiggly,
            MarkupListKind::Note => Self::Note,
            MarkupListKind::Textbox => Self::Textbox,
            MarkupListKind::Shape => Self::Shape,
            MarkupListKind::Ink => Self::Ink,
            MarkupListKind::Bookmark => Self::Bookmark,
            MarkupListKind::Other => Self::Other,
        }
    }
}

/// The group of a markup of `kind` in the list.
#[uniffi::export]
pub fn markup_list_kind(kind: MarkupKind) -> MarkupListKind {
    annotate_core::KindGroup::of(&kind.into()).into()
}

/// Author of an annotation as the list names it, mirrors `annotate_core::AuthorKey`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MarkupListAuthor {
    /// Created on this device.
    Own,
    /// Created on another device with this author name.
    Named { name: String },
    /// Created on another device without an author name.
    Unnamed,
}

impl From<annotate_core::AuthorKey> for MarkupListAuthor {
    fn from(author: annotate_core::AuthorKey) -> Self {
        use annotate_core::AuthorKey as A;
        match author {
            A::Own => Self::Own,
            A::Named(name) => Self::Named { name },
            A::Unnamed => Self::Unnamed,
        }
    }
}

impl From<MarkupListAuthor> for annotate_core::AuthorKey {
    fn from(author: MarkupListAuthor) -> Self {
        match author {
            MarkupListAuthor::Own => Self::Own,
            MarkupListAuthor::Named { name } => Self::Named(name),
            MarkupListAuthor::Unnamed => Self::Unnamed,
        }
    }
}

/// The author of an annotation: own if this device created it, else its name.
#[uniffi::export]
pub fn markup_list_author(own: bool, name: Option<String>) -> MarkupListAuthor {
    annotate_core::AuthorKey::of(own, name.as_deref()).into()
}

/// One annotation in the list, mirrors `annotate_core::ListItem`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkupListItem {
    /// Id of the annotation as `urn:uuid:`.
    pub id: String,
    pub kind: MarkupListKind,
    /// `#RRGGBB`; `None` for a bookmark.
    pub color: Option<String>,
    pub tags: Vec<String>,
    pub author: MarkupListAuthor,
}

/// The chosen values of every filter, mirrors `annotate_core::ListFilter`; an empty list
/// does not narrow.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct MarkupListFilter {
    pub kinds: Vec<MarkupListKind>,
    /// `#RRGGBB` in any case.
    pub colors: Vec<String>,
    pub tags: Vec<String>,
    pub authors: Vec<MarkupListAuthor>,
}

/// A kind and the number of annotations of it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkupKindCount {
    pub kind: MarkupListKind,
    pub count: u32,
}

/// A color or tag and the number of annotations with it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkupValueCount {
    pub value: String,
    pub count: u32,
}

/// An author and the number of annotations by it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkupAuthorCount {
    pub author: MarkupListAuthor,
    pub count: u32,
}

/// What `filter_markup_list` found, mirrors `annotate_core::ListResult`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkupListResult {
    /// Ids of the visible annotations, in the order handed in.
    pub visible: Vec<String>,
    /// The values of every filter that occur, counted over all annotations.
    pub kinds: Vec<MarkupKindCount>,
    /// Colors in upper case, those of the palette first in its order.
    pub colors: Vec<MarkupValueCount>,
    pub tags: Vec<MarkupValueCount>,
    pub authors: Vec<MarkupAuthorCount>,
}

/// Filters `items` by `filter` (values of one filter with „or“, filters with „and“) and
/// counts the values of every filter over all; `palette` orders the colors.
///
/// # Errors
///
/// [`MarkupError::Invalid`] if an id is no `urn:uuid:`.
#[uniffi::export]
pub fn filter_markup_list(
    items: Vec<MarkupListItem>,
    filter: MarkupListFilter,
    palette: Vec<String>,
) -> Result<MarkupListResult, MarkupError> {
    let items = items
        .into_iter()
        .map(|item| {
            Ok(annotate_core::ListItem {
                id: markup_id(&item.id)?,
                group: item.kind.into(),
                color: item.color,
                tags: item.tags,
                author: item.author.into(),
            })
        })
        .collect::<Result<Vec<_>, MarkupError>>()?;
    let filter = annotate_core::ListFilter {
        groups: filter.kinds.into_iter().map(Into::into).collect(),
        colors: filter.colors,
        tags: filter.tags,
        authors: filter.authors.into_iter().map(Into::into).collect(),
    };
    let result = annotate_core::filter_list(&items, &filter, &palette);
    let values = |facets: Vec<annotate_core::Facet<String>>| {
        facets
            .into_iter()
            .map(|facet| MarkupValueCount {
                value: facet.value,
                count: facet.count,
            })
            .collect()
    };
    Ok(MarkupListResult {
        visible: result.visible.iter().map(ToString::to_string).collect(),
        kinds: result
            .facets
            .groups
            .into_iter()
            .map(|facet| MarkupKindCount {
                kind: facet.value.into(),
                count: facet.count,
            })
            .collect(),
        colors: values(result.facets.colors),
        tags: values(result.facets.tags),
        authors: result
            .facets
            .authors
            .into_iter()
            .map(|facet| MarkupAuthorCount {
                author: facet.value.into(),
                count: facet.count,
            })
            .collect(),
    })
}

/// `input` as a tag: without white space at the edges and leading `#`, in the spelling of
/// a tag in `known` that differs only in case; `None` if nothing is left.
#[uniffi::export]
pub fn normalize_tag(input: String, known: Vec<String>) -> Option<String> {
    annotate_core::normalize_tag(&input, &known)
}

/// What takes one change back, wraps `annotate_core::UndoStep`; the shell keeps it in its
/// history and hands it to `AnnotateLibraryMarkups::apply_undo`.
#[derive(uniffi::Object)]
pub struct AnnotateUndoStep {
    inner: annotate_core::UndoStep,
}

fn undo_step(step: Option<annotate_core::UndoStep>) -> Option<Arc<AnnotateUndoStep>> {
    step.map(|inner| Arc::new(AnnotateUndoStep { inner }))
}

/// A markup just created, mirrors `annotate_core::Created`.
#[derive(Clone, uniffi::Record)]
pub struct CreatedMarkup {
    pub markup: Markup,
    /// The device id changed while writing: exclude `device.json` from backups again.
    pub device_changed: bool,
    /// What deletes it again.
    pub undo: Option<Arc<AnnotateUndoStep>>,
}

impl From<annotate_core::Created> for CreatedMarkup {
    fn from(created: annotate_core::Created) -> Self {
        Self {
            markup: created.markup.into(),
            device_changed: created.written.device_changed,
            undo: undo_step(created.written.undo),
        }
    }
}

/// What a change did besides writing, mirrors `annotate_core::Written`.
#[derive(Clone, uniffi::Record)]
pub struct MarkupWritten {
    /// The device id changed while writing: exclude `device.json` from backups again.
    pub device_changed: bool,
    /// What takes the change back; `None` if it wrote nothing.
    pub undo: Option<Arc<AnnotateUndoStep>>,
}

impl From<annotate_core::Written> for MarkupWritten {
    fn from(written: annotate_core::Written) -> Self {
        Self {
            device_changed: written.device_changed,
            undo: undo_step(written.undo),
        }
    }
}

/// What applying an undo step did, mirrors `annotate_core::Applied`.
#[derive(Clone, uniffi::Record)]
pub struct UndoApplied {
    /// The device id changed while writing.
    pub device_changed: bool,
    /// What takes the step back again (redo); `None` if it was outdated.
    pub redo: Option<Arc<AnnotateUndoStep>>,
    /// The annotation changed since or is deleted: nothing was written.
    pub outdated: bool,
    /// Outdated only by fields this device wrote last (another window, or a text box that
    /// grew with its text where undo cannot keep the growth apart); false if another device
    /// changed it.
    pub changed_here: bool,
}

/// Which document an open file is, mirrors `annotate_core::DocumentStatus`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DocumentStatus {
    Document {
        id: String,
    },
    /// No document yet; it becomes one with its first markup.
    Unknown,
    /// A copy whose original still lies at its path.
    Copy {
        original: String,
    },
    /// May be one of several documents.
    Ambiguous {
        candidates: Vec<String>,
    },
}

impl From<annotate_core::DocumentStatus> for DocumentStatus {
    fn from(status: annotate_core::DocumentStatus) -> Self {
        use annotate_core::DocumentStatus as S;
        match status {
            S::Document(id) => Self::Document { id: id.to_string() },
            S::Unknown => Self::Unknown,
            S::Copy { original } => Self::Copy {
                original: original.to_string(),
            },
            S::Ambiguous { candidates } => Self::Ambiguous {
                candidates: candidates.iter().map(ToString::to_string).collect(),
            },
        }
    }
}

/// A document an ambiguous file may be, mirrors `annotate_core::Candidate` (#164).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DocumentCandidate {
    /// The id that counts, as `urn:uuid:`.
    pub id: String,
    /// Its path in the library.
    pub path: String,
    /// Pages of its version as stored.
    pub pages: Option<u32>,
    /// Its annotations outside the trash.
    pub annotations: u32,
    /// A file of it still lies at its path: choosing it makes this file a copy.
    pub present: bool,
}

impl From<annotate_core::Candidate> for DocumentCandidate {
    fn from(candidate: annotate_core::Candidate) -> Self {
        Self {
            id: candidate.doc.to_string(),
            path: candidate.path,
            pages: candidate.pages,
            annotations: candidate.annotations,
            present: candidate.present,
        }
    }
}

/// The id of this device and the clock of the markups, wraps `annotate_core::Annotator`.
/// One for the app.
#[derive(uniffi::Object)]
pub struct AnnotateAnnotator {
    inner: annotate_core::Annotator,
}

#[uniffi::export]
impl AnnotateAnnotator {
    /// Reads the id of this device from `device.json` in `data_folder` (full path), or
    /// gives it a new one.
    #[uniffi::constructor]
    pub fn new(data_folder: String) -> Result<Arc<Self>, MarkupError> {
        Ok(Arc::new(Self {
            inner: annotate_core::Annotator::open(Path::new(&data_folder))?,
        }))
    }

    /// Full path of `device.json`, to exclude from backups.
    pub fn device_file(&self) -> String {
        self.inner.device_file().to_string_lossy().into_owned()
    }

    /// Full path of the error log `errors.jsonl` (#36); it exists once something is in it.
    pub fn error_log(&self) -> String {
        self.inner.error_log().to_string_lossy().into_owned()
    }

    /// The current id of this device. It changes when a store finds lines in its own log
    /// it did not write (also while opening or reading); then `device.json` is a new file
    /// to exclude from backups again.
    pub fn device_id(&self) -> String {
        self.inner.device().to_string()
    }

    /// Opens like [`Self::open_library`] a folder only this device writes in, such as the
    /// store of single files: a missing `library.json` is created again at once (#193).
    pub fn open_library_alone(
        &self,
        files: Arc<dyn LibraryFiles>,
        cache_dir: String,
        create: bool,
        colors: Vec<ColorMeaning>,
    ) -> Result<Option<Arc<AnnotateLibraryMarkups>>, MarkupError> {
        let colors: Vec<annotate_core::ColorMeaning> = colors.into_iter().map(Into::into).collect();
        Ok(self
            .inner
            .open_library_alone(
                Arc::new(ForeignFiles { files }),
                Path::new(&cache_dir),
                create,
                &colors,
            )?
            .map(|inner| Arc::new(AnnotateLibraryMarkups { inner })))
    }

    /// Opens the markups of the library behind `files`, the local state in `cache_dir`
    /// (full path, one folder per library). Without companion data `None` unless `create`;
    /// with `create` the device that creates the companion folder writes `colors`. While
    /// devices have written in the companion folder, a missing `library.json` is waited
    /// for, not created (#193).
    pub fn open_library(
        &self,
        files: Arc<dyn LibraryFiles>,
        cache_dir: String,
        create: bool,
        colors: Vec<ColorMeaning>,
    ) -> Result<Option<Arc<AnnotateLibraryMarkups>>, MarkupError> {
        let colors: Vec<annotate_core::ColorMeaning> = colors.into_iter().map(Into::into).collect();
        Ok(self
            .inner
            .open_library(
                Arc::new(ForeignFiles { files }),
                Path::new(&cache_dir),
                create,
                &colors,
            )?
            .map(|inner| Arc::new(AnnotateLibraryMarkups { inner })))
    }
}

/// An open file as the markups know it, wraps `annotate_core::DocumentHandle`.
#[derive(uniffi::Object)]
pub struct AnnotateDocumentHandle {
    inner: annotate_core::DocumentHandle,
}

#[uniffi::export]
impl AnnotateDocumentHandle {
    /// Which document the file is; after the first markup or taking over a copy a document.
    pub fn status(&self) -> DocumentStatus {
        self.inner.status().into()
    }

    /// SHA-256 of the file as recognized.
    pub fn sha256(&self) -> String {
        self.inner.facts().sha256.clone()
    }

    /// Whether the file was recognized as a new version of its document (#37).
    pub fn is_new_version(&self) -> bool {
        self.inner.is_new_version()
    }
}

/// Why a markup is orphaned, mirrors `annotate_core::OrphanReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OrphanReason {
    /// Its text is not in this version of the file.
    NotFound,
    /// A markup without text on a page this version does not have.
    PageMissing,
}

impl From<annotate_core::OrphanReason> for OrphanReason {
    fn from(reason: annotate_core::OrphanReason) -> Self {
        match reason {
            annotate_core::OrphanReason::NotFound => Self::NotFound,
            annotate_core::OrphanReason::PageMissing => Self::PageMissing,
        }
    }
}

/// A similar place for an orphaned markup, mirrors `annotate_core::Suggestion`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct OrphanSuggestion {
    /// Page index from 0.
    pub page: u32,
    /// Characters of the page text, end exclusive.
    pub char_start: u32,
    pub char_end: u32,
    pub quads: Vec<MarkupQuad>,
    /// The text there.
    pub text: String,
    /// From 0.8 to 1.
    pub similarity: f64,
}

/// A markup without a place in this version of the file, mirrors `annotate_core::Orphan`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Orphan {
    /// Id of the annotation as `urn:uuid:`.
    pub id: String,
    pub kind: MarkupKind,
    /// `#RRGGBB`.
    pub color: String,
    /// The marked text; `None` for a markup without text.
    pub quote: Option<String>,
    /// Page index from 0 where it lay before.
    pub page: u32,
    /// Whether it has a note.
    pub note: bool,
    pub reason: OrphanReason,
    pub suggestion: Option<OrphanSuggestion>,
}

impl From<annotate_core::Orphan> for Orphan {
    fn from(orphan: annotate_core::Orphan) -> Self {
        Self {
            id: orphan.id.to_string(),
            kind: orphan.kind.into(),
            color: orphan.color,
            quote: orphan.quote,
            page: orphan.page,
            note: orphan.note,
            reason: orphan.reason.into(),
            suggestion: orphan.suggestion.map(|suggestion| OrphanSuggestion {
                page: suggestion.page,
                char_start: suggestion.chars[0],
                char_end: suggestion.chars[1],
                quads: suggestion.quads.into_iter().map(Into::into).collect(),
                text: suggestion.text,
                similarity: suggestion.similarity,
            }),
        }
    }
}

/// What anchoring again found, mirrors `annotate_core::Reanchoring`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Reanchoring {
    /// Live markups on text of the document.
    pub total: u32,
    /// Of them, those with a place in this version.
    pub found: u32,
    /// Of them, those anchored in this run.
    pub anchored: u32,
    pub orphans: Vec<Orphan>,
    /// The file was recognized as a new version.
    pub new_version: bool,
    /// Pages of the version before, if the document did not know this one yet.
    pub pages_before: Option<u32>,
    pub pages_now: u32,
    /// The device id changed while writing.
    pub device_changed: bool,
}

impl From<annotate_core::Reanchoring> for Reanchoring {
    fn from(result: annotate_core::Reanchoring) -> Self {
        Self {
            total: result.total,
            found: result.found,
            anchored: result.anchored,
            orphans: result.orphans.into_iter().map(Into::into).collect(),
            new_version: result.new_version,
            pages_before: result.pages_before,
            pages_now: result.pages_now,
            device_changed: result.written.device_changed,
        }
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// What an embedding would write, by kind (`annotate_core::EmbedSummary`, #48).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct EmbedSummary {
    /// Markups on text.
    pub markups: u32,
    /// Notes and text boxes.
    pub notes: u32,
    /// Shapes and ink.
    pub drawings: u32,
    /// Markups left out (taken over and unchanged, orphaned, kinds without an image).
    pub skipped: u32,
}

impl From<annotate_core::EmbedSummary> for EmbedSummary {
    fn from(summary: annotate_core::EmbedSummary) -> Self {
        Self {
            markups: count(summary.markups),
            notes: count(summary.notes),
            drawings: count(summary.drawings),
            skipped: count(summary.skipped),
        }
    }
}

/// What the file of a document allows for embedding (`annotate_core::EmbedCheck`, #48).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct EmbedCheck {
    /// Signed: never into the original, as a copy only once the user confirmed.
    pub signed: bool,
    /// Encrypted: no embedding at all.
    pub encrypted: bool,
    /// The original may be written, by this device as the embedding device.
    pub writable: bool,
    /// An embedding of this document can be taken back.
    pub undoable: bool,
}

impl From<annotate_core::EmbedCheck> for EmbedCheck {
    fn from(check: annotate_core::EmbedCheck) -> Self {
        Self {
            signed: check.signed,
            encrypted: check.encrypted,
            writable: check.writable,
            undoable: check.undoable,
        }
    }
}

/// What an embedding wrote (`annotate_core::Embedded`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Embedded {
    /// Annotations written.
    pub written: u32,
    /// Markups left out.
    pub skipped: u32,
    /// Annotations taken out of the PDF.
    pub removed: u32,
}

impl From<annotate_core::Embedded> for Embedded {
    fn from(embedded: annotate_core::Embedded) -> Self {
        Self {
            written: count(embedded.written),
            skipped: count(embedded.skipped),
            removed: count(embedded.removed),
        }
    }
}

/// What taking the last embedding back did (`annotate_core::Undone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UndoneEmbedding {
    /// The last update was cut off: the file is the version before it again.
    Cut,
    /// The file was changed after embedding: this many annotations of the app were taken
    /// out in one more update.
    Removed { count: u32 },
    /// Nothing of the app to take back.
    Nothing,
}

impl From<annotate_core::Undone> for UndoneEmbedding {
    fn from(undone: annotate_core::Undone) -> Self {
        match undone {
            annotate_core::Undone::Cut => Self::Cut,
            annotate_core::Undone::Removed(n) => Self::Removed { count: count(n) },
            annotate_core::Undone::Nothing => Self::Nothing,
        }
    }
}

/// What embedding when a document was closed did (`annotate_core::AutoEmbedded`, #49).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AutoEmbedOutcome {
    /// The library does not embed on close.
    Off,
    /// Another device embeds into the files of the library.
    Elsewhere,
    /// The file takes no embedding (signed, encrypted, read-only).
    Skipped,
    /// The file holds everything already.
    Nothing,
    /// The file was written anew, with this many annotations written or taken out.
    Written { count: u32 },
    /// Nothing written; the reason stands in the error log.
    Failed,
}

impl From<annotate_core::AutoEmbedded> for AutoEmbedOutcome {
    fn from(done: annotate_core::AutoEmbedded) -> Self {
        match done {
            annotate_core::AutoEmbedded::Off => Self::Off,
            annotate_core::AutoEmbedded::Elsewhere => Self::Elsewhere,
            annotate_core::AutoEmbedded::Skipped => Self::Skipped,
            annotate_core::AutoEmbedded::Nothing => Self::Nothing,
            annotate_core::AutoEmbedded::Written(n) => Self::Written { count: count(n) },
            annotate_core::AutoEmbedded::Failed => Self::Failed,
        }
    }
}

/// Which device embeds into the files of the library (`annotate_core::EmbedDevice`, #48).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EmbedDevice {
    /// Its id; `None` while the library has no settings yet.
    pub device: Option<String>,
    /// Whether it is this device.
    pub this_device: bool,
}

/// What taking over the annotations of a PDF did (`annotate_core::PdfImport`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PdfImport {
    /// Annotations taken over now.
    pub added: u32,
    /// Annotations taken over before and the app's own written into the file.
    pub known: u32,
    /// Annotations that stay part of the PDF.
    pub skipped: u32,
    /// Originals hidden from rendering: tiles rendered before still show them.
    pub hidden: u32,
    /// The device id changed while writing.
    pub device_changed: bool,
}

impl From<annotate_core::PdfImport> for PdfImport {
    fn from(import: annotate_core::PdfImport) -> Self {
        Self {
            added: import.added,
            known: import.known,
            skipped: import.skipped,
            hidden: import.hidden,
            device_changed: import.device_changed,
        }
    }
}

/// The markups of one library, wraps `annotate_core::LibraryMarkups`.
#[derive(uniffi::Object)]
pub struct AnnotateLibraryMarkups {
    inner: annotate_core::LibraryMarkups,
}

#[uniffi::export]
impl AnnotateLibraryMarkups {
    /// Which document the file at `path` (relative to the library) is; reads the file.
    pub fn identify(
        &self,
        session: Arc<AnnotateSession>,
        path: String,
    ) -> Result<Arc<AnnotateDocumentHandle>, MarkupError> {
        Ok(Arc::new(AnnotateDocumentHandle {
            inner: self.inner.identify(&session.inner, &path)?,
        }))
    }

    /// Which document the file `name` in the folder of `files` is, for a file outside
    /// every library; `self` is the store of single files (#164). Reads the file only.
    pub fn identify_single(
        &self,
        session: Arc<AnnotateSession>,
        files: Arc<dyn LibraryFiles>,
        name: String,
    ) -> Result<Arc<AnnotateDocumentHandle>, MarkupError> {
        Ok(Arc::new(AnnotateDocumentHandle {
            inner: self
                .inner
                .identify_single(&session.inner, &ForeignFiles { files }, &name)?,
        }))
    }

    /// The documents an ambiguous file may be; empty for any other file (#164).
    pub fn candidates(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
    ) -> Result<Vec<DocumentCandidate>, MarkupError> {
        Ok(self
            .inner
            .candidates(&handle.inner)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Makes the ambiguous file of `handle` the document `doc` (`urn:uuid:`), or with
    /// `None` a new document, and returns its status afterwards (#164).
    pub fn choose(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        doc: Option<String>,
    ) -> Result<DocumentStatus, MarkupError> {
        let doc = doc.as_deref().map(markup_id).transpose()?;
        Ok(self.inner.choose(&handle.inner, doc)?.into())
    }

    /// The markups of the file of `handle`, opened as `document`; never writes.
    pub fn markups(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
    ) -> Result<Vec<Markup>, MarkupError> {
        Ok(self
            .inner
            .markups(&handle.inner, &document.inner)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Marks the characters `start..end` of `page` as `kind` in `color` (`#RRGGBB`).
    #[allow(clippy::too_many_arguments, reason = "a flat call for Swift")]
    pub fn create(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
        page: u32,
        start: u32,
        end: u32,
        kind: MarkupKind,
        color: String,
    ) -> Result<CreatedMarkup, MarkupError> {
        Ok(self
            .inner
            .create(
                &handle.inner,
                &document.inner,
                annotate_core::Selection { page, start, end },
                kind.into(),
                &color,
            )?
            .into())
    }

    /// Creates a note, text box or shape of `kind` at `geometry` on `page`, in `color`; a
    /// note and a text box need a `text`. `width` is the line width of a shape in PDF
    /// points, 2 without one.
    #[allow(clippy::too_many_arguments, reason = "a flat call for Swift")]
    pub fn create_shape(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
        page: u32,
        kind: MarkupKind,
        geometry: MarkupGeometry,
        color: String,
        text: Option<String>,
        width: Option<f64>,
    ) -> Result<CreatedMarkup, MarkupError> {
        Ok(self
            .inner
            .create_shape(
                &handle.inner,
                &document.inner,
                page,
                kind.into(),
                geometry.into(),
                &color,
                text.as_deref(),
                width,
            )?
            .into())
    }

    /// Creates an ink annotation with `strokes` on `page`, drawn with `tool` in `color`.
    pub fn create_ink(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
        page: u32,
        tool: MarkupInkTool,
        color: String,
        strokes: Vec<MarkupInkStroke>,
    ) -> Result<CreatedMarkup, MarkupError> {
        let strokes: Vec<annotate_core::InkStroke> = strokes.into_iter().map(Into::into).collect();
        Ok(self
            .inner
            .create_ink(
                &handle.inner,
                &document.inner,
                page,
                tool.into(),
                &color,
                &strokes,
            )?
            .into())
    }

    /// Moves the ink annotation `id` by `dx`, `dy` points, kept on the page.
    pub fn move_ink(
        &self,
        id: String,
        document: Arc<AnnotateDocument>,
        dx: f32,
        dy: f32,
    ) -> Result<MarkupWritten, MarkupError> {
        Ok(self
            .inner
            .move_ink(markup_id(&id)?, &document.inner, dx, dy)?
            .into())
    }

    /// Draws the ink annotation `id` with `tool`.
    pub fn set_ink_tool(
        &self,
        id: String,
        tool: MarkupInkTool,
    ) -> Result<MarkupWritten, MarkupError> {
        Ok(self
            .inner
            .set_ink_tool(markup_id(&id)?, tool.into())?
            .into())
    }

    /// Moves or resizes the note, text box or shape `id`.
    pub fn set_geometry(
        &self,
        id: String,
        document: Arc<AnnotateDocument>,
        geometry: MarkupGeometry,
    ) -> Result<MarkupWritten, MarkupError> {
        Ok(self
            .inner
            .set_geometry(markup_id(&id)?, &document.inner, geometry.into())?
            .into())
    }

    /// Gives the rectangle, ellipse, line or arrow `id` the line width `width` in PDF
    /// points.
    pub fn set_width(&self, id: String, width: f64) -> Result<MarkupWritten, MarkupError> {
        Ok(self.inner.set_width(markup_id(&id)?, width)?.into())
    }

    /// Sets the text of the text box `id` (not empty) and, if given, its geometry; true
    /// if the device id changed.
    pub fn set_text(
        &self,
        id: String,
        document: Arc<AnnotateDocument>,
        text: String,
        geometry: Option<MarkupGeometry>,
    ) -> Result<bool, MarkupError> {
        Ok(self
            .inner
            .set_text(
                markup_id(&id)?,
                &document.inner,
                &text,
                geometry.map(Into::into),
            )?
            .device_changed)
    }

    /// Sets kind and color of the markup `id`.
    pub fn set_style(
        &self,
        id: String,
        kind: MarkupKind,
        color: String,
    ) -> Result<MarkupWritten, MarkupError> {
        Ok(self
            .inner
            .set_style(markup_id(&id)?, kind.into(), &color)?
            .into())
    }

    /// Sets the note of the markup `id` (Markdown, empty removes it) and drops the other
    /// versions `dropped`; true if the device id changed.
    pub fn set_note(
        &self,
        id: String,
        text: Option<String>,
        dropped: Vec<String>,
    ) -> Result<bool, MarkupError> {
        let dropped = dropped
            .iter()
            .map(|key| annotate_core::parse_version(key).ok_or_else(|| invalid_id(key)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self
            .inner
            .set_note(markup_id(&id)?, text.as_deref(), &dropped)?
            .device_changed)
    }

    /// Moves the markup `id` to the trash.
    pub fn delete(&self, id: String) -> Result<MarkupWritten, MarkupError> {
        Ok(self.inner.delete(markup_id(&id)?)?.into())
    }

    /// Gives the markup or bookmark `id` the tag `tag`, written as `normalize_tag` leaves
    /// it; no step if it has the tag already.
    pub fn add_tag(&self, id: String, tag: String) -> Result<MarkupWritten, MarkupError> {
        Ok(self.inner.add_tag(markup_id(&id)?, &tag)?.into())
    }

    /// Takes the tag `tag` from the markup or bookmark `id`; no step without it.
    pub fn remove_tag(&self, id: String, tag: String) -> Result<MarkupWritten, MarkupError> {
        Ok(self.inner.remove_tag(markup_id(&id)?, &tag)?.into())
    }

    /// Writes where this device stands in the file of `handle` (`page` from 0, `offset`
    /// 0 to 1 along the axis of `view`) as its reading position across devices, when
    /// `annotate_core::LibraryMarkups::set_reading` asks for it; `final_save` when leaving
    /// the document; without `moved` the place where the document opened. Returns
    /// whether a line was written.
    pub fn set_reading(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        page: u32,
        offset: f32,
        view: ReadingView,
        final_save: bool,
        moved: bool,
    ) -> Result<bool, MarkupError> {
        let place = annotate_core::ReadPlace {
            page,
            offset,
            view: view.into(),
        };
        Ok(self
            .inner
            .set_reading(&handle.inner, place, final_save, moved)?)
    }

    /// The latest reading position of the file of `handle` over all devices; never
    /// writes.
    pub fn reading_news(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
    ) -> Result<Option<ReadingNews>, MarkupError> {
        Ok(self.inner.reading_news(&handle.inner)?.map(Into::into))
    }

    /// The bookmarks of the file of `handle`, by page; never writes.
    pub fn bookmarks(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
    ) -> Result<Vec<DocumentBookmark>, MarkupError> {
        Ok(self
            .inner
            .bookmarks(&handle.inner)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Sets a bookmark named `name` (not empty) on `page` (from 0) of the file of
    /// `handle`.
    pub fn create_bookmark(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        page: u32,
        name: String,
    ) -> Result<CreatedBookmark, MarkupError> {
        Ok(self
            .inner
            .create_bookmark(&handle.inner, page, &name)?
            .into())
    }

    /// Names the bookmark `id` `name` (not empty); no step for the same name.
    pub fn rename_bookmark(&self, id: String, name: String) -> Result<MarkupWritten, MarkupError> {
        Ok(self.inner.rename_bookmark(markup_id(&id)?, &name)?.into())
    }

    /// Moves the live markups among `ids` to the trash, as one step (an eraser stroke);
    /// unknown ids and those already in the trash are left out.
    pub fn delete_many(&self, ids: Vec<String>) -> Result<MarkupWritten, MarkupError> {
        let ids = ids
            .iter()
            .map(|id| markup_id(id))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self.inner.delete_many(&ids)?.into())
    }

    /// Applies an undo step as a new change in the own log; outdated if another device
    /// changed the annotation since.
    pub fn apply_undo(&self, step: Arc<AnnotateUndoStep>) -> Result<UndoApplied, MarkupError> {
        Ok(match self.inner.apply(&step.inner)? {
            annotate_core::Applied::Done(written) => UndoApplied {
                device_changed: written.device_changed,
                redo: undo_step(written.undo),
                outdated: false,
                changed_here: false,
            },
            annotate_core::Applied::Outdated { here } => UndoApplied {
                device_changed: false,
                redo: None,
                outdated: true,
                changed_here: here,
            },
        })
    }

    /// The id of the library from `library.json` (UUID), as links name it; `None` while
    /// the library has none (#45).
    pub fn library_uuid(&self) -> Option<String> {
        self.inner
            .library_uuid()
            .map(|id| id.hyphenated().to_string())
    }

    /// Path in the library of the document `doc` (UUID, with or without `urn:uuid:`, read by
    /// `annotate_core::parse_id`), or of the document that counts for it; `None` for an
    /// unknown or deleted one, an error for text that is no id (#45).
    pub fn document_path(&self, doc: String) -> Result<Option<String>, MarkupError> {
        let Some(id) = annotate_core::parse_id(&doc) else {
            return Err(MarkupError::Failed {
                detail: format!("{doc:?} is no document id"),
            });
        };
        Ok(self
            .inner
            .document_path(annotate_core::ObjectId::from_uuid(id))?)
    }

    /// What the export shows of the file of `handle`, open as `document` and named `file`,
    /// exported on `today` (`yyyy-mm-dd`) at `now` (`yyyy-mm-ddThh:mm:ssZ`): the Markdown
    /// source (#42) and the JSON collection (#44); never writes.
    pub fn markdown_source(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
        file: String,
        today: String,
        now: String,
    ) -> Result<Arc<AnnotateMarkdownSource>, MarkupError> {
        Ok(Arc::new(AnnotateMarkdownSource {
            inner: self
                .inner
                .export_document(&handle.inner, &document.inner, &file, &today)?,
            json: self
                .inner
                .export_collection(&handle.inner, &document.inner, &file, &now)?,
        }))
    }

    /// Writes the live export of this library, known to the app as `library`, into the
    /// folder behind `target` through the template `template` (its text), dated `today`
    /// (`yyyy-mm-dd`); `force` writes every document again (#43). A template with an error
    /// writes nothing.
    #[allow(
        clippy::too_many_arguments,
        reason = "one call of the shell with everything a run needs"
    )]
    pub fn live_export(
        &self,
        session: Arc<AnnotateSession>,
        target: Arc<dyn LibraryFiles>,
        exports: Arc<AnnotateLiveExports>,
        library: String,
        template: String,
        today: String,
        force: bool,
    ) -> Result<LiveExportReport, LiveExportFailure> {
        let parsed = annotate_core::Template::parse(&template)
            .map_err(|err| LiveExportFailure::from(TemplateFailure::from(err)))?;
        let report = self
            .inner
            .live_export(
                &session.inner,
                &ForeignFiles { files: target },
                &exports.inner,
                &library,
                &parsed,
                &template,
                &today,
                force,
            )
            .map_err(|err| LiveExportFailure::Failed {
                detail: err.to_string(),
            })?;
        Ok(report.into())
    }

    /// The colors of the library with their meanings.
    pub fn colors(&self) -> Result<Vec<ColorMeaning>, MarkupError> {
        Ok(self.inner.colors()?.into_iter().map(Into::into).collect())
    }

    /// Creates `library.json` with a new id while the library has none, on the wish of the
    /// user (#193); true if this call created it, false if it was there.
    pub fn create_library(&self) -> Result<bool, MarkupError> {
        Ok(self.inner.create_library()?)
    }

    /// Stores the colors of the library for every device; true if the device id changed.
    pub fn set_colors(&self, colors: Vec<ColorMeaning>) -> Result<bool, MarkupError> {
        let colors: Vec<annotate_core::ColorMeaning> = colors.into_iter().map(Into::into).collect();
        Ok(self.inner.set_colors(&colors)?.device_changed)
    }

    /// What embedding the markups of `handle`, open as `document`, would write, by kind
    /// (#48); nothing is written.
    pub fn embed_summary(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
    ) -> Result<EmbedSummary, MarkupError> {
        Ok(self
            .inner
            .embed_summary(&handle.inner, &document.inner)?
            .into())
    }

    /// What the file at `source` (full path) of `handle` allows for embedding (#48).
    pub fn embed_check(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        source: String,
    ) -> Result<EmbedCheck, MarkupError> {
        Ok(self
            .inner
            .embed_check(&handle.inner, Path::new(&source))?
            .into())
    }

    /// Writes a copy of `source` to `target` (full paths) with the markups embedded; a
    /// signed PDF only with `allow_signed`, once the user confirmed (#48).
    pub fn embed_copy(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
        source: String,
        target: String,
        allow_signed: bool,
    ) -> Result<Embedded, MarkupError> {
        Ok(self
            .inner
            .embed_copy(
                &handle.inner,
                &document.inner,
                Path::new(&source),
                Path::new(&target),
                allow_signed,
            )?
            .into())
    }

    /// Embeds the markups into the file of the library itself, only on the embedding
    /// device (#47, #48). Open the file again afterwards.
    pub fn embed_original(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
    ) -> Result<Embedded, MarkupError> {
        Ok(self
            .inner
            .embed_original(&handle.inner, &document.inner)?
            .embedded
            .into())
    }

    /// Takes the last embedding into the file of `handle` back, only on the embedding
    /// device (#47, #48). Open the file again afterwards.
    pub fn undo_embedding(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
    ) -> Result<UndoneEmbedding, MarkupError> {
        Ok(self.inner.undo_embedding(&handle.inner)?.into())
    }

    /// Whether taking an embedding back may find something, without reading the file (#48).
    pub fn can_undo_embedding(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
    ) -> Result<bool, MarkupError> {
        Ok(self.inner.can_undo_embedding(&handle.inner)?)
    }

    /// Which device embeds into the files of the library (#48).
    pub fn embed_device(&self) -> Result<EmbedDevice, MarkupError> {
        let device = self.inner.embed_device()?;
        Ok(EmbedDevice {
            device: device.device.map(|id| id.to_string()),
            this_device: device.this_device,
        })
    }

    /// Makes this device the embedding device of the library (#48); true if the device id
    /// changed.
    pub fn set_embed_device(&self) -> Result<bool, MarkupError> {
        Ok(self.inner.set_embed_device()?.device_changed)
    }

    /// Whether the embedding device embeds when a document of the library is closed (#49).
    pub fn auto_embed(&self) -> Result<bool, MarkupError> {
        Ok(self.inner.auto_embed()?)
    }

    /// Switches embedding on close on or off for the library (#49); true if the device id
    /// changed.
    pub fn set_auto_embed(&self, on: bool) -> Result<bool, MarkupError> {
        Ok(self.inner.set_auto_embed(on)?.device_changed)
    }

    /// Embeds into the file of the library when its document was closed, if the library
    /// asks for it and this device is its embedding device (#49). A failure stands in the
    /// error log.
    pub fn auto_embed_original(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
    ) -> AutoEmbedOutcome {
        self.inner
            .auto_embed_original(&handle.inner, &document.inner)
            .into()
    }

    /// Takes over the annotations of the PDF of `document`, the open file of `handle`,
    /// and hides the originals in `document` (data concept, 5.4). A file that is no
    /// document yet becomes one only if something is taken over; the file is never
    /// written.
    pub fn import_pdf(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
    ) -> Result<PdfImport, MarkupError> {
        Ok(self
            .inner
            .import_pdf(&handle.inner, &document.inner)?
            .into())
    }

    /// Anchors the markups of `handle` again in `document` (#37): writes the anchors found,
    /// lists the orphaned markups.
    pub fn reanchor(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
    ) -> Result<Reanchoring, MarkupError> {
        Ok(self.inner.reanchor(&handle.inner, &document.inner)?.into())
    }

    /// Places the orphaned markup `id` on the characters `start..end` of `page`; no undo.
    pub fn place_orphan(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
        id: String,
        page: u32,
        start: u32,
        end: u32,
    ) -> Result<MarkupWritten, MarkupError> {
        Ok(self
            .inner
            .place_orphan(
                &handle.inner,
                &document.inner,
                markup_id(&id)?,
                annotate_core::Selection { page, start, end },
            )?
            .into())
    }

    /// Keeps the orphaned markup on text `id` as a pop-up note on the page where it lay,
    /// with its quote and note as text (#221); the step takes it back, after which it is
    /// orphaned again.
    pub fn keep_orphan_as_note(
        &self,
        handle: Arc<AnnotateDocumentHandle>,
        document: Arc<AnnotateDocument>,
        id: String,
    ) -> Result<MarkupWritten, MarkupError> {
        Ok(self
            .inner
            .keep_orphan_as_note(&handle.inner, &document.inner, markup_id(&id)?)?
            .into())
    }

    /// Takes the copy of `handle` over as a document of its own; true if the device id
    /// changed.
    pub fn adopt_copy(&self, handle: Arc<AnnotateDocumentHandle>) -> Result<bool, MarkupError> {
        Ok(self.inner.adopt_copy(&handle.inner)?.device_changed)
    }

    /// Reads what is new in the logs: lines that changed something and logs that could
    /// not be read yet.
    pub fn refresh(&self) -> Result<MarkupRefresh, MarkupError> {
        Ok(self.inner.refresh()?.into())
    }

    /// The devices of the library and the lines in quarantine, for the view "Sync"
    /// (#36); devices removed on this device are left out until they are active again.
    pub fn sync_status(&self) -> Result<AnnotateSyncStatus, MarkupError> {
        Ok(self.inner.sync_status()?.into())
    }

    /// The daily backups of this library, latest day first (#255): those of its id and
    /// those of the id before a lost companion folder (`earlier`).
    pub fn backups(&self) -> Result<Vec<AnnotateLibraryBackup>, MarkupError> {
        Ok(self.inner.backups()?.into_iter().map(Into::into).collect())
    }

    /// Plays the backup at `path` (from `backups`) back into this library (#39, #255).
    pub fn restore_backup(&self, path: String) -> Result<AnnotateRestoredBackup, MarkupError> {
        Ok(self.inner.restore_backup(Path::new(&path))?.into())
    }

    /// Removes the device `device` (UUID) from the view "Sync" on this device, until it
    /// delivers something again. This device itself cannot be removed.
    pub fn remove_device(&self, device: String) -> Result<(), MarkupError> {
        let id: annotate_core::DeviceId = device.parse().map_err(|_| MarkupError::Failed {
            detail: format!("{device:?} is no device id"),
        })?;
        Ok(self.inner.remove_device(id)?)
    }
}

/// A link back into the app, mirrors `annotate_core::OpenLink` (#45); ids as UUIDs in lower
/// case.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OpenLink {
    pub lib: Option<String>,
    pub doc: String,
    /// Page from 1.
    pub page: Option<u32>,
    pub annot: Option<String>,
}

/// Why a text is no link the app opens, mirrors `annotate_core::LinkError`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum LinkFailure {
    /// Another scheme or another action than `open`.
    NotALink,
    /// No `doc`.
    MissingDocument,
    /// The parameter `name` has no valid value.
    Invalid { name: String },
}

impl std::fmt::Display for LinkFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotALink => write!(f, "no link"),
            Self::MissingDocument => write!(f, "link without doc"),
            Self::Invalid { name } => write!(f, "link with invalid {name}"),
        }
    }
}

/// What is wrong with a template, mirrors `annotate_core::TemplateErrorKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TemplateProblem {
    /// A name the export does not know; the name is in the error.
    UnknownName,
    /// A section that is not closed; its name is in the error.
    Unclosed,
    /// A closing tag without its section; its name is in the error.
    UnexpectedClose,
    /// `{{` without `}}` on the same line.
    Unterminated,
    /// Larger than 64 KiB.
    TooLarge,
}

/// Error of a template or of the template store, mirrors `annotate_core::TemplateError`
/// and `annotate_core::TemplateStoreError`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum TemplateFailure {
    /// The name cannot name a template.
    InvalidName,
    /// Another template has the name.
    Exists,
    /// An error in the text, on `line` (from 1), with the `name` it concerns, if any.
    Template {
        line: u32,
        problem: TemplateProblem,
        name: String,
    },
    /// Reading or writing failed.
    Io { detail: String },
}

impl From<annotate_core::TemplateError> for TemplateFailure {
    fn from(err: annotate_core::TemplateError) -> Self {
        use annotate_core::TemplateErrorKind as K;
        let (problem, name) = match err.kind {
            K::UnknownName(name) => (TemplateProblem::UnknownName, name),
            K::Unclosed(name) => (TemplateProblem::Unclosed, name),
            K::UnexpectedClose(name) => (TemplateProblem::UnexpectedClose, name),
            K::Unterminated => (TemplateProblem::Unterminated, String::new()),
            K::TooLarge => (TemplateProblem::TooLarge, String::new()),
        };
        Self::Template {
            line: err.line,
            problem,
            name,
        }
    }
}

impl std::error::Error for LinkFailure {}

/// Reads a link `amiscara-annotate://open?...` (#45).
#[uniffi::export]
pub fn parse_open_link(text: String) -> Result<OpenLink, LinkFailure> {
    use annotate_core::LinkError as E;
    let link = annotate_core::OpenLink::parse(&text).map_err(|err| match err {
        E::NotALink => LinkFailure::NotALink,
        E::MissingDocument => LinkFailure::MissingDocument,
        E::Invalid(name) => LinkFailure::Invalid { name },
    })?;
    Ok(OpenLink {
        lib: link.lib.map(|id| id.hyphenated().to_string()),
        doc: link.doc.hyphenated().to_string(),
        page: link.page,
        annot: link.annot.map(|id| id.hyphenated().to_string()),
    })
}

impl From<annotate_core::TemplateStoreError> for TemplateFailure {
    fn from(err: annotate_core::TemplateStoreError) -> Self {
        use annotate_core::TemplateStoreError as E;
        match err {
            E::InvalidName => Self::InvalidName,
            E::Exists => Self::Exists,
            E::Template(err) => err.into(),
            E::Io(detail) => Self::Io { detail },
        }
    }
}

impl std::fmt::Display for TemplateFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName => write!(f, "invalid template name"),
            Self::Exists => write!(f, "a template of this name exists"),
            Self::Template {
                line,
                problem,
                name,
            } => write!(f, "line {line}: {problem:?} {name}"),
            Self::Io { detail } => write!(f, "{detail}"),
        }
    }
}

impl std::error::Error for TemplateFailure {}

/// What the export shows of one document: the Markdown source (#42), wraps
/// `annotate_core::ExportDocument`, and the JSON collection (#44).
#[derive(uniffi::Object)]
pub struct AnnotateMarkdownSource {
    inner: annotate_core::ExportDocument,
    json: Option<String>,
}

#[uniffi::export]
impl AnnotateMarkdownSource {
    /// The document written through the template `template`.
    pub fn render(&self, template: String) -> Result<String, TemplateFailure> {
        Ok(annotate_core::Template::parse(&template)?.render(&self.inner))
    }

    /// File name of the export, from the title.
    pub fn file_name(&self) -> String {
        annotate_core::file_name(&self.inner.title)
    }

    /// Number of annotations the export holds.
    pub fn count(&self) -> u32 {
        u32::try_from(self.inner.annotations.len()).unwrap_or(u32::MAX)
    }

    /// Every annotation of the document as a W3C Annotation Collection in JSON; `None` if
    /// the file is no document yet.
    pub fn json(&self) -> Option<String> {
        self.json.clone()
    }

    /// Whether the PDF denies copying its text, so no export holds a quote.
    pub fn quotes_withheld(&self) -> bool {
        self.inner.quotes_withheld
    }
}

/// Checks `template` without writing anything.
#[uniffi::export]
pub fn check_template(template: String) -> Result<(), TemplateFailure> {
    annotate_core::Template::parse(&template)?;
    Ok(())
}

/// The built-in template of the export.
#[uniffi::export]
pub fn standard_template() -> String {
    annotate_core::STANDARD_TEMPLATE.to_owned()
}

/// Every name a template may use, for the hint in the editor (#42).
#[uniffi::export]
pub fn template_names() -> Vec<String> {
    annotate_core::TEMPLATE_NAMES
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

/// Largest template in bytes.
#[uniffi::export]
pub fn max_template_bytes() -> u32 {
    u32::try_from(annotate_core::MAX_TEMPLATE_BYTES).unwrap_or(u32::MAX)
}

/// The own templates of this device, wraps `annotate_core::TemplateStore`.
#[derive(uniffi::Object)]
pub struct AnnotateExportTemplates {
    inner: annotate_core::TemplateStore,
}

#[uniffi::export]
impl AnnotateExportTemplates {
    /// The templates in `templates/` of `data_folder`, the data folder of the app.
    #[uniffi::constructor]
    pub fn new(data_folder: String) -> Arc<Self> {
        Arc::new(Self {
            inner: annotate_core::TemplateStore::new(Path::new(&data_folder)),
        })
    }

    /// The names of the own templates, ordered regardless of case.
    pub fn list(&self) -> Result<Vec<String>, TemplateFailure> {
        Ok(self.inner.list()?)
    }

    /// The text of the template `name`.
    pub fn text(&self, name: String) -> Result<String, TemplateFailure> {
        Ok(self.inner.text(&name)?)
    }

    /// Stores `text` as the template `name`, replacing one of the same name.
    pub fn save(&self, name: String, text: String) -> Result<(), TemplateFailure> {
        Ok(self.inner.save(&name, &text)?)
    }

    /// Gives the template `old` the name `new`.
    pub fn rename(&self, old: String, new: String) -> Result<(), TemplateFailure> {
        Ok(self.inner.rename(&old, &new)?)
    }

    /// Removes the template `name`; a missing one is no error.
    pub fn delete(&self, name: String) -> Result<(), TemplateFailure> {
        Ok(self.inner.delete(&name)?)
    }
}

/// The live exports of this device in `exports.json` (#43), wraps
/// `annotate_core::LiveExports`.
#[derive(uniffi::Object)]
pub struct AnnotateLiveExports {
    inner: annotate_core::LiveExports,
}

#[uniffi::export]
impl AnnotateLiveExports {
    /// Reads `exports.json` from `data_folder`, the data folder of the app.
    #[uniffi::constructor]
    pub fn new(data_folder: String) -> Result<Arc<Self>, LiveExportFailure> {
        Ok(Arc::new(Self {
            inner: annotate_core::LiveExports::open(Path::new(&data_folder))?,
        }))
    }

    /// The live export of the library `library`; `None` without one.
    pub fn target(&self, library: String) -> Option<LiveExportTarget> {
        self.inner.target(&library).map(|target| LiveExportTarget {
            files: u32::try_from(target.files()).unwrap_or(u32::MAX),
            bookmark: target.bookmark,
            path: target.path,
            template: target.template,
            enabled: target.enabled,
        })
    }

    /// Sets target folder (bookmark and path), template and whether the export runs; a
    /// target at another path starts anew.
    pub fn set_target(
        &self,
        library: String,
        bookmark: Vec<u8>,
        path: String,
        template: String,
        enabled: bool,
    ) -> Result<(), LiveExportFailure> {
        Ok(self
            .inner
            .set_target(&library, bookmark, &path, &template, enabled)?)
    }

    /// Forgets the live export of `library`; the files in its target stay.
    pub fn remove(&self, library: String) -> Result<(), LiveExportFailure> {
        Ok(self.inner.remove(&library)?)
    }
}

/// The live export of one library, mirrors `annotate_core::LiveTarget`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveExportTarget {
    pub bookmark: Vec<u8>,
    pub path: String,
    /// Name of the template, `Standard` for the built-in one.
    pub template: String,
    pub enabled: bool,
    /// Files in the target this device serves.
    pub files: u32,
}

/// What a run of the live export did, mirrors `annotate_core::LiveReport`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveExportReport {
    /// Files written, by name in the target.
    pub written: Vec<String>,
    pub unchanged: u32,
    pub problems: Vec<LiveExportProblem>,
    /// Files in the target this device serves.
    pub files: u32,
}

/// A document the run did not write, mirrors `annotate_core::LiveProblem`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveExportProblem {
    /// Path of the PDF in the library.
    pub document: String,
    /// Name of the export file, if known.
    pub file: Option<String>,
    pub kind: LiveExportProblemKind,
}

/// Why a document was not written, mirrors `annotate_core::LiveProblemKind`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LiveExportProblemKind {
    /// Another device serves the file; `device` is its id (UUID).
    OtherDevice { device: String },
    /// The markers of the region are broken or gone.
    Broken,
    /// Not on the device (evicted).
    NotDownloaded,
    /// The PDF needs a password.
    Protected,
    /// Reading or writing failed.
    Io { detail: String },
}

impl From<annotate_core::LiveReport> for LiveExportReport {
    fn from(report: annotate_core::LiveReport) -> Self {
        use annotate_core::LiveProblemKind as K;
        Self {
            written: report.written,
            unchanged: u32::try_from(report.unchanged).unwrap_or(u32::MAX),
            files: u32::try_from(report.files).unwrap_or(u32::MAX),
            problems: report
                .problems
                .into_iter()
                .map(|problem| LiveExportProblem {
                    document: problem.document,
                    file: problem.file,
                    kind: match problem.kind {
                        K::OtherDevice(device) => LiveExportProblemKind::OtherDevice {
                            device: device.to_string(),
                        },
                        K::Broken => LiveExportProblemKind::Broken,
                        K::NotDownloaded => LiveExportProblemKind::NotDownloaded,
                        K::Protected => LiveExportProblemKind::Protected,
                        K::Io(detail) => LiveExportProblemKind::Io { detail },
                    },
                })
                .collect(),
        }
    }
}

/// Error of the live export.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum LiveExportFailure {
    /// The template has an error on `line`; nothing was written.
    Template {
        line: u32,
        problem: TemplateProblem,
        name: String,
    },
    /// `exports.json` is of a newer version of the app; nothing is read or written.
    Newer,
    /// Any other failure.
    Failed { detail: String },
}

impl From<TemplateFailure> for LiveExportFailure {
    fn from(failure: TemplateFailure) -> Self {
        match failure {
            TemplateFailure::Template {
                line,
                problem,
                name,
            } => Self::Template {
                line,
                problem,
                name,
            },
            other => Self::Failed {
                detail: other.to_string(),
            },
        }
    }
}

impl From<annotate_core::LiveExportsError> for LiveExportFailure {
    fn from(err: annotate_core::LiveExportsError) -> Self {
        match err {
            annotate_core::LiveExportsError::Newer => Self::Newer,
            other => Self::Failed {
                detail: other.to_string(),
            },
        }
    }
}

impl std::fmt::Display for LiveExportFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Template {
                line,
                problem,
                name,
            } => write!(f, "line {line}: {problem:?} {name}"),
            Self::Newer => f.write_str("exports.json was written by a newer version of the app"),
            Self::Failed { detail } => f.write_str(detail),
        }
    }
}

impl std::error::Error for LiveExportFailure {}
