//! A session of the app: one render worker with the PDF engine, open documents and their
//! tiles.
//!
//! Every engine call of the session, of its documents and of the full-text index runs on
//! one [`RenderWorker`], ordered by [`Priority`]: a tile on screen overtakes thumbnails and
//! indexing. Tiles of the grid of the worker come from its tile cache. A tile can be asked
//! for without waiting ([`Document::request_tile`]) and cancelled while it waits.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use annotate_engine::worker::{TILE_SIZE, TileRect};
use annotate_engine::{
    Canceller, EngineError, JobError, LinkTarget, OutlineEntry, PageLink, PageSize, PageText,
    PdfAnnotation, PdfiumEngine, Priority, Rect, RenderWorker, Ticket, Tile, TileCoord, TileGrid,
    TileRequest, WorkerConfig, WorkerDocument,
};

use crate::documents::DocumentError;
use crate::index::{CharRange, IndexError, LibraryIndex, MAX_FILE_BYTES};
use crate::library::LibraryFiles;
use crate::style::{self, PageStyle};

/// The error of a worker request as an error of the engine, for the calls that wait for
/// their result themselves and are never cancelled.
pub(crate) fn engine_error(err: JobError) -> EngineError {
    match err {
        JobError::Engine(err) => err,
        JobError::UnknownDocument => EngineError::UnknownDocument,
        JobError::InvalidRequest(detail) => EngineError::InvalidTile(detail),
        other => EngineError::Engine(other.to_string()),
    }
}

fn wait<T>(ticket: Ticket<T>) -> Result<T, EngineError> {
    ticket.wait().map_err(engine_error)
}

/// Entry point of the app: owns the render worker and opens documents.
pub struct Session {
    /// Runs every engine call, shared with the documents and the full-text indexes.
    worker: Arc<RenderWorker>,
}

impl Session {
    /// Starts a session with PDFium loaded from `pdfium_library`, the full path of the
    /// library file. The app passes the library it bundles, tests the one in `vendor/`.
    /// The render worker keeps up to [`annotate_engine::worker::DEFAULT_CACHE_BYTES`] of
    /// tiles.
    pub fn new(pdfium_library: &Path) -> Result<Self, EngineError> {
        let library = pdfium_library.to_owned();
        let worker =
            RenderWorker::start(move || PdfiumEngine::new(&library), WorkerConfig::default())
                .map_err(engine_error)?;
        Ok(Self {
            worker: Arc::new(worker),
        })
    }

    /// Opens the full-text index of a library in the cache folder `dir` and starts
    /// indexing in the background (see [`LibraryIndex`]). `files` is the file access of
    /// the library; the index learns its files through [`LibraryIndex::update`].
    ///
    /// The index reads text through the render worker of the session at the lowest
    /// priority, so every tile on screen overtakes it.
    pub fn open_index(
        &self,
        files: Arc<dyn LibraryFiles>,
        dir: &Path,
    ) -> Result<LibraryIndex, IndexError> {
        LibraryIndex::open(self.index_worker(), files, dir)
    }

    /// The render worker of the session, for the index and for recognizing documents.
    pub(crate) fn index_worker(&self) -> Arc<RenderWorker> {
        Arc::clone(&self.worker)
    }

    /// Opens a PDF file. `password` unlocks an encrypted document.
    pub fn open(&self, path: &Path, password: Option<&str>) -> Result<Document, EngineError> {
        self.open_with(path, password, Priority::Visible)
    }

    /// Opens a PDF file whose calls all run at `priority`.
    fn open_with(
        &self,
        path: &Path,
        password: Option<&str>,
        priority: Priority,
    ) -> Result<Document, EngineError> {
        let doc = wait(
            self.worker
                .open_file_with(path, password.map(str::to_owned), priority),
        )?;
        self.finish_open(doc, priority)
    }

    /// Opens the PDF at `path` of a library (relative to its root) through `files`, all its
    /// calls at [`Priority::Background`], for work no one waits on: the live export (#43).
    /// Without a password.
    ///
    /// # Errors
    ///
    /// [`DocumentError::File`] if the file cannot be read ([`FileError::NotFound`],
    /// [`FileError::NotDownloaded`] for an evicted file), [`DocumentError::TooLarge`] above
    /// [`MAX_FILE_BYTES`], [`DocumentError::Engine`] if the engine cannot open it, with
    /// [`EngineError::Password`] for a protected one.
    ///
    /// [`FileError::NotFound`]: crate::library::FileError::NotFound
    /// [`FileError::NotDownloaded`]: crate::library::FileError::NotDownloaded
    pub fn open_in(&self, files: &dyn LibraryFiles, path: &str) -> Result<Document, DocumentError> {
        let bytes = files.read_from(path, 0)?;
        let size = bytes.len() as u64;
        if size > MAX_FILE_BYTES {
            return Err(DocumentError::TooLarge(size));
        }
        let doc = self
            .worker
            .open_bytes_with(bytes, None, Priority::Background)
            .wait()?;
        self.finish_open(doc, Priority::Background)
            .map_err(|err| DocumentError::Engine(JobError::Engine(err)))
    }

    /// Reads the page count of the document `doc` the worker has just opened.
    fn finish_open(
        &self,
        doc: WorkerDocument,
        priority: Priority,
    ) -> Result<Document, EngineError> {
        let page_count = match wait(self.worker.page_count_with(doc, priority)) {
            Ok(count) => count,
            Err(err) => {
                // The document is useless without a page count; do not leak it.
                drop(self.worker.close(doc));
                return Err(err);
            }
        };
        Ok(Document(Arc::new(DocumentInner {
            worker: Arc::clone(&self.worker),
            doc,
            page_count,
            priority,
            sizes: Mutex::new(HashMap::new()),
            images: Mutex::new(HashMap::new()),
            links: Mutex::new(HashMap::new()),
            texts: Mutex::new(VecDeque::new()),
        })))
    }

    /// Renders the first page of the PDF at `path` whole, its longer edge `max_edge_px`
    /// pixels long (at most 4096), for the grid of the library. Opens the document and
    /// closes it again, at [`Priority::Thumbnail`].
    pub fn thumbnail(&self, path: &Path, max_edge_px: u32) -> Result<Tile, EngineError> {
        let document = self.open_with(path, None, Priority::Thumbnail)?;
        Ok(render_whole(&document, 0, max_edge_px)?.0)
    }

    /// Renders `page` of the PDF at `path` whole like [`Session::thumbnail`], for the
    /// preview of a search hit. With `hit`, a range of characters of the page text, the
    /// preview also carries the boxes of the hit, one per line (see [`Document::text_rects`]).
    /// Opens the document and closes it again.
    pub fn page_preview(
        &self,
        path: &Path,
        page: u32,
        max_edge_px: u32,
        hit: Option<CharRange>,
    ) -> Result<PagePreview, EngineError> {
        let document = self.open(path, None)?;
        let (tile, size) = render_whole(&document, page, max_edge_px)?;
        let rects = match hit {
            Some(range) => document.text_rects(page, range.start, range.count)?,
            None => Vec::new(),
        };
        Ok(PagePreview { tile, size, rects })
    }

    /// Current fill of the tile cache of the render worker.
    #[cfg(test)]
    pub(crate) fn cache_usage(&self) -> annotate_engine::worker::CacheUsage {
        self.worker.cache_usage()
    }
}

/// A page rendered whole for the preview of a search hit.
#[derive(Debug, Clone, PartialEq)]
pub struct PagePreview {
    /// The page, its longer edge as long as asked for.
    pub tile: Tile,
    /// Size of the displayed page in points; `rects` are in these points.
    pub size: PageSize,
    /// Boxes of the hit in points of the displayed page, one per line; empty without a hit.
    pub rects: Vec<Rect>,
}

/// Renders `page` of `document` whole, its longer edge `max_edge_px` pixels long (at most
/// [`THUMBNAIL_MAX_EDGE`]), together with the size of the page.
fn render_whole(
    document: &Document,
    page: u32,
    max_edge_px: u32,
) -> Result<(Tile, PageSize), EngineError> {
    let size = document.page_size(page)?;
    let longer = size.width.max(size.height);
    if !longer.is_finite() || longer <= 0.0 {
        return Err(EngineError::InvalidTile(format!(
            "page size {} x {}",
            size.width, size.height
        )));
    }
    let edge = max_edge_px.clamp(1, THUMBNAIL_MAX_EDGE) as f32;
    let scale = (edge / longer).clamp(THUMBNAIL_MIN_SCALE, THUMBNAIL_MAX_SCALE);
    let pixels = |points: f32| ((points * scale).round() as u32).clamp(1, THUMBNAIL_MAX_EDGE);
    let tile = document.render_tile(&TileRequest {
        page,
        x: 0,
        y: 0,
        width: pixels(size.width),
        height: pixels(size.height),
        scale,
    })?;
    Ok((tile, size))
}

/// Longest edge of a thumbnail in pixels, the largest tile the engine renders.
const THUMBNAIL_MAX_EDGE: u32 = 4096;
/// Scale bounds of a thumbnail: a huge page still gets a few pixels, a tiny one is not
/// scaled past what the engine accepts.
const THUMBNAIL_MIN_SCALE: f32 = 0.01;
const THUMBNAIL_MAX_SCALE: f32 = 64.0;

/// An open document. Dropping it, and every [`TileJob`] of it, closes the document in the
/// render worker.
pub struct Document(Arc<DocumentInner>);

/// The state of an open document, shared with its [`TileJob`]s.
struct DocumentInner {
    worker: Arc<RenderWorker>,
    doc: WorkerDocument,
    page_count: u32,
    /// Priority of the calls that wait for their result: [`Priority::Visible`], for the
    /// first page of the library grid [`Priority::Thumbnail`].
    priority: Priority,
    /// Page sizes asked for so far; a tile request matches the grid of the worker only
    /// for a page whose size is known.
    sizes: Mutex<HashMap<u32, PageSize>>,
    /// Image boxes per page, fetched once for [`PageStyle::Night`].
    images: Mutex<HashMap<u32, Arc<Vec<Rect>>>>,
    /// Links per page, fetched once for [`Document::link_at`].
    links: Mutex<HashMap<u32, Arc<Vec<PageLink>>>>,
    /// Text of the last [`TEXT_PAGES`] pages asked for, latest first, for selecting and
    /// for the markups (`docs/app.md`, Markierungen).
    texts: Mutex<VecDeque<(u32, Arc<PageText>)>>,
}

/// Longest text of a [`LinkEntry`], in characters.
const MAX_LINK_TEXT: usize = 200;

/// The links the app opens with their text from `text`; see [`Document::links`].
fn link_entries(links: &[PageLink], text: &PageText) -> Vec<LinkEntry> {
    let mut entries: Vec<LinkEntry> = Vec::new();
    for link in links.iter().filter(|link| opens(&link.target)) {
        let part = link_text(text, &link.rect);
        match entries.last_mut() {
            Some(last) if last.target == link.target => {
                let room = MAX_LINK_TEXT.saturating_sub(last.text.chars().count());
                let gap = (!part.is_empty() && !last.text.is_empty()).then_some(' ');
                last.text
                    .extend(gap.into_iter().chain(part.chars()).take(room));
            }
            _ => entries.push(LinkEntry {
                text: part,
                target: link.target.clone(),
            }),
        }
    }
    entries
}

/// Characters whose middle lies in `rect`, with single spaces, at most `MAX_LINK_TEXT`.
fn link_text(text: &PageText, rect: &Rect) -> String {
    let part: String = text
        .chars
        .iter()
        .filter(|c| {
            c.bounds.is_some_and(|b| {
                let (x, y) = (
                    f32::midpoint(b.left, b.right),
                    f32::midpoint(b.top, b.bottom),
                );
                distance(rect, x, y) == 0.0
            })
        })
        .map(|c| c.ch)
        .take(MAX_LINK_TEXT)
        .collect();
    // Like the text of a line: a hyphen at its end as `-`, no control characters.
    annotate_anchor::normalize(&part).trim().to_owned()
}

/// A link of a page with its text, see [`Document::links`].
#[derive(Debug, Clone, PartialEq)]
pub struct LinkEntry {
    pub text: String,
    pub target: LinkTarget,
}

/// Pages whose text an open document keeps.
const TEXT_PAGES: usize = 16;

/// Address schemes a link may open, compared without regard to case. Everything else
/// (files, programs, scripts) is no link for the app.
const OPEN_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

impl DocumentInner {
    fn page_size(&self, page: u32) -> Result<PageSize, EngineError> {
        if let Some(size) = self
            .sizes
            .lock()
            .ok()
            .and_then(|sizes| sizes.get(&page).copied())
        {
            return Ok(size);
        }
        let size = wait(self.worker.page_size_with(self.doc, page, self.priority))?;
        if let Ok(mut sizes) = self.sizes.lock() {
            sizes.insert(page, size);
        }
        Ok(size)
    }

    /// Runs `call` with the engine on this document and waits for it.
    fn call<T: Send + 'static>(
        &self,
        call: impl FnOnce(
            &mut dyn annotate_engine::PdfEngine,
            annotate_engine::DocumentId,
        ) -> Result<T, EngineError>
        + Send
        + 'static,
    ) -> Result<T, EngineError> {
        wait(self.worker.call(self.doc, self.priority, call))
    }

    /// Image boxes of `page`, from the cache or the engine at `priority`. If the engine
    /// cannot tell them, the page is treated as having no images and nothing is cached, so
    /// a later tile tries again.
    fn image_rects(&self, page: u32, priority: Priority) -> Arc<Vec<Rect>> {
        self.kept_images(page)
            .unwrap_or_else(|| self.keep_images(page, self.ask_images(page, priority).wait()))
    }

    fn kept_images(&self, page: u32) -> Option<Arc<Vec<Rect>>> {
        self.images
            .lock()
            .ok()
            .and_then(|cache| cache.get(&page).cloned())
    }

    /// Asks the worker for the image boxes of `page` without waiting.
    fn ask_images(&self, page: u32, priority: Priority) -> Ticket<Vec<Rect>> {
        self.worker.call(self.doc, priority, move |engine, id| {
            engine.image_rects(id, page)
        })
    }

    /// Keeps a successful answer of [`DocumentInner::ask_images`]; an error counts as no
    /// images and is not kept.
    fn keep_images(&self, page: u32, answer: Result<Vec<Rect>, JobError>) -> Arc<Vec<Rect>> {
        match answer {
            Ok(images) => {
                let images = Arc::new(images);
                if let Ok(mut cache) = self.images.lock() {
                    cache.insert(page, Arc::clone(&images));
                }
                images
            }
            Err(_) => Arc::new(Vec::new()),
        }
    }

    /// The tile of the worker's grid that `request` names exactly, `None` if it names
    /// another rectangle or the size of its page is not known yet.
    fn grid_coord(&self, request: &TileRequest) -> Option<TileCoord> {
        if !request.x.is_multiple_of(TILE_SIZE) || !request.y.is_multiple_of(TILE_SIZE) {
            return None;
        }
        let size = self.sizes.lock().ok()?.get(&request.page).copied()?;
        let coord = TileCoord {
            doc: self.doc,
            page: request.page,
            scale: request.scale,
            col: request.x / TILE_SIZE,
            row: request.y / TILE_SIZE,
        };
        let key = coord.key().ok()?;
        let rect = TileGrid::new(size, key.scale())
            .ok()?
            .tile_rect(coord.col, coord.row)?;
        let asked = TileRect {
            x: request.x,
            y: request.y,
            width: request.width,
            height: request.height,
        };
        (rect == asked).then_some(coord)
    }
}

impl Drop for DocumentInner {
    fn drop(&mut self) {
        // Nothing to report from a drop: closing runs in the worker without waiting.
        drop(self.worker.close(self.doc));
    }
}

impl Document {
    /// Number of pages.
    pub fn page_count(&self) -> u32 {
        self.0.page_count
    }

    /// Size of the displayed page in points. Page indexes start at 0. Kept after the first
    /// call, also for [`Document::request_tile`].
    pub fn page_size(&self, page: u32) -> Result<PageSize, EngineError> {
        self.0.page_size(page)
    }

    /// The text under `key` in the info dictionary of the PDF, such as `Title` or `Author`
    /// (see [`annotate_engine::PdfEngine::info_text`]); `None` if the PDF has none.
    pub fn info_text(&self, key: &str) -> Result<Option<String>, EngineError> {
        let key = key.to_owned();
        self.0.call(move |engine, id| engine.info_text(id, &key))
    }

    /// Whether the PDF allows copying its text (see
    /// [`annotate_engine::PdfEngine::copy_allowed`]). Exports leave quotes out otherwise.
    pub fn copy_allowed(&self) -> Result<bool, EngineError> {
        self.0.call(|engine, id| engine.copy_allowed(id))
    }

    /// Whether text from the PDF may leave the app (exports, "Copy" in the app): the right
    /// from [`Self::copy_allowed`], with a right that cannot be read counting as denied.
    pub fn may_copy(&self) -> bool {
        self.copy_allowed().unwrap_or(false)
    }

    /// The outline (bookmarks) of the document, flat in reading order
    /// (see [`annotate_engine::PdfEngine::outline`]). Empty if the PDF has none.
    pub fn outline(&self) -> Result<Vec<OutlineEntry>, EngineError> {
        self.0.call(|engine, id| engine.outline(id))
    }

    /// Boxes of the characters `start .. start + count` of the text of `page`, one per
    /// line, in points of the displayed page (see [`annotate_anchor::line_rects`]). Character indexes are
    /// those of the page text of the engine, as the index reports them in a hit. The range
    /// is cut at the end of the text; a range beyond it gives no box.
    pub fn text_rects(&self, page: u32, start: u32, count: u32) -> Result<Vec<Rect>, EngineError> {
        let text = self.page_text(page)?;
        let len = text.chars.len();
        let from = usize::try_from(start).unwrap_or(usize::MAX).min(len);
        let to = from
            .saturating_add(usize::try_from(count).unwrap_or(usize::MAX))
            .min(len);
        Ok(annotate_anchor::line_rects(&text.chars[from..to]))
    }

    /// Text of `page` in the order of the engine, kept for the last [`TEXT_PAGES`] pages.
    /// The worker is asked only for a page that is not kept.
    pub fn page_text(&self, page: u32) -> Result<Arc<PageText>, EngineError> {
        if let Some(text) = self.kept_text(page) {
            return Ok(text);
        }
        let inner = &self.0;
        let text = Arc::new(wait(inner.worker.page_text(
            inner.doc,
            page,
            inner.priority,
        ))?);
        if let Ok(mut texts) = inner.texts.lock() {
            texts.retain(|(kept, _)| *kept != page);
            texts.push_front((page, Arc::clone(&text)));
            texts.truncate(TEXT_PAGES);
        }
        Ok(text)
    }

    fn kept_text(&self, page: u32) -> Option<Arc<PageText>> {
        let mut texts = self.0.texts.lock().ok()?;
        let at = texts.iter().position(|(kept, _)| *kept == page)?;
        let entry = texts.remove(at)?;
        let text = Arc::clone(&entry.1);
        texts.push_front(entry);
        Some(text)
    }

    /// The boundary between two characters of the text of `page` at the point `x`, `y`
    /// (points of the displayed page), or the nearest character at most `tolerance` points
    /// away (see [`annotate_anchor::position_at`]); `None` without text there.
    pub fn text_position(
        &self,
        page: u32,
        x: f32,
        y: f32,
        tolerance: f32,
    ) -> Result<Option<u32>, EngineError> {
        Ok(annotate_anchor::position_at(
            &*self.page_text(page)?,
            x,
            y,
            tolerance,
        ))
    }

    /// The characters `start..end` of the text of `page` with unified white space, as
    /// copied from a selection (see [`annotate_anchor::normalize`]), without white space
    /// at the ends. The range is cut at the end of the text.
    pub fn selection_text(&self, page: u32, start: u32, end: u32) -> Result<String, EngineError> {
        let text = self.page_text(page)?;
        let len = text.chars.len();
        let to = usize::try_from(end).unwrap_or(usize::MAX).min(len);
        let from = usize::try_from(start).unwrap_or(usize::MAX).min(to);
        let raw: String = text.chars[from..to]
            .iter()
            .map(|c| if c.generated { ' ' } else { c.ch })
            .collect();
        Ok(annotate_anchor::normalize(&raw)
            .trim_matches(' ')
            .to_owned())
    }

    /// The lines of the text of `page` with their boxes and characters (see
    /// [`annotate_anchor::page_lines`]); empty for a page without text.
    pub fn page_lines(&self, page: u32) -> Result<Vec<annotate_anchor::TextLine>, EngineError> {
        Ok(annotate_anchor::page_lines(&*self.page_text(page)?))
    }

    /// The next stop of a cursor in the text of `page` after or before `index` (see
    /// [`annotate_anchor::char_boundary`]).
    pub fn char_boundary(&self, page: u32, index: u32, forward: bool) -> Result<u32, EngineError> {
        Ok(annotate_anchor::char_boundary(
            &*self.page_text(page)?,
            index,
            forward,
        ))
    }

    /// The end of the next or the start of the previous word in the text of `page` (see
    /// [`annotate_anchor::word_boundary`]).
    pub fn word_boundary(&self, page: u32, index: u32, forward: bool) -> Result<u32, EngineError> {
        Ok(annotate_anchor::word_boundary(
            &*self.page_text(page)?,
            index,
            forward,
        ))
    }

    /// The position one line below or above `index` in the text of `page` (see
    /// [`annotate_anchor::line_neighbor`]).
    pub fn line_neighbor(
        &self,
        page: u32,
        index: u32,
        down: bool,
        x: Option<f32>,
    ) -> Result<Option<annotate_anchor::LineStep>, EngineError> {
        Ok(annotate_anchor::line_neighbor(
            &*self.page_text(page)?,
            index,
            down,
            x,
        ))
    }

    /// The annotations that stand in the PDF on `page` (see
    /// [`annotate_engine::PdfEngine::page_annotations`]), places in PDF page space. One
    /// worker request for this page only, so tiles of other pages go on in between.
    pub fn pdf_annotations(&self, page: u32) -> Result<Vec<PdfAnnotation>, EngineError> {
        self.0
            .call(move |engine, id| engine.page_annotations(id, page))
    }

    /// Hides the annotations of the PDF at the positions `indexes` of `/Annots` of `page`
    /// from the tiles rendered from now on, in memory only (see
    /// [`annotate_engine::PdfEngine::hide_annotations`]): the app draws them itself. The
    /// cached tiles of the page are dropped; tiles the app already shows still show them.
    pub fn hide_annotations(&self, page: u32, indexes: &[u32]) -> Result<(), EngineError> {
        let inner = &self.0;
        wait(
            inner
                .worker
                .hide_annotations(inner.doc, page, indexes.to_vec(), inner.priority),
        )
    }

    /// Asks for a tile of a page as RGBA pixels, coloured in `style`, at `priority`, and
    /// returns at once; [`TileJob::wait`] waits for it, [`TileJob::cancel`] cancels it.
    ///
    /// A request that names a tile of the grid of the render worker ([`TileGrid`], tiles
    /// of 512 pixels, scale in thousandths) comes from its tile cache, once the size of the
    /// page is known ([`Document::page_size`]). Any other rectangle is rendered without the
    /// cache.
    pub fn request_tile(
        &self,
        request: &TileRequest,
        style: PageStyle,
        priority: Priority,
    ) -> TileJob {
        let inner = &self.0;
        // Night needs the image boxes of the page: asked before the tile, so they come
        // with it instead of queueing behind the other tiles asked for meanwhile.
        let images = (style == PageStyle::Night && inner.kept_images(request.page).is_none())
            .then(|| inner.ask_images(request.page, priority));
        let ticket = match inner.grid_coord(request) {
            Some(coord) => inner.worker.render_tile(coord, priority),
            None => {
                let request = *request;
                inner.worker.call(inner.doc, priority, move |engine, id| {
                    engine.render_tile(id, &request).map(Arc::new)
                })
            }
        };
        TileJob {
            cancellers: std::iter::once(ticket.canceller())
                .chain(images.as_ref().map(Ticket::canceller))
                .collect(),
            ticket: Mutex::new(Some(ticket)),
            images: Mutex::new(images),
            document: Arc::clone(inner),
            request: *request,
            style,
            priority,
        }
    }

    /// Renders a tile of a page as RGBA pixels and waits for it.
    pub fn render_tile(&self, request: &TileRequest) -> Result<Tile, EngineError> {
        self.render_tile_styled(request, PageStyle::Normal)
    }

    /// Renders a tile like [`Document::render_tile`] and colours it in `style`
    /// (see [`style::apply`]).
    pub fn render_tile_styled(
        &self,
        request: &TileRequest,
        style: PageStyle,
    ) -> Result<Tile, EngineError> {
        self.request_tile(request, style, self.0.priority)
            .wait()
            .map_err(engine_error)
    }

    /// Target of the link at the point `x`, `y` of `page` (points of the displayed page).
    ///
    /// A link whose area contains the point wins, the first in the order of the page.
    /// Otherwise the link nearest to the point counts if it is at most `tolerance` points
    /// away; a negative or invalid tolerance counts as 0. Addresses other than `http`,
    /// `https` and `mailto` are no link. The links of a page are fetched once; if the engine
    /// cannot tell them, the error is returned and the next call asks again.
    pub fn link_at(
        &self,
        page: u32,
        x: f32,
        y: f32,
        tolerance: f32,
    ) -> Result<Option<LinkTarget>, EngineError> {
        let links = self.page_links(page)?;
        let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
            tolerance
        } else {
            0.0
        };
        let usable = links.iter().filter(|link| opens(&link.target));
        let hit = usable
            .clone()
            .find(|link| distance(&link.rect, x, y) == 0.0)
            .or_else(|| {
                usable
                    .map(|link| (distance(&link.rect, x, y), link))
                    .filter(|(d, _)| *d <= tolerance)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, link)| link)
            });
        Ok(hit.map(|link| link.target.clone()))
    }

    /// Links of `page` the app opens, with their text, in the order of the page, to reach
    /// them without a pointer. Parts of one link that follow each other, as over a line
    /// break, are one entry; a link without text has an empty one. A text ends after
    /// `MAX_LINK_TEXT` characters, so a link over a whole page of text stays small.
    pub fn links(&self, page: u32) -> Result<Vec<LinkEntry>, EngineError> {
        let links = self.page_links(page)?;
        let text = self.page_text(page)?;
        Ok(link_entries(&links, &text))
    }

    /// Links of `page`, from the cache or the engine.
    fn page_links(&self, page: u32) -> Result<Arc<Vec<PageLink>>, EngineError> {
        if let Some(links) = self
            .0
            .links
            .lock()
            .ok()
            .and_then(|cache| cache.get(&page).cloned())
        {
            return Ok(links);
        }
        let links = Arc::new(self.0.call(move |engine, id| engine.page_links(id, page))?);
        if let Ok(mut cache) = self.0.links.lock() {
            cache.insert(page, Arc::clone(&links));
        }
        Ok(links)
    }
}

/// A tile asked for with [`Document::request_tile`]. Keeps its document open until it is
/// dropped.
pub struct TileJob {
    ticket: Mutex<Option<Ticket<Arc<Tile>>>>,
    /// The image boxes for [`PageStyle::Night`], asked together with the tile if the
    /// document does not keep them yet.
    images: Mutex<Option<Ticket<Vec<Rect>>>>,
    /// Cancel the tile and the image boxes.
    cancellers: Vec<Canceller>,
    document: Arc<DocumentInner>,
    request: TileRequest,
    style: PageStyle,
    priority: Priority,
}

impl TileJob {
    /// Waits for the tile and colours it in the style of the request. The tile can be
    /// taken once: a second call, and every call after [`TileJob::cancel`], ends with
    /// [`JobError::Cancelled`]. Errors of the engine end as [`JobError::Engine`].
    pub fn wait(&self) -> Result<Tile, JobError> {
        let ticket = self
            .ticket
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(JobError::Cancelled)?;
        let mut tile = Arc::try_unwrap(ticket.wait()?).unwrap_or_else(|tile| Tile::clone(&tile));
        if self.style != PageStyle::Normal {
            let page = self.request.page;
            let size = self.document.page_size(page).map_err(JobError::Engine)?;
            let asked = self
                .images
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            let images = if self.style == PageStyle::Night {
                match asked.map(Ticket::wait) {
                    // Cancelled between the tile and its image boxes: no tile either.
                    Some(Err(JobError::Cancelled)) => return Err(JobError::Cancelled),
                    Some(answer) => self.document.keep_images(page, answer),
                    None => self.document.image_rects(page, self.priority),
                }
            } else {
                Arc::new(Vec::new())
            };
            style::apply(&mut tile, &self.request, size, &images, self.style);
        }
        Ok(tile)
    }

    /// Cancels the tile, also while another thread waits for it. A tile still waiting in
    /// the worker is not rendered; one that renders already goes into the cache. Cancelling
    /// twice or after the tile was taken does nothing.
    pub fn cancel(&self) {
        for canceller in &self.cancellers {
            canceller.cancel();
        }
    }
}

/// Whether the app follows `target`: every page, addresses only with a scheme of
/// [`OPEN_SCHEMES`].
fn opens(target: &LinkTarget) -> bool {
    match target {
        LinkTarget::Page { .. } => true,
        LinkTarget::Uri(uri) => uri.split_once(':').is_some_and(|(scheme, _)| {
            OPEN_SCHEMES
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        }),
    }
}

/// Distance in points from the point `x`, `y` to `rect`, 0 inside it and on its edge.
/// NaN coordinates are never inside and never near.
fn distance(rect: &Rect, x: f32, y: f32) -> f32 {
    let dx = (rect.left - x).max(x - rect.right).max(0.0);
    let dy = (rect.top - y).max(y - rect.bottom).max(0.0);
    if x.is_nan() || y.is_nan() {
        return f32::INFINITY;
    }
    dx.hypot(dy)
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::ops::Range;
    use std::path::PathBuf;
    use std::thread;

    use annotate_engine::TextChar;

    use super::*;
    use crate::testing::pdfium_library;

    type TestResult = Result<(), Box<dyn Error>>;

    fn session() -> Result<Session, Box<dyn Error>> {
        Ok(Session::new(&pdfium_library()?)?)
    }

    /// One page of 200 x 100 points, the left half filled black.
    fn sample_pdf() -> Vec<u8> {
        pdf_with_page("")
    }

    /// Like [`sample_pdf`], `page` are extra entries of the page dictionary.
    fn pdf_with_page(page: &str) -> Vec<u8> {
        let content = "0 0 0 rg 0 0 100 100 re f\n";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R {page} >>"
            ),
            format!(
                "<< /Length {} >>\nstream\n{content}endstream",
                content.len()
            ),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }

    /// Writes the sample PDF to a file of its own in the temp folder.
    fn sample_file(name: &str) -> Result<PathBuf, Box<dyn Error>> {
        write_file(name, &sample_pdf())
    }

    fn write_file(name: &str, pdf: &[u8]) -> Result<PathBuf, Box<dyn Error>> {
        let path = std::env::temp_dir().join(format!(
            "amiscara-annotate-core-{}-{name}.pdf",
            std::process::id()
        ));
        std::fs::write(&path, pdf)?;
        Ok(path)
    }

    fn full_page() -> TileRequest {
        TileRequest {
            page: 0,
            x: 0,
            y: 0,
            width: 200,
            height: 100,
            scale: 1.0,
        }
    }

    fn pixel(tile: &Tile, x: u32, y: u32) -> [u8; 4] {
        let start = (y as usize * tile.width as usize + x as usize) * 4;
        let mut px = [0; 4];
        px.copy_from_slice(&tile.rgba[start..start + 4]);
        px
    }

    #[test]
    fn opens_document_and_reports_pages() -> TestResult {
        let path = sample_file("pages")?;
        let document = session()?.open(&path, None)?;
        assert_eq!(document.page_count(), 1);
        let size = document.page_size(0)?;
        assert!((size.width - 200.0).abs() < 0.5, "width {}", size.width);
        assert!((size.height - 100.0).abs() < 0.5, "height {}", size.height);
        drop(document);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn renders_tile() -> TestResult {
        let path = sample_file("tile")?;
        let document = session()?.open(&path, None)?;
        let tile = document.render_tile(&full_page())?;
        assert_eq!((tile.width, tile.height), (200, 100));
        assert_eq!(tile.rgba.len(), 200 * 100 * 4);
        let dark = pixel(&tile, 50, 50);
        assert!(dark[..3].iter().all(|&c| c < 32), "left {dark:?}");
        let white = pixel(&tile, 150, 50);
        assert!(white[..3].iter().all(|&c| c > 223), "right {white:?}");
        drop(document);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn renders_styled_tiles() -> TestResult {
        let path = sample_file("styled")?;
        let document = session()?.open(&path, None)?;
        let normal = document.render_tile_styled(&full_page(), PageStyle::Normal)?;
        assert_eq!(normal, document.render_tile(&full_page())?);

        let night = document.render_tile_styled(&full_page(), PageStyle::Night)?;
        assert_eq!(pixel(&night, 150, 50), [30, 30, 30, 255], "white part");
        let light = pixel(&night, 50, 50);
        assert!(light[..3].iter().all(|&c| c > 200), "black part {light:?}");
        // Second tile of the same page: image boxes come from the cache.
        assert_eq!(
            document.render_tile_styled(&full_page(), PageStyle::Night)?,
            night
        );

        let sepia = document.render_tile_styled(&full_page(), PageStyle::Sepia)?;
        assert_eq!(pixel(&sepia, 150, 50)[..3], style::SEPIA_PAPER);
        drop(document);
        std::fs::remove_file(path)?;
        Ok(())
    }

    /// Sample page with three links in the top row, displayed y 10..20: x 10..40 to the
    /// page itself, x 50..80 a script, x 100..130 a web address.
    fn link_file(name: &str) -> Result<PathBuf, Box<dyn Error>> {
        let link = |rect: &str, target: &str| {
            format!("<< /Type /Annot /Subtype /Link /Rect [{rect}] {target} >>")
        };
        let annots = [
            link("10 80 40 90", "/Dest [3 0 R /XYZ 0 100 0]"),
            link("50 80 80 90", "/A << /S /URI /URI (javascript:alert(1)) >>"),
            link(
                "100 80 130 90",
                "/A << /S /URI /URI (HTTPS://example.org) >>",
            ),
        ]
        .join(" ");
        write_file(name, &pdf_with_page(&format!("/Annots [{annots}]")))
    }

    #[test]
    fn finds_links_at_a_point() -> TestResult {
        let path = link_file("links")?;
        let document = session()?.open(&path, None)?;
        let own_page = Some(LinkTarget::Page {
            page: 0,
            left: Some(0.0),
            top: Some(0.0),
        });
        assert_eq!(document.link_at(0, 20.0, 15.0, 0.0)?, own_page);
        // On the edge counts as inside.
        assert_eq!(document.link_at(0, 40.0, 20.0, 0.0)?, own_page);
        // Second call of the page: from the cache.
        assert_eq!(document.link_at(0, 20.0, 15.0, 0.0)?, own_page);
        assert_eq!(
            document.link_at(0, 110.0, 15.0, 0.0)?,
            Some(LinkTarget::Uri("HTTPS://example.org".into()))
        );
        // Beside every link.
        assert_eq!(document.link_at(0, 20.0, 50.0, 0.0)?, None);
        cleanup(document, path)
    }

    #[test]
    fn lists_the_links_the_app_opens() -> TestResult {
        let path = link_file("list")?;
        let document = session()?.open(&path, None)?;
        let links = document.links(0)?;
        assert_eq!(links.len(), 2, "without the script");
        assert!(matches!(links[0].target, LinkTarget::Page { page: 0, .. }));
        assert_eq!(
            links[1].target,
            LinkTarget::Uri("HTTPS://example.org".into())
        );
        assert_eq!(document.links(1), Err(EngineError::PageOutOfRange));
        cleanup(document, path)
    }

    /// A page of characters of 10 x 10 points, one row per line; `name` for its file.
    fn grid(name: &str, lines: &[&str]) -> Result<PageText, Box<dyn Error>> {
        let path = link_file(name)?;
        let document = session()?.open(&path, None)?;
        let mut text = document.page_text(0)?.as_ref().clone();
        text.chars.clear();
        for (row, line) in (0u16..).zip(lines) {
            for (column, ch) in (0u16..).zip(line.chars()) {
                let (left, top) = (10.0 * f32::from(column), 10.0 * f32::from(row));
                text.chars.push(TextChar {
                    ch,
                    bounds: Some(Rect {
                        left,
                        top,
                        right: left + 10.0,
                        bottom: top + 10.0,
                    }),
                    generated: false,
                });
            }
        }
        cleanup(document, path)?;
        Ok(text)
    }

    /// A link over the characters `columns` of line `row` to `uri`.
    fn grid_link(row: u16, columns: Range<u16>, uri: &str) -> PageLink {
        PageLink {
            rect: Rect {
                left: 10.0 * f32::from(columns.start) + 1.0,
                top: 10.0 * f32::from(row),
                right: 10.0 * f32::from(columns.end) - 1.0,
                bottom: 10.0 * f32::from(row) + 10.0,
            },
            target: LinkTarget::Uri(uri.into()),
        }
    }

    #[test]
    fn the_parts_of_a_link_are_one_entry_with_its_text() -> TestResult {
        let text = grid("parts", &["see the  first", "part and more"])?;
        let entries = link_entries(
            &[
                grid_link(0, 4..14, "https://a.example"),
                grid_link(1, 0..4, "https://a.example"),
                grid_link(1, 4..8, "javascript:alert(1)"),
                grid_link(1, 9..13, "https://b.example"),
                grid_link(5, 0..4, "https://c.example"),
            ],
            &text,
        );
        let texts: Vec<&str> = entries.iter().map(|entry| entry.text.as_str()).collect();
        assert_eq!(texts, ["the first part", "more", ""]);
        Ok(())
    }

    #[test]
    fn a_link_text_has_no_control_characters() -> TestResult {
        let text = grid("hyphen", &["to Varianz\u{2}", "analyse"])?;
        let links = [
            grid_link(0, 3..11, "https://a.example"),
            grid_link(1, 0..7, "https://a.example"),
        ];
        assert_eq!(link_entries(&links, &text)[0].text, "Varianz- analyse");
        Ok(())
    }

    #[test]
    fn an_overlong_address_is_no_link() -> TestResult {
        for (length, found) in [(8000, 1), (9000, 0)] {
            let uri = format!("https://a.example/{}", "x".repeat(length));
            let annot = format!(
                "<< /Type /Annot /Subtype /Link /Rect [10 80 40 90] /A << /S /URI /URI ({uri}) >> >>"
            );
            let path = write_file(
                &format!("long-{length}"),
                &pdf_with_page(&format!("/Annots [{annot}]")),
            )?;
            let document = session()?.open(&path, None)?;
            assert_eq!(document.links(0)?.len(), found, "{length}");
            cleanup(document, path)?;
        }
        Ok(())
    }

    #[test]
    fn a_link_text_ends_also_over_its_parts() -> TestResult {
        let long = "x".repeat(150);
        let text = grid("long", &[&long, &long, &long])?;
        let link = |row| grid_link(row, 0..150, "https://a.example");
        let entries = link_entries(&[link(0), link(1), link(2)], &text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text.chars().count(), MAX_LINK_TEXT);
        assert!(entries[0].text.starts_with(&format!("{long} x")));
        Ok(())
    }

    #[test]
    fn link_tolerance_and_blocked_schemes() -> TestResult {
        let path = link_file("tolerance")?;
        let document = session()?.open(&path, None)?;
        // 5 points right of the first link, 5 left of the script.
        assert!(matches!(
            document.link_at(0, 45.0, 15.0, 6.0)?,
            Some(LinkTarget::Page { page: 0, .. })
        ));
        assert_eq!(document.link_at(0, 45.0, 15.0, 4.0)?, None);
        for invalid in [-10.0, f32::NAN] {
            assert_eq!(document.link_at(0, 45.0, 15.0, invalid)?, None);
        }
        // A script is no link, also with tolerance: the nearest usable link is too far.
        assert_eq!(document.link_at(0, 65.0, 15.0, 0.0)?, None);
        assert_eq!(document.link_at(0, 65.0, 15.0, 20.0)?, None);
        assert_eq!(document.link_at(0, f32::NAN, 15.0, 6.0)?, None);
        assert_eq!(
            document.link_at(1, 20.0, 15.0, 0.0),
            Err(EngineError::PageOutOfRange)
        );
        cleanup(document, path)
    }

    fn cleanup(document: Document, path: PathBuf) -> TestResult {
        drop(document);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn document_without_outline_has_an_empty_one() -> TestResult {
        let path = sample_file("outline")?;
        let document = session()?.open(&path, None)?;
        assert!(document.outline()?.is_empty());
        drop(document);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn missing_file_fails() -> TestResult {
        let path = std::env::temp_dir().join("amiscara-annotate-core-does-not-exist.pdf");
        match session()?.open(&path, None) {
            Err(EngineError::FileNotFound) => Ok(()),
            Err(other) => Err(format!("expected FileNotFound, got {other:?}").into()),
            Ok(_) => Err("missing file opened".into()),
        }
    }

    #[test]
    fn thumbnail_fits_the_longer_edge() -> TestResult {
        let path = sample_file("thumbnail")?;
        let session = session()?;
        let tile = session.thumbnail(&path, 320)?;
        // 200 x 100 points: the width is the longer edge.
        assert!(tile.width.abs_diff(320) <= 1, "width {}", tile.width);
        assert!(tile.height.abs_diff(160) <= 1, "height {}", tile.height);
        assert_eq!(
            tile.rgba.len(),
            tile.width as usize * tile.height as usize * 4
        );
        let dark = pixel(&tile, 40, 80);
        assert!(dark[..3].iter().all(|&c| c < 32), "left {dark:?}");
        let small = session.thumbnail(&path, 0)?;
        assert!(small.width >= 1 && small.height >= 1);
        // The document is closed again: the file can go.
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn thumbnail_of_a_missing_file_fails() -> TestResult {
        let path = std::env::temp_dir().join("amiscara-annotate-core-thumbnail-missing.pdf");
        match session()?.thumbnail(&path, 320) {
            Err(EngineError::FileNotFound) => Ok(()),
            Err(other) => Err(format!("expected FileNotFound, got {other:?}").into()),
            Ok(_) => Err("missing file rendered".into()),
        }
    }

    /// Writes a PDF with text on each of `pages` to a file of its own.
    fn text_file(name: &str, pages: &[&str]) -> Result<PathBuf, Box<dyn Error>> {
        write_file(name, &crate::testing::text_pdf(pages))
    }

    #[test]
    fn text_rects_of_a_word() -> TestResult {
        let path = text_file("text-rects", &["Ein Wort hier"])?;
        let document = session()?.open(&path, None)?;
        let rects = document.text_rects(0, 4, 4)?;
        assert_eq!(rects.len(), 1, "{rects:?}");
        let rect = rects[0];
        // Helvetica 10 pt from x 20 at baseline 100 of 200: the word lies right of 20,
        // around y 100 in the displayed page.
        assert!(rect.left > 20.0 && rect.right > rect.left, "{rect:?}");
        assert!(rect.top < 100.0 && rect.bottom > 90.0, "{rect:?}");
        // Cut at the end, beyond it nothing.
        assert_eq!(document.text_rects(0, 9, 100)?.len(), 1);
        assert!(document.text_rects(0, 100, 4)?.is_empty());
        assert_eq!(
            document.text_rects(1, 0, 4),
            Err(EngineError::PageOutOfRange)
        );
        cleanup(document, path)
    }

    #[test]
    fn steps_through_lines_and_words() -> TestResult {
        let path = text_file("lines", &["Ein Wort hier", "Zweite Seite", ""])?;
        let document = session()?.open(&path, None)?;
        let lines = document.page_lines(0)?;
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!((lines[0].start, lines[0].end), (0, 13));
        assert_eq!(lines[0].text, "Ein Wort hier");
        assert_eq!(lines[0].rect, document.text_rects(0, 0, 13)?[0]);
        assert_eq!(document.char_boundary(0, 3, true)?, 4);
        assert_eq!(document.word_boundary(0, 3, true)?, 8);
        assert_eq!(document.word_boundary(1, 12, false)?, 7);
        assert_eq!(document.line_neighbor(0, 4, true, None)?, None);
        // A page without text is no error.
        assert!(document.page_lines(2)?.is_empty());
        assert_eq!(document.word_boundary(2, 4, true)?, 0);
        assert_eq!(document.page_lines(3), Err(EngineError::PageOutOfRange));
        cleanup(document, path)
    }

    #[test]
    fn selects_text_between_two_points() -> TestResult {
        let path = text_file("selection", &["Ein Wort hier", "Zweite Seite"])?;
        let document = session()?.open(&path, None)?;
        // The box of "W" (index 4) gives its left edge, the box of "t" (index 7) its right.
        let rects = document.text_rects(0, 4, 4)?;
        let word = rects[0];
        let middle = f32::midpoint(word.top, word.bottom);
        let start = document.text_position(0, word.left + 0.5, middle, 0.0)?;
        let end = document.text_position(0, word.right - 0.5, middle, 0.0)?;
        assert_eq!((start, end), (Some(4), Some(8)));
        assert_eq!(document.selection_text(0, 4, 8)?, "Wort");
        // Spaces at the ends fall away, the range is cut at the end of the text.
        assert_eq!(document.selection_text(0, 3, 100)?, "Wort hier");
        assert_eq!(document.selection_text(0, 100, 200)?, "");
        // Far from the text nothing, near enough the nearest character.
        assert_eq!(document.text_position(0, 590.0, 10.0, 3.0)?, None);
        let line = document.text_rects(0, 0, 13)?[0];
        assert_eq!(
            document.text_position(0, line.right + 2.0, middle, 0.0)?,
            None
        );
        assert_eq!(
            document.text_position(0, line.right + 2.0, middle, 3.0)?,
            Some(13)
        );
        // Other pages have their own text, kept beside the first.
        assert_eq!(document.selection_text(1, 0, 6)?, "Zweite");
        assert_eq!(document.selection_text(0, 0, 3)?, "Ein");
        assert_eq!(
            document.text_position(2, 0.0, 0.0, 0.0),
            Err(EngineError::PageOutOfRange)
        );
        cleanup(document, path)
    }

    #[test]
    fn keeps_the_text_of_the_latest_pages() -> TestResult {
        let pages: Vec<String> = (0..=TEXT_PAGES)
            .map(|page| format!("Seite {page}"))
            .collect();
        let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
        let path = text_file("text-cache", &pages)?;
        let document = session()?.open(&path, None)?;
        let first = document.page_text(0)?;
        assert!(Arc::ptr_eq(&first, &document.page_text(0)?), "kept");
        for page in 1..=TEXT_PAGES {
            document.page_text(u32::try_from(page)?)?;
        }
        // Page 0 was the oldest of 17 pages: it is read again.
        assert!(!Arc::ptr_eq(&first, &document.page_text(0)?), "dropped");
        assert_eq!(document.page_text(0)?.text(), first.text());
        cleanup(document, path)
    }

    #[test]
    fn page_preview_of_the_second_page() -> TestResult {
        let path = text_file("preview", &["Erste Seite", "Zweite Seite mit Wort"])?;
        let session = session()?;
        let preview = session.page_preview(
            &path,
            1,
            300,
            Some(CharRange {
                start: 17,
                count: 4,
            }),
        )?;
        // 600 x 200 points: the width is the longer edge.
        assert!(
            preview.tile.width.abs_diff(300) <= 1,
            "width {}",
            preview.tile.width
        );
        assert!((preview.size.width - 600.0).abs() < 0.5);
        assert_eq!(preview.rects.len(), 1, "{:?}", preview.rects);
        let plain = session.page_preview(&path, 1, 300, None)?;
        assert!(plain.rects.is_empty());
        assert_eq!(plain.tile, preview.tile);
        assert_eq!(
            session.page_preview(&path, 2, 300, None),
            Err(EngineError::PageOutOfRange)
        );
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn a_hit_of_the_index_gives_a_box() -> TestResult {
        use crate::library::{FileState, LibraryFiles};
        use crate::testing::{FakeFiles, text_pdf};

        let content = text_pdf(&["Vorne", "Hier steht das Suchwort drin"]);
        let path = write_file("index-hit", &content)?;
        let files = Arc::new(FakeFiles::default());
        files.put_bytes("a.pdf", content, FileState::Local);
        let dir = std::env::temp_dir().join(format!(
            "amiscara-annotate-core-session-index-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let session = session()?;
        let hit = {
            let index = session.open_index(Arc::clone(&files) as Arc<dyn LibraryFiles>, &dir)?;
            index.update(files.list()?);
            if !index.wait_idle(std::time::Duration::from_secs(60)) {
                return Err("index did not become idle".into());
            }
            let result = index.search("suchwort", 10)?;
            result
                .documents
                .first()
                .and_then(|document| document.pages.first().cloned())
                .ok_or("no hit")?
        };
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(hit.page, 1);
        let document = session.open(&path, None)?;
        let rects = document.text_rects(hit.page, hit.char_start, hit.char_count)?;
        assert_eq!(rects.len(), 1, "{rects:?}");
        cleanup(document, path)
    }

    #[test]
    fn page_out_of_range_fails() -> TestResult {
        let path = sample_file("range")?;
        let document = session()?.open(&path, None)?;
        assert_eq!(document.page_size(1), Err(EngineError::PageOutOfRange));
        let request = TileRequest {
            page: 1,
            ..full_page()
        };
        assert_eq!(
            document.render_tile(&request),
            Err(EngineError::PageOutOfRange)
        );
        drop(document);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn documents_and_index_share_the_render_worker() -> TestResult {
        let path = sample_file("shared")?;
        let session = session()?;
        let document = session.open(&path, None)?;
        assert!(Arc::ptr_eq(&document.0.worker, &session.index_worker()));
        cleanup(document, path)
    }

    #[test]
    fn grid_tiles_come_from_the_cache() -> TestResult {
        let path = sample_file("cache")?;
        let session = session()?;
        let document = session.open(&path, None)?;
        // Without a known page size the request renders without the cache.
        let first = document.request_tile(&full_page(), PageStyle::Normal, Priority::Visible);
        let first = first.wait()?;
        assert_eq!(session.cache_usage().tiles, 0);

        document.page_size(0)?;
        for _ in 0..2 {
            let tile = document
                .request_tile(&full_page(), PageStyle::Normal, Priority::Visible)
                .wait()?;
            assert_eq!(tile, first);
        }
        assert_eq!(session.cache_usage().tiles, 1, "one tile of the grid");

        // A rectangle off the grid renders like before, without the cache.
        let part = TileRequest {
            x: 90,
            width: 20,
            height: 10,
            ..full_page()
        };
        let tile = document.render_tile(&part)?;
        assert_eq!((tile.width, tile.height), (20, 10));
        assert!(
            pixel(&tile, 5, 5)[..3].iter().all(|&c| c < 32),
            "black part"
        );
        assert!(
            pixel(&tile, 15, 5)[..3].iter().all(|&c| c > 223),
            "white part"
        );
        assert_eq!(session.cache_usage().tiles, 1);
        cleanup(document, path)
    }

    #[test]
    fn a_smaller_request_at_the_grid_origin_is_not_the_grid_tile() -> TestResult {
        let path = sample_file("grid-smaller")?;
        let session = session()?;
        let document = session.open(&path, None)?;
        document.page_size(0)?;
        let part = TileRequest {
            width: 100,
            height: 50,
            ..full_page()
        };
        let tile = document.render_tile(&part)?;
        assert_eq!((tile.width, tile.height), (100, 50));
        assert_eq!(session.cache_usage().tiles, 0, "rendered without the cache");
        // The whole grid tile afterwards is not mixed up with the smaller one.
        let whole = document.render_tile(&full_page())?;
        assert_eq!((whole.width, whole.height), (200, 100));
        assert_eq!(session.cache_usage().tiles, 1);
        cleanup(document, path)
    }

    #[test]
    fn a_tile_job_outlives_its_document() -> TestResult {
        let path = sample_file("job-outlives")?;
        let document = session()?.open(&path, None)?;
        let expected = document.render_tile(&full_page())?;
        let job = document.request_tile(&full_page(), PageStyle::Night, Priority::Visible);
        let night = document.render_tile_styled(&full_page(), PageStyle::Night)?;
        drop(document);
        // The job keeps the document open until it is dropped.
        let tile = job.wait()?;
        assert_eq!(tile, night);
        assert_ne!(tile, expected);
        drop(job);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn a_coloured_grid_tile_leaves_the_cached_tile_uncoloured() -> TestResult {
        let path = sample_file("grid-styled")?;
        let session = session()?;
        let document = session.open(&path, None)?;
        document.page_size(0)?;
        let night = document
            .request_tile(&full_page(), PageStyle::Night, Priority::Visible)
            .wait()?;
        assert_eq!(session.cache_usage().tiles, 1);
        let normal = document
            .request_tile(&full_page(), PageStyle::Normal, Priority::Visible)
            .wait()?;
        assert_eq!(session.cache_usage().tiles, 1, "from the cache");
        assert_ne!(normal, night);
        assert!(
            pixel(&normal, 150, 50)[..3].iter().all(|&c| c > 223),
            "white"
        );
        cleanup(document, path)
    }

    #[test]
    fn a_tile_job_is_taken_once_and_can_be_cancelled() -> TestResult {
        let path = sample_file("job")?;
        let document = session()?.open(&path, None)?;
        let job = document.request_tile(&full_page(), PageStyle::Normal, Priority::Visible);
        job.cancel();
        job.cancel();
        assert_eq!(job.wait(), Err(JobError::Cancelled));

        let job = document.request_tile(&full_page(), PageStyle::Normal, Priority::Visible);
        assert_eq!(job.wait()?, document.render_tile(&full_page())?);
        assert_eq!(job.wait(), Err(JobError::Cancelled), "taken already");
        job.cancel();

        // Errors of the engine come through.
        let outside = TileRequest {
            page: 1,
            ..full_page()
        };
        assert_eq!(
            document
                .request_tile(&outside, PageStyle::Normal, Priority::Visible)
                .wait(),
            Err(JobError::Engine(EngineError::PageOutOfRange))
        );
        cleanup(document, path)
    }

    #[test]
    fn styled_tile_jobs_match_styled_rendering() -> TestResult {
        let path = sample_file("job-styled")?;
        let document = session()?.open(&path, None)?;
        document.page_size(0)?;
        for style in [PageStyle::Normal, PageStyle::Sepia, PageStyle::Night] {
            let job = document.request_tile(&full_page(), style, Priority::Thumbnail);
            assert_eq!(
                job.wait()?,
                document.render_tile_styled(&full_page(), style)?
            );
        }
        cleanup(document, path)
    }

    #[test]
    fn hiding_annotations_drops_cached_tiles() -> TestResult {
        // A blue square annotation on the white right half.
        let path = write_file(
            "hide",
            &pdf_with_page(
                "/Annots [<< /Type /Annot /Subtype /Square /Rect [120 20 180 80] \
                 /C [0 0 1] /IC [0 0 1] /BS << /W 2 >> >>]",
            ),
        )?;
        let session = session()?;
        let document = session.open(&path, None)?;
        assert_eq!(document.pdf_annotations(0)?.len(), 1);
        document.page_size(0)?;
        let before = document.render_tile(&full_page())?;
        let blue = pixel(&before, 150, 50);
        assert!(blue[2] > 200 && blue[0] < 64, "annotation drawn {blue:?}");
        assert_eq!(session.cache_usage().tiles, 1);

        document.hide_annotations(0, &[0])?;
        assert_eq!(session.cache_usage().tiles, 0, "cached tile dropped");
        let after = document.render_tile(&full_page())?;
        let white = pixel(&after, 150, 50);
        assert!(
            white[..3].iter().all(|&c| c > 223),
            "annotation hidden {white:?}"
        );
        cleanup(document, path)
    }

    #[test]
    fn renders_from_several_threads() -> TestResult {
        let path = sample_file("threads")?;
        let document = Arc::new(session()?.open(&path, None)?);
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let document = Arc::clone(&document);
                thread::spawn(move || document.render_tile(&full_page()))
            })
            .collect();
        for handle in handles {
            let tile = handle.join().map_err(|_| "render thread panicked")??;
            assert_eq!(tile.rgba.len(), 200 * 100 * 4);
        }
        drop(document);
        std::fs::remove_file(path)?;
        Ok(())
    }
}
