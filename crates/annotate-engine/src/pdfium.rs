//! [`PdfEngine`] with PDFium through `pdfium-render`.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use pdfium_render::prelude::{
    PdfAction, PdfActionType, PdfBitmap, PdfBitmapFormat, PdfBookmark, PdfColor, PdfDestination,
    PdfDestinationViewSettings, PdfDocument, PdfLink, PdfMatrix, PdfPage, PdfPageObject,
    PdfPageObjectCommon, PdfPageObjectType, PdfPageObjectsCommon, PdfPageRenderRotation,
    PdfPageText, PdfRect, PdfRenderConfig, PdfSearchOptions, Pdfium, PdfiumError,
    PdfiumInternalError,
};

use crate::PdfEngine;
use crate::error::EngineError;
use crate::types::{
    DocumentId, LinkTarget, OutlineEntry, OutlineTarget, PageFrame, PageLink, PageSize, PageText,
    PdfAnnotation, Rect, SearchHit, SearchOptions, TextChar, Tile, TileRequest,
};

/// Largest tile edge in pixels.
const MAX_TILE_EDGE: u32 = 4096;
/// Largest scale in pixels per point.
const MAX_SCALE: f32 = 64.0;
/// Tolerance in points when matching characters to the boxes of a search hit.
const HIT_TOLERANCE: f32 = 0.01;
/// Deepest nesting of form XObjects searched for images.
const MAX_FORM_DEPTH: usize = 16;
/// Most image boxes reported per page; a page with more is not searched further, so a
/// crafted PDF cannot make the night mode slow. Images beyond it are inverted.
const MAX_IMAGE_BOXES: usize = 1024;
/// Most outline entries read; a larger (or cyclic) outline is cut off there without an error.
const MAX_OUTLINE_ENTRIES: usize = 10_000;
/// Deepest outline level read; deeper entries are left out.
const MAX_OUTLINE_DEPTH: u32 = 64;
/// Most bytes of annotations ([`PdfAnnotation::weight`]) a document keeps from before its
/// pages were first drawn (see [`PdfiumEngine::annotations_of`]).
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;
/// Most link annotations read per page. Each target page with a point to place is loaded
/// once per call to read its frame.
const MAX_PAGE_LINKS: usize = 1024;
/// Longest address of a link in bytes; a longer one is no link.
const MAX_URI_BYTES: usize = 8192;

/// Frame and size of each target page read during one `page_links` call, `None` if the
/// page cannot be loaded.
type TargetFrames = HashMap<u32, Option<(PageFrame, PageSize)>>;

/// PDFium is initialised once per process. Every engine shares this instance.
static PDFIUM: OnceLock<Pdfium> = OnceLock::new();
/// Serialises binding, so two engines created at the same time bind the library once.
static BIND: Mutex<()> = Mutex::new(());
/// Held while a document loads. PDFium keeps one last error per process, which
/// `pdfium-render` reads in a second call after a failed load; without this lock, another
/// engine failing in between could hand its error (say a format error for a wrong
/// password) to this one.
static LOAD: Mutex<()> = Mutex::new(());

/// [`PdfEngine`] backed by PDFium.
///
/// PDFium is not thread safe. `pdfium-render` (feature `thread_safe`) serialises every call
/// behind one lock, so an engine can be moved to a render worker thread.
pub struct PdfiumEngine {
    pdfium: &'static Pdfium,
    documents: HashMap<DocumentId, PdfDocument<'static>>,
    next_id: u64,
    /// Annotations the app hid ([`PdfEngine::hide_annotations`]) by document and page:
    /// their positions in `/Annots`. Only those PDFium showed before.
    hidden: HashMap<(DocumentId, u32), BTreeSet<u32>>,
    /// The annotations of each page as they were before PDFium first drew the page:
    /// drawing gives an annotation without appearance one in memory and changes its
    /// `/Rect` (a note to its symbol, ink to its strokes) and the color PDFium reports.
    /// Read before the first tile of a page, so the same file always reads the same.
    originals: Mutex<Originals>,
}

/// The annotations kept per page ([`PdfiumEngine::originals`]), how much each document
/// keeps in bytes ([`PdfAnnotation::weight`]) and the pages drawn already.
#[derive(Default)]
struct Originals {
    pages: HashMap<(DocumentId, u32), Arc<Vec<PdfAnnotation>>>,
    kept: HashMap<DocumentId, usize>,
    drawn: BTreeSet<(DocumentId, u32)>,
}

impl PdfiumEngine {
    /// Loads PDFium from `library`, the full path of the library file
    /// (in the app `pdfium.framework/pdfium`, in tests `libpdfium.dylib` or `libpdfium.so`).
    ///
    /// The library is bound once per process. Later engines check that `library` exists
    /// and reuse the bound library.
    pub fn new(library: &Path) -> Result<Self, EngineError> {
        if !library.is_file() {
            return Err(EngineError::LibraryNotFound(format!(
                "{} is not a file",
                library.display()
            )));
        }
        let _guard = BIND
            .lock()
            .map_err(|_| EngineError::Engine("PDFium binding lock poisoned".into()))?;
        let pdfium = match PDFIUM.get() {
            Some(pdfium) => pdfium,
            None => {
                let bindings = Pdfium::bind_to_library(library).map_err(|err| {
                    EngineError::LibraryNotFound(format!("{}: {err}", library.display()))
                })?;
                PDFIUM.get_or_init(|| Pdfium::new(bindings))
            }
        };
        Ok(Self {
            pdfium,
            documents: HashMap::new(),
            next_id: 1,
            hidden: HashMap::new(),
            originals: Mutex::new(Originals::default()),
        })
    }

    fn insert(&mut self, document: PdfDocument<'static>) -> DocumentId {
        let id = DocumentId(self.next_id);
        self.next_id += 1;
        self.documents.insert(id, document);
        id
    }

    /// The annotations of `page` (index `index`) as they were before PDFium first drew it:
    /// kept from the first call, read now if none are kept. A document keeps at most
    /// [`MAX_KEPT_BYTES`]; a page beyond is read each time, after its first tile with what
    /// drawing changed.
    fn annotations_of(
        &self,
        document: DocumentId,
        index: u32,
        page: &PdfPage,
    ) -> Arc<Vec<PdfAnnotation>> {
        let mut originals = self.lock_originals();
        if let Some(kept) = originals.pages.get(&(document, index)) {
            return Arc::clone(kept);
        }
        let list = Arc::new(crate::raw::annotations(page));
        let weight: usize = list.iter().map(PdfAnnotation::weight).sum();
        let kept = originals.kept.entry(document).or_default();
        if *kept + weight <= MAX_KEPT_BYTES {
            *kept += weight;
            originals.pages.insert((document, index), Arc::clone(&list));
        }
        list
    }

    /// Keeps the annotations of `page` before PDFium draws it for the first time; once per
    /// page, so a page beyond [`MAX_KEPT_BYTES`] is not read again for every tile.
    fn before_drawing(&self, document: DocumentId, index: u32, page: &PdfPage) {
        if self.lock_originals().drawn.contains(&(document, index)) {
            return;
        }
        self.annotations_of(document, index, page);
        self.lock_originals().drawn.insert((document, index));
    }

    fn lock_originals(&self) -> std::sync::MutexGuard<'_, Originals> {
        self.originals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn document(&self, document: DocumentId) -> Result<&PdfDocument<'static>, EngineError> {
        self.documents
            .get(&document)
            .ok_or(EngineError::UnknownDocument)
    }

    fn page(&self, document: DocumentId, page: u32) -> Result<PdfPage<'static>, EngineError> {
        let pages = self.document(document)?.pages();
        let count = u32::try_from(pages.len()).unwrap_or(0);
        if page >= count {
            return Err(EngineError::PageOutOfRange);
        }
        let index = i32::try_from(page).map_err(|_| EngineError::PageOutOfRange)?;
        pages.get(index).map_err(engine_error)
    }

    /// Target of a link, `None` for actions the app does not follow (other files, programs,
    /// scripts), for an empty address and for a target page beyond the document.
    ///
    /// The action decides first: PDFium also reports a destination for a link to another
    /// file (`/GoToR`), which would otherwise jump inside this document.
    fn link_target(
        &self,
        document: DocumentId,
        link: &PdfLink,
        pages: u32,
        frames: &mut TargetFrames,
    ) -> Option<LinkTarget> {
        match link.action() {
            Some(PdfAction::LocalDestination(action)) => {
                self.page_target(document, &action.destination().ok()?, pages, frames)
            }
            Some(PdfAction::Uri(action)) => {
                let uri = action.uri().ok()?;
                let uri = uri.trim();
                (!uri.is_empty() && uri.len() <= MAX_URI_BYTES)
                    .then(|| LinkTarget::Uri(uri.to_owned()))
            }
            Some(_) => None,
            None => self.page_target(document, &link.destination()?, pages, frames),
        }
    }

    /// Page and top left point of a destination in the document (see [`LinkTarget::Page`]).
    ///
    /// The zoom of the destination is never used: the zoom the reader chose stays. `frames`
    /// keeps the frame of each target page, so a page is loaded once per call.
    fn page_target(
        &self,
        document: DocumentId,
        destination: &PdfDestination,
        pages: u32,
        frames: &mut TargetFrames,
    ) -> Option<LinkTarget> {
        let page = u32::try_from(destination.page_index().ok()?).ok()?;
        if page >= pages {
            return None;
        }
        let no_point = LinkTarget::Page {
            page,
            left: None,
            top: None,
        };
        let Some(view) = destination_view(destination) else {
            // No point to place: the target page need not be loaded.
            return Some(no_point);
        };
        let frame = frames
            .entry(page)
            .or_insert_with(|| {
                self.page(document, page).ok().map(|target| {
                    let size = PageSize {
                        width: target.width().value,
                        height: target.height().value,
                    };
                    (frame_of(&target), size)
                })
            })
            .as_ref();
        let Some((frame, size)) = frame else {
            return Some(no_point);
        };
        let (left, top) = match view {
            DestinationView::Point { x, y } => frame.anchor(x, y, *size),
            DestinationView::Rect(rect) => {
                // Top left of the displayed rectangle: on a turned page another corner of
                // the PDF rectangle.
                let shown = frame.rect_to_display(&rect);
                let on_page = |v: f32, max: f32| v.is_finite().then(|| v.clamp(0.0, max));
                (
                    on_page(shown.left, size.width),
                    on_page(shown.top, size.height),
                )
            }
        };
        Some(LinkTarget::Page { page, left, top })
    }
}

impl PdfEngine for PdfiumEngine {
    fn open_file(
        &mut self,
        path: &Path,
        password: Option<&str>,
    ) -> Result<DocumentId, EngineError> {
        let document = {
            let _guard = lock_load();
            self.pdfium.load_pdf_from_file(path, password)
        }
        .map_err(open_error)?;
        Ok(self.insert(document))
    }

    fn open_bytes(
        &mut self,
        bytes: Vec<u8>,
        password: Option<&str>,
    ) -> Result<DocumentId, EngineError> {
        let document = {
            let _guard = lock_load();
            self.pdfium.load_pdf_from_byte_vec(bytes, password)
        }
        .map_err(open_error)?;
        Ok(self.insert(document))
    }

    fn close(&mut self, document: DocumentId) -> Result<(), EngineError> {
        self.hidden.retain(|(doc, _), _| *doc != document);
        let mut originals = self.lock_originals();
        originals.pages.retain(|(doc, _), _| *doc != document);
        originals.drawn.retain(|(doc, _)| *doc != document);
        originals.kept.remove(&document);
        drop(originals);
        self.documents
            .remove(&document)
            .map(drop)
            .ok_or(EngineError::UnknownDocument)
    }

    fn page_annotations(
        &self,
        document: DocumentId,
        page: u32,
    ) -> Result<Vec<PdfAnnotation>, EngineError> {
        let loaded = self.page(document, page)?;
        let mut list = Vec::clone(&self.annotations_of(document, page, &loaded));
        if let Some(hidden) = self.hidden.get(&(document, page)) {
            // Hidden by the app, not by the PDF.
            for annotation in &mut list {
                if hidden.contains(&annotation.index) {
                    annotation.hidden = false;
                }
            }
        }
        Ok(list)
    }

    fn hide_annotations(
        &mut self,
        document: DocumentId,
        page: u32,
        indexes: &[u32],
    ) -> Result<(), EngineError> {
        let hidden = crate::raw::hide(&self.page(document, page)?, indexes);
        if !hidden.is_empty() {
            self.hidden
                .entry((document, page))
                .or_default()
                .extend(hidden);
        }
        Ok(())
    }

    fn file_id(&self, document: DocumentId) -> Result<Option<Vec<u8>>, EngineError> {
        Ok(crate::raw::file_id(self.document(document)?))
    }

    fn info_text(&self, document: DocumentId, key: &str) -> Result<Option<String>, EngineError> {
        Ok(crate::raw::info_text(self.document(document)?, key))
    }

    fn copy_allowed(&self, document: DocumentId) -> Result<bool, EngineError> {
        Ok(crate::raw::copy_allowed(self.document(document)?))
    }

    fn page_count(&self, document: DocumentId) -> Result<u32, EngineError> {
        let len = self.document(document)?.pages().len();
        u32::try_from(len).map_err(|_| EngineError::Engine(format!("page count {len}")))
    }

    fn page_size(&self, document: DocumentId, page: u32) -> Result<PageSize, EngineError> {
        let page = self.page(document, page)?;
        Ok(PageSize {
            width: page.width().value,
            height: page.height().value,
        })
    }

    fn render_tile(
        &self,
        document: DocumentId,
        request: &TileRequest,
    ) -> Result<Tile, EngineError> {
        check_tile(request)?;
        let page = self.page(document, request.page)?;
        // Before PDFium draws the page for the first time and changes its annotations.
        self.before_drawing(document, request.page, &page);
        let (width, height) = (request.width, request.height);
        let mut tile = Tile {
            width,
            height,
            rgba: vec![255; width as usize * height as usize * 4],
        };

        // Size of the whole page in pixels at this scale. It stays below i32::MAX:
        // page sizes are limited to 14400 points and the scale to 64.
        let page_width = (page.width().value * request.scale).round() as i64;
        let page_height = (page.height().value * request.scale).round() as i64;
        let (x, y) = (i64::from(request.x), i64::from(request.y));
        if page_width <= 0 || page_height <= 0 || x >= page_width || y >= page_height {
            // Entirely outside the page: white.
            return Ok(tile);
        }

        let to_pixels = |v: i64| {
            i32::try_from(v).map_err(|_| EngineError::InvalidTile(format!("{v} px too large")))
        };
        let mut bitmap = PdfBitmap::empty(
            to_pixels(width.into())?,
            to_pixels(height.into())?,
            PdfBitmapFormat::BGRA,
        )
        .map_err(engine_error)?;
        let config = PdfRenderConfig::new()
            .set_format(PdfBitmapFormat::BGRA)
            .set_target_size(to_pixels(page_width)?, to_pixels(page_height)?)
            .set_origin(to_pixels(-x)?, to_pixels(-y)?)
            .render_annotations(true)
            .render_form_data(true)
            .clear_before_rendering(true)
            .set_clear_color(PdfColor::WHITE);
        page.render_into_bitmap_with_config(&mut bitmap, &config)
            .map_err(engine_error)?;
        let rgba = bitmap.as_rgba_bytes();
        if rgba.len() != tile.rgba.len() {
            return Err(EngineError::Engine(format!(
                "bitmap has {} bytes, expected {}",
                rgba.len(),
                tile.rgba.len()
            )));
        }

        // Copy the pixels that lie on the page. The rest stays white: PDFium clears only
        // the page area of the bitmap.
        let row_bytes = width as usize * 4;
        let visible_columns = (page_width - x).min(i64::from(width)) as usize;
        let visible_rows = (page_height - y).min(i64::from(height)) as usize;
        for row in 0..visible_rows {
            let start = row * row_bytes;
            let end = start + visible_columns * 4;
            tile.rgba[start..end].copy_from_slice(&rgba[start..end]);
        }
        Ok(tile)
    }

    fn image_rects(&self, document: DocumentId, page: u32) -> Result<Vec<Rect>, EngineError> {
        let page = self.page(document, page)?;
        let frame = frame_of(&page);
        let size = PageSize {
            width: page.width().value,
            height: page.height().value,
        };
        let display = |r: &PdfRect| clip_to_page(frame.rect_to_display(r), size);
        let mut boxes = Vec::new();
        for object in page.objects().iter() {
            if boxes.len() >= MAX_IMAGE_BOXES {
                break;
            }
            collect_images(&object, &mut Vec::new(), &display, &mut boxes);
        }
        Ok(boxes)
    }

    fn page_links(&self, document: DocumentId, page: u32) -> Result<Vec<PageLink>, EngineError> {
        let pages = self.page_count(document)?;
        let page = self.page(document, page)?;
        let frame = frame_of(&page);
        let size = PageSize {
            width: page.width().value,
            height: page.height().value,
        };
        let mut links = Vec::new();
        let mut frames = TargetFrames::new();
        for link in page.links().iter().take(MAX_PAGE_LINKS) {
            let Some(rect) = link
                .rect()
                .ok()
                .and_then(|r| clip_to_page(frame.rect_to_display(&r), size))
            else {
                continue;
            };
            if let Some(target) = self.link_target(document, &link, pages, &mut frames) {
                links.push(PageLink { rect, target });
            }
        }
        Ok(links)
    }

    fn outline(&self, document: DocumentId) -> Result<Vec<OutlineEntry>, EngineError> {
        let count = self.page_count(document)?;
        let mut frames: HashMap<u32, Option<PageFrame>> = HashMap::new();
        let mut entries = Vec::new();
        // Depth first: the stack holds the next bookmark of every open level, the deepest last.
        let mut stack: Vec<(PdfBookmark, u32)> = self
            .document(document)?
            .bookmarks()
            .root()
            .map(|root| (root, 0))
            .into_iter()
            .collect();
        while let Some((bookmark, level)) = stack.pop() {
            if entries.len() >= MAX_OUTLINE_ENTRIES {
                break;
            }
            if let Some(sibling) = bookmark.next_sibling() {
                stack.push((sibling, level));
            }
            if level + 1 < MAX_OUTLINE_DEPTH
                && let Some(child) = bookmark.first_child()
            {
                stack.push((child, level + 1));
            }
            let target = bookmark_target(&bookmark).and_then(|(page, y)| {
                let page = u32::try_from(page).ok().filter(|p| *p < count)?;
                // The page is loaded only for a top edge, once per page.
                let top = y.and_then(|y| {
                    frames
                        .entry(page)
                        .or_insert_with(|| self.page(document, page).ok().map(|p| frame_of(&p)))
                        .as_ref()?
                        .top(y)
                });
                Some(OutlineTarget { page, top })
            });
            entries.push(OutlineEntry {
                title: bookmark.title().unwrap_or_default().trim().to_string(),
                level,
                target,
            });
        }
        Ok(entries)
    }

    fn page_text(&self, document: DocumentId, page: u32) -> Result<PageText, EngineError> {
        let page = self.page(document, page)?;
        let frame = frame_of(&page);
        let text = page.text().map_err(engine_error)?;
        let chars = text
            .chars()
            .iter()
            .map(|c| {
                let generated = c.is_generated().unwrap_or(false);
                let bounds = if generated {
                    None
                } else {
                    c.loose_bounds().ok().map(|r| frame.rect_to_display(&r))
                };
                TextChar {
                    ch: c.unicode_char().unwrap_or(char::REPLACEMENT_CHARACTER),
                    bounds,
                    generated,
                }
            })
            .collect();
        Ok(PageText { chars, frame })
    }

    fn search_page(
        &self,
        document: DocumentId,
        page: u32,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<SearchHit>, EngineError> {
        if query.is_empty() {
            // PDFium rejects an empty query; check document and page like any other call.
            self.page(document, page)?;
            return Ok(Vec::new());
        }
        let page_index = page;
        let page = self.page(document, page)?;
        let frame = frame_of(&page);
        let text = page.text().map_err(engine_error)?;
        let search = text
            .search(
                query,
                &PdfSearchOptions::new()
                    .match_case(options.match_case)
                    .match_whole_word(options.whole_word),
            )
            .map_err(engine_error)?;

        let mut chars: Option<Vec<PageChar>> = None;
        let mut cursor = 0;
        let mut hits = Vec::new();
        while let Some(segments) = search.find_next() {
            let boxes: Vec<PdfRect> = segments.iter().map(|s| s.bounds()).collect();
            let chars = chars.get_or_insert_with(|| page_chars(&text));
            let found = matched_chars(&boxes, chars, query, options.match_case, cursor)
                .or_else(|| hit_chars(&boxes, chars));
            let Some((char_start, char_count)) = found else {
                // No drawn character lies in the hit boxes: no usable range, skip the hit.
                continue;
            };
            cursor = char_start as usize + 1;
            hits.push(SearchHit {
                page: page_index,
                char_start,
                char_count,
                rects: boxes.iter().map(|r| frame.rect_to_display(r)).collect(),
            });
        }
        Ok(hits)
    }
}

/// Validates size and scale of a tile request.
fn check_tile(request: &TileRequest) -> Result<(), EngineError> {
    for (name, edge) in [("width", request.width), ("height", request.height)] {
        if !(1..=MAX_TILE_EDGE).contains(&edge) {
            return Err(EngineError::InvalidTile(format!(
                "{name} {edge} not in 1..={MAX_TILE_EDGE}"
            )));
        }
    }
    let scale = request.scale;
    if !scale.is_finite() || scale <= 0.0 || scale > MAX_SCALE {
        return Err(EngineError::InvalidTile(format!(
            "scale {scale} not in (0, {MAX_SCALE}]"
        )));
    }
    Ok(())
}

/// Adds the boxes of the images in `object` to `boxes`, mapped by `display` from PDF page
/// space to the displayed page; boxes `display` drops (outside the page) do not count.
///
/// Objects inside a form XObject report their bounds in the space of the form. `forms`
/// holds the matrices of the enclosing forms, outermost first; they map the corners into
/// page space. Objects whose bounds PDFium cannot tell are skipped, and at most
/// [`MAX_IMAGE_BOXES`] on the page are collected.
fn collect_images(
    object: &PdfPageObject,
    forms: &mut Vec<PdfMatrix>,
    display: &dyn Fn(&PdfRect) -> Option<Rect>,
    boxes: &mut Vec<Rect>,
) {
    if boxes.len() >= MAX_IMAGE_BOXES {
        return;
    }
    match object.object_type() {
        PdfPageObjectType::Image => {
            if let Ok(bounds) = object.bounds() {
                let quad = forms
                    .iter()
                    .rev()
                    .fold(bounds, |quad, matrix| quad.transform(*matrix));
                boxes.extend(display(&quad.to_rect()));
            }
        }
        PdfPageObjectType::XObjectForm if forms.len() < MAX_FORM_DEPTH => {
            let Some(form) = object.as_x_object_form_object() else {
                return;
            };
            let Ok(matrix) = form.matrix() else {
                return;
            };
            forms.push(matrix);
            for child in form.iter() {
                if boxes.len() >= MAX_IMAGE_BOXES {
                    break;
                }
                collect_images(&child, forms, display, boxes);
            }
            forms.pop();
        }
        _ => {}
    }
}

/// Page index and top edge (y in PDF page space, if the target names one) of the target of
/// `bookmark`: its destination, else the destination of a go-to action in the same document.
///
/// An entry whose action leads elsewhere (another file, an embedded file, a web address) has
/// no target: `FPDFBookmark_GetDest` falls back to the destination of such an action too,
/// and its page number would then count in this document.
fn bookmark_target(bookmark: &PdfBookmark) -> Option<(i32, Option<f32>)> {
    let action = bookmark.action();
    if action
        .as_ref()
        .is_some_and(|a| a.action_type() != PdfActionType::GoToDestinationInSameDocument)
    {
        return None;
    }
    if let Some(destination) = bookmark.destination() {
        return destination_target(&destination);
    }
    let action = action?;
    let local = action.as_local_destination_action()?;
    let destination = local.destination().ok()?;
    destination_target(&destination)
}

/// Page index and top edge of a destination (y in PDF page space), the top edge only for
/// views that name one (`/XYZ` with a top, `/FitH`, `/FitBH`; see [`destination_view`]).
fn destination_target(destination: &PdfDestination) -> Option<(i32, Option<f32>)> {
    let page = destination.page_index().ok()?;
    let top = match destination_view(destination) {
        Some(DestinationView::Point { y, .. }) => y,
        _ => None,
    };
    Some((page, top))
}

/// What a destination names to place at the top left of the view, in PDF page space.
/// Outline and links read destinations through it alike.
enum DestinationView {
    /// `x` and `y`, each only if the view gives it: `/XYZ`, `/FitH` and `/FitBH` (y),
    /// `/FitV` and `/FitBV` (x). At least one is set.
    Point { x: Option<f32>, y: Option<f32> },
    /// The rectangle of `/FitR`.
    Rect(PdfRect),
}

/// The point or rectangle of a destination; `None` for views without one (`/Fit`, `/FitB`,
/// unknown or unreadable) and when no coordinate is given. PDFium reports `/FitH null` as
/// a top of 0, the bottom of the page, so 0 counts as no top there. The zoom is never read.
fn destination_view(destination: &PdfDestination) -> Option<DestinationView> {
    let value = |p: Option<pdfium_render::prelude::PdfPoints>| p.map(|p| p.value);
    let (x, y) = match destination.view_settings().ok()? {
        PdfDestinationViewSettings::SpecificCoordinatesAndZoom(x, y, _) => (value(x), value(y)),
        PdfDestinationViewSettings::FitPageHorizontallyToWindow(y)
        | PdfDestinationViewSettings::FitBoundsHorizontallyToWindow(y) => {
            (None, value(y).filter(|y| *y != 0.0))
        }
        PdfDestinationViewSettings::FitPageVerticallyToWindow(x)
        | PdfDestinationViewSettings::FitBoundsVerticallyToWindow(x) => (value(x), None),
        PdfDestinationViewSettings::FitPageToRectangle(rect) => {
            return Some(DestinationView::Rect(rect));
        }
        _ => return None,
    };
    (x.is_some() || y.is_some()).then_some(DestinationView::Point { x, y })
}

/// `rect` clipped to the displayed page, `None` if nothing of it is left.
fn clip_to_page(rect: Rect, page: PageSize) -> Option<Rect> {
    let clipped = Rect {
        left: rect.left.max(0.0),
        top: rect.top.max(0.0),
        right: rect.right.min(page.width),
        bottom: rect.bottom.min(page.height),
    };
    (clipped.width() > 0.0 && clipped.height() > 0.0).then_some(clipped)
}

/// A character of the page for matching search hits: the character and, for drawn
/// characters with a box, the centre of its tight box in PDF page space.
struct PageChar {
    ch: char,
    centre: Option<(f32, f32)>,
}

/// All characters, indexed by PDFium character index.
fn page_chars(text: &PdfPageText) -> Vec<PageChar> {
    text.chars()
        .iter()
        .map(|c| {
            let centre = if c.is_generated().unwrap_or(false) {
                None
            } else {
                c.tight_bounds().ok().map(|r| {
                    (
                        (r.left().value + r.right().value) / 2.0,
                        (r.bottom().value + r.top().value) / 2.0,
                    )
                })
            };
            PageChar {
                ch: c.unicode_char().unwrap_or(char::REPLACEMENT_CHARACTER),
                centre,
            }
        })
        .collect()
}

/// Character range of a search hit, found by matching the query against the page text.
///
/// `pdfium-render` does not expose the start and length PDFium reports for a match, and the
/// characters it lists for the hit boxes include one character too many. PDFium returns hits
/// in text order and builds their boxes from the matched characters. So the range is the
/// first occurrence of `query` at or after `cursor` whose drawn characters all lie in the
/// hit boxes, and every box holds one of them. Occurrences elsewhere on the page, and small
/// text that sorts in between, do not fit the boxes.
fn matched_chars(
    boxes: &[PdfRect],
    chars: &[PageChar],
    query: &str,
    match_case: bool,
    cursor: usize,
) -> Option<(u32, u32)> {
    let same = |a: char, b: char| a == b || (!match_case && a.to_lowercase().eq(b.to_lowercase()));
    let query: Vec<char> = query.chars().collect();
    let count = query.len();
    if count == 0 || count > chars.len() {
        return None;
    }
    let fits = |range: &[PageChar]| {
        let centres: Vec<(f32, f32)> = range.iter().filter_map(|c| c.centre).collect();
        !centres.is_empty()
            && centres.iter().all(|c| boxes.iter().any(|r| inside(r, *c)))
            && boxes.iter().all(|r| centres.iter().any(|c| inside(r, *c)))
    };
    let start = (cursor..=chars.len() - count).find(|&start| {
        let range = &chars[start..start + count];
        range.iter().zip(&query).all(|(c, q)| same(c.ch, *q)) && fits(range)
    })?;
    Some((u32::try_from(start).ok()?, u32::try_from(count).ok()?))
}

fn inside(r: &PdfRect, (x, y): (f32, f32)) -> bool {
    x >= r.left().value - HIT_TOLERANCE
        && x <= r.right().value + HIT_TOLERANCE
        && y >= r.bottom().value - HIT_TOLERANCE
        && y <= r.top().value + HIT_TOLERANCE
}

/// Fallback for [`matched_chars`], for matches whose text differs from the query (PDFium
/// matches a space against a line break, for example). The range is rebuilt from the boxes:
///
/// - start: the first drawn character whose centre lies in the first box,
/// - then every following character as long as it is generated (a space or line break
///   between runs) or its centre lies in one of the boxes,
/// - trailing generated characters are not part of the match.
///
/// Counting on from the start, instead of taking every character inside the boxes, keeps
/// unrelated text that happens to lie inside a box (a small label over a large heading)
/// out of the range.
fn hit_chars(boxes: &[PdfRect], chars: &[PageChar]) -> Option<(u32, u32)> {
    let first_box = boxes.first()?;
    let in_boxes = |c: (f32, f32)| boxes.iter().any(|r| inside(r, c));
    let first = chars
        .iter()
        .position(|c| c.centre.is_some_and(|c| inside(first_box, c)))?;
    let mut last = first;
    for (index, c) in chars.iter().enumerate().skip(first + 1) {
        match c.centre {
            None => {}
            Some(c) if in_boxes(c) => last = index,
            Some(_) => break,
        }
    }
    Some((
        u32::try_from(first).ok()?,
        u32::try_from(last - first + 1).ok()?,
    ))
}

/// The frame of a page: visible box and rotation, read from PDFium.
fn frame_of(page: &PdfPage) -> PageFrame {
    // `bounding()` is FPDF_GetPageBoundingBox: the crop box clipped to the media box,
    // including boxes inherited from the page tree, unrotated. `crop()` and `media()` read
    // only the page dictionary itself.
    let boundaries = page.boundaries();
    let rect = boundaries
        .bounding()
        .or_else(|_| boundaries.media())
        .map(|b| b.bounds)
        .unwrap_or_else(|_| {
            let (w, h) = (page.width().value, page.height().value);
            match page.rotation() {
                Ok(PdfPageRenderRotation::Degrees90 | PdfPageRenderRotation::Degrees270) => {
                    PdfRect::new_from_values(0.0, 0.0, w, h)
                }
                _ => PdfRect::new_from_values(0.0, 0.0, h, w),
            }
        });
    PageFrame {
        origin_x: rect.left().value,
        origin_y: rect.bottom().value,
        width: rect.right().value - rect.left().value,
        height: rect.top().value - rect.bottom().value,
        rotation: match page.rotation() {
            Ok(PdfPageRenderRotation::Degrees90) => 90,
            Ok(PdfPageRenderRotation::Degrees180) => 180,
            Ok(PdfPageRenderRotation::Degrees270) => 270,
            _ => 0,
        },
    }
}

/// What the engine needs of a [`PageFrame`] beyond mapping points.
impl PageFrame {
    /// Displayed point for the coordinates `x` and `y` of a destination in PDF page space,
    /// each axis on the page. Only the displayed axes a coordinate is given for are set:
    /// upright and upside down `x` gives `left` and `y` gives `top`, turned by 90 or 270
    /// degrees the other way round.
    pub(crate) fn anchor(
        &self,
        x: Option<f32>,
        y: Option<f32>,
        size: PageSize,
    ) -> (Option<f32>, Option<f32>) {
        let (x, y) = (x.filter(|v| v.is_finite()), y.filter(|v| v.is_finite()));
        // A missing coordinate is the left or top edge of the box; its axis is not set.
        let (left, top) = self.to_display(
            x.unwrap_or(self.origin_x),
            y.unwrap_or(self.origin_y + self.height),
        );
        let turned = matches!(self.rotation, 90 | 270);
        let (for_left, for_top) = if turned { (y, x) } else { (x, y) };
        (
            for_left.map(|_| left.clamp(0.0, size.width)),
            for_top.map(|_| top.clamp(0.0, size.height)),
        )
    }

    /// The displayed y of `y` in PDF page space, clamped to the page; `None` on a page turned
    /// by 90 or 270 degrees, where a PDF y is a displayed x and names no top edge.
    pub(crate) fn top(&self, y: f32) -> Option<f32> {
        if !y.is_finite() || matches!(self.rotation, 90 | 270) {
            return None;
        }
        let (_, top) = self.to_display(self.origin_x, y);
        Some(top.clamp(0.0, self.height.max(0.0)))
    }

    pub(crate) fn rect_to_display(&self, r: &PdfRect) -> Rect {
        let (ax, ay) = self.to_display(r.left().value, r.bottom().value);
        let (bx, by) = self.to_display(r.right().value, r.top().value);
        Rect {
            left: ax.min(bx),
            top: ay.min(by),
            right: ax.max(bx),
            bottom: ay.max(by),
        }
    }
}

/// Takes [`LOAD`]. The lock guards no data, so a poisoned one is taken all the same.
fn lock_load() -> std::sync::MutexGuard<'static, ()> {
    LOAD.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Maps an error of a load function.
fn open_error(err: PdfiumError) -> EngineError {
    match err {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FileError) => {
            EngineError::FileNotFound
        }
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => {
            EngineError::InvalidPdf
        }
        PdfiumError::PdfiumLibraryInternalError(
            PdfiumInternalError::PasswordError | PdfiumInternalError::SecurityError,
        ) => EngineError::Password,
        PdfiumError::IoError(_) => EngineError::FileNotFound,
        other => engine_error(other),
    }
}

fn engine_error(err: PdfiumError) -> EngineError {
    EngineError::Engine(err.to_string())
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::path::PathBuf;

    use pdfium_render::prelude::{PdfPageObjectsCommon, PdfPagePaperSize, PdfPoints};

    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    /// Folder with the PDFium library: `AMISCARA_PDFIUM_DIR`, else the package that
    /// `scripts/fetch-pdfium.sh` unpacks for this platform.
    fn library_dir() -> Result<PathBuf, Box<dyn Error>> {
        if let Some(dir) = std::env::var_os("AMISCARA_PDFIUM_DIR") {
            return Ok(PathBuf::from(dir));
        }
        let package = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", _) => "mac-univ",
            ("linux", "aarch64") => "linux-arm64",
            ("linux", "x86_64") => "linux-x64",
            (os, arch) => return Err(format!("no PDFium package for {os}/{arch}").into()),
        };
        Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor")
            .join(format!("pdfium-{package}"))
            .join("lib"))
    }

    fn engine() -> Result<PdfiumEngine, Box<dyn Error>> {
        let library = Pdfium::pdfium_platform_library_name_at_path(&library_dir()?);
        if !library.is_file() {
            return Err(format!(
                "PDFium missing at {}: run scripts/fetch-pdfium.sh or set AMISCARA_PDFIUM_DIR",
                library.display()
            )
            .into());
        }
        Ok(PdfiumEngine::new(&library)?)
    }

    /// Test PDF: page 1 "Hallo Welt" (Helvetica 24, A4), page 2 "Welt",
    /// page 3 like page 1 with `/Rotate 90`.
    fn sample_pdf(engine: &PdfiumEngine) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut document = engine.pdfium.create_new_pdf()?;
        let font = document.fonts_mut().helvetica();
        for (text, rotation) in [
            ("Hallo Welt", PdfPageRenderRotation::None),
            ("Welt", PdfPageRenderRotation::None),
            ("Hallo Welt", PdfPageRenderRotation::Degrees90),
        ] {
            let mut page = document
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())?;
            page.objects_mut().create_text_object(
                PdfPoints::new(72.0),
                PdfPoints::new(700.0),
                text,
                font,
                PdfPoints::new(24.0),
            )?;
            page.set_rotation(rotation);
        }
        Ok(document.save_to_bytes()?)
    }

    fn open_sample() -> Result<(PdfiumEngine, DocumentId), Box<dyn Error>> {
        let mut engine = engine()?;
        let bytes = sample_pdf(&engine)?;
        let id = engine.open_bytes(bytes, None)?;
        Ok((engine, id))
    }

    fn full_page(
        engine: &PdfiumEngine,
        id: DocumentId,
        page: u32,
        scale: f32,
    ) -> Result<Tile, Box<dyn Error>> {
        let size = engine.page_size(id, page)?;
        Ok(engine.render_tile(
            id,
            &TileRequest {
                page,
                x: 0,
                y: 0,
                width: (size.width * scale).round() as u32,
                height: (size.height * scale).round() as u32,
                scale,
            },
        )?)
    }

    fn pixel(tile: &Tile, x: u32, y: u32) -> &[u8] {
        let start = (y as usize * tile.width as usize + x as usize) * 4;
        &tile.rgba[start..start + 4]
    }

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.5, "{a} != {b}");
    }

    #[test]
    fn opens_and_reports_pages() -> TestResult {
        let (engine, id) = open_sample()?;
        assert_eq!(engine.page_count(id)?, 3);
        let a4 = engine.page_size(id, 0)?;
        assert_close(a4.width, 595.0);
        assert_close(a4.height, 842.0);
        let rotated = engine.page_size(id, 2)?;
        assert_close(rotated.width, a4.height);
        assert_close(rotated.height, a4.width);
        Ok(())
    }

    #[test]
    fn opens_file() -> TestResult {
        let mut engine = engine()?;
        let bytes = sample_pdf(&engine)?;
        let dir = std::env::temp_dir().join(format!("annotate-engine-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("sample.pdf");
        std::fs::write(&path, bytes)?;
        let id = engine.open_file(&path, None)?;
        let count = engine.page_count(id)?;
        engine.close(id)?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(count, 3);
        Ok(())
    }

    /// Test PDF from `tests/fixtures` (see the README there).
    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    /// Pixel (50, 50) lies in the black left half of every fixture.
    fn assert_fixture_page(engine: &PdfiumEngine, id: DocumentId) -> TestResult {
        assert_eq!(engine.page_count(id)?, 1);
        let tile = full_page(engine, id, 0, 1.0)?;
        let dark = pixel(&tile, 50, 50);
        assert!(dark[..3].iter().all(|&c| c < 32), "not dark: {dark:?}");
        Ok(())
    }

    #[test]
    fn reads_document_id_and_info_text() -> TestResult {
        let mut engine = engine()?;
        let id = engine.open_bytes(std::fs::read(fixture("ids.pdf"))?, None)?;
        // The first part of `/ID`, a zero byte inside included, without the second part.
        assert_eq!(
            engine.file_id(id)?,
            Some(vec![0xa1, 0xb2, 0xc3, 0xd4, 0x00, 0xe5, 0xf6])
        );
        assert_eq!(
            engine.info_text(id, "AmiscaraDocID")?.as_deref(),
            Some("urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b")
        );
        // UTF-16 text with a byte order mark.
        assert_eq!(engine.info_text(id, "Title")?.as_deref(), Some("Über"));
        assert_eq!(engine.info_text(id, "Author")?, None);
        assert_eq!(engine.info_text(id, "Amiscara\0DocID")?, None);
        engine.close(id)?;

        // Without `/ID` and without an info dictionary.
        let plain = engine.open_bytes(std::fs::read(fixture("plain.pdf"))?, None)?;
        assert_eq!(engine.file_id(plain)?, None);
        assert_eq!(engine.info_text(plain, "AmiscaraDocID")?, None);
        engine.close(plain)?;
        assert_eq!(engine.file_id(plain), Err(EngineError::UnknownDocument));
        assert_eq!(
            engine.info_text(plain, "Title"),
            Err(EngineError::UnknownDocument)
        );

        Ok(())
    }

    #[test]
    fn opens_encrypted_documents() -> TestResult {
        let mut engine = engine()?;
        for (name, password) in [("aes256.pdf", "geheim"), ("rc4-128.pdf", "Schlüssel")] {
            let bytes = std::fs::read(fixture(name))?;
            for wrong in [None, Some("falsch")] {
                let result = engine.open_bytes(bytes.clone(), wrong);
                assert!(
                    matches!(result, Err(EngineError::Password)),
                    "{name} with {wrong:?}: {result:?}"
                );
            }
            let id = engine.open_bytes(bytes, Some(password))?;
            assert_fixture_page(&engine, id)?;
            engine.close(id)?;
        }

        // Only restricted rights: opens without a password.
        let id = engine.open_bytes(std::fs::read(fixture("owner-only.pdf"))?, None)?;
        assert_fixture_page(&engine, id)?;
        engine.close(id)?;

        // From a file: the password goes the same way.
        let path = fixture("aes256.pdf");
        assert!(matches!(
            engine.open_file(&path, None),
            Err(EngineError::Password)
        ));
        let id = engine.open_file(&path, Some("geheim"))?;
        assert_fixture_page(&engine, id)?;
        engine.close(id)?;
        Ok(())
    }

    #[test]
    fn reads_the_right_to_copy() -> TestResult {
        let mut engine = engine()?;
        for (name, password) in [
            ("plain.pdf", None),
            ("aes256.pdf", Some("geheim")),
            ("rc4-128.pdf", Some("Schlüssel")),
            // The owner password grants every right.
            ("annots-locked.pdf", Some("besitzer")),
            ("copy-locked.pdf", Some("besitzer")),
        ] {
            let id = engine.open_bytes(std::fs::read(fixture(name))?, password)?;
            assert!(engine.copy_allowed(id)?, "{name}");
            engine.close(id)?;
        }
        // Copying denied; `annots-locked.pdf` still allows extraction for accessibility
        // (bit 10), which must not count.
        for name in ["owner-only.pdf", "annots-locked.pdf"] {
            let id = engine.open_bytes(std::fs::read(fixture(name))?, None)?;
            assert!(!engine.copy_allowed(id)?, "{name}");
            engine.close(id)?;
            assert_eq!(engine.copy_allowed(id), Err(EngineError::UnknownDocument));
        }
        // The user password opens the document but keeps copying denied.
        let id = engine.open_bytes(std::fs::read(fixture("copy-locked.pdf"))?, Some("geheim"))?;
        assert!(!engine.copy_allowed(id)?);
        engine.close(id)?;
        Ok(())
    }

    /// PDFium keeps one last error per process. Engines on several threads that fail to open
    /// at the same time each get their own error, not the one of another thread.
    #[test]
    fn open_errors_do_not_mix_across_threads() -> TestResult {
        let path = fixture("aes256.pdf");
        let encrypted = std::fs::read(&path)?;
        let workers: Vec<_> = (0..4)
            .map(|worker| {
                let (path, encrypted) = (path.clone(), encrypted.clone());
                std::thread::spawn(move || -> Result<(), String> {
                    let mut engine = engine().map_err(|err| err.to_string())?;
                    for round in 0..300 {
                        let wrong = Some("falsch");
                        let (result, expected) = match (worker + round) % 3 {
                            0 => (
                                engine.open_bytes(encrypted.clone(), wrong),
                                EngineError::Password,
                            ),
                            1 => (engine.open_file(&path, wrong), EngineError::Password),
                            _ => (
                                engine.open_bytes(b"no pdf at all".to_vec(), wrong),
                                EngineError::InvalidPdf,
                            ),
                        };
                        if result != Err(expected.clone()) {
                            return Err(format!(
                                "worker {worker}, round {round}: {result:?} instead of {expected:?}"
                            ));
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        for worker in workers {
            worker.join().map_err(|_| "worker panicked")??;
        }
        Ok(())
    }

    #[test]
    fn neighbouring_tiles_match_full_render() -> TestResult {
        let (engine, id) = open_sample()?;
        let full = full_page(&engine, id, 0, 1.0)?;
        let (top, width, height) = (100, 200, 100);
        for left in [40, 240] {
            let tile = engine.render_tile(
                id,
                &TileRequest {
                    page: 0,
                    x: left,
                    y: top,
                    width,
                    height,
                    scale: 1.0,
                },
            )?;
            assert_eq!((tile.width, tile.height), (width, height));
            assert_eq!(tile.rgba.len(), (width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = pixel(&tile, x, y);
                    let b = pixel(&full, left + x, top + y);
                    for (ca, cb) in a.iter().zip(b) {
                        assert!(
                            ca.abs_diff(*cb) <= 2,
                            "pixel ({}, {}) differs: {a:?} vs {b:?}",
                            left + x,
                            top + y
                        );
                    }
                }
            }
        }
        // The tiles cover the text, so they are not blank.
        assert!(full.rgba.iter().any(|&c| c < 128));
        Ok(())
    }

    #[test]
    fn outside_the_page_is_white() -> TestResult {
        let (engine, id) = open_sample()?;
        let outside = engine.render_tile(
            id,
            &TileRequest {
                page: 0,
                x: 1000,
                y: 2000,
                width: 64,
                height: 32,
                scale: 1.0,
            },
        )?;
        assert!(outside.rgba.iter().all(|&c| c == 255));

        // Half on the page (595 x 842 px): the part beyond the right and bottom edges is white.
        let edge = engine.render_tile(
            id,
            &TileRequest {
                page: 0,
                x: 545,
                y: 792,
                width: 100,
                height: 100,
                scale: 1.0,
            },
        )?;
        for y in 0..100 {
            for x in 0..100 {
                if x >= 50 || y >= 50 {
                    assert_eq!(pixel(&edge, x, y), [255, 255, 255, 255], "({x}, {y})");
                }
            }
        }
        Ok(())
    }

    /// Hand-written one-page PDF: `pages` and `page` are extra entries of the page tree
    /// node and the page, `content` is the content stream. Font /F1 is Helvetica.
    fn raw_pdf(pages: &str, page: &str, content: &str) -> Vec<u8> {
        pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [3 0 R] /Count 1 {pages} >>"),
            format!(
                "<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R {page} >>"
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
            stream("", content),
        ])
    }

    /// A stream object with extra dictionary entries `entries`.
    fn stream(entries: &str, data: &str) -> String {
        format!(
            "<< /Length {} {entries} >>\nstream\n{data}\nendstream",
            data.len() + 1
        )
    }

    /// PDF from its objects, numbered from 1; object 1 is the catalog.
    fn pdf_of(objects: &[String]) -> Vec<u8> {
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
        }
        let xref = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in offsets {
            pdf.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        pdf.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .bytes(),
        );
        pdf
    }

    /// Page of 200 x 100 points with image /Im1 (2 x 2 RGB) and form /Fm1, which draws
    /// /Im1 again. `form_matrix` is the /Matrix of the form, `content` the page content.
    fn image_pdf(form_matrix: &str, form_content: &str, content: &str) -> Vec<u8> {
        image_pdf_on(
            "/MediaBox [0 0 200 100]",
            form_matrix,
            form_content,
            content,
        )
    }

    /// Like [`image_pdf`], `page` are the box and rotation entries of the page.
    fn image_pdf_on(page: &str, form_matrix: &str, form_content: &str, content: &str) -> Vec<u8> {
        pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!(
                "<< /Type /Page /Parent 2 0 R {page} \
                 /Resources << /XObject << /Im1 4 0 R /Fm1 6 0 R >> >> /Contents 5 0 R >>"
            ),
            stream(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB \
                 /BitsPerComponent 8 /Filter /ASCIIHexDecode",
                "FF0000 00FF00 0000FF FFFFFF>",
            ),
            stream("", content),
            stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [0 0 200 100] /Matrix [{form_matrix}] \
                     /Resources << /XObject << /Im1 4 0 R >> >>"
                ),
                form_content,
            ),
        ])
    }

    fn assert_rect(actual: &Rect, expected: [f32; 4]) {
        let values = [actual.left, actual.top, actual.right, actual.bottom];
        assert!(
            values
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() <= 0.5),
            "{actual:?} != {expected:?}"
        );
    }

    #[test]
    fn image_boxes_on_the_page_and_clipped() -> TestResult {
        let mut engine = engine()?;
        let bytes = image_pdf(
            "1 0 0 1 0 0",
            "",
            "q 40 0 0 20 30 50 cm /Im1 Do Q q 40 0 0 20 180 0 cm /Im1 Do Q",
        );
        let id = engine.open_bytes(bytes, None)?;
        let boxes = engine.image_rects(id, 0)?;
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        assert_rect(&boxes[0], [30.0, 30.0, 70.0, 50.0]);
        // Half outside the page: clipped to its right edge.
        assert_rect(&boxes[1], [180.0, 80.0, 200.0, 100.0]);
        Ok(())
    }

    #[test]
    fn image_boxes_inside_a_form_use_its_matrix() -> TestResult {
        let mut engine = engine()?;
        // Form space to page: first the /Matrix (100 to the right), then the scale 0.5.
        let bytes = image_pdf(
            "1 0 0 1 100 0",
            "q 20 0 0 10 0 0 cm /Im1 Do Q",
            "q 0.5 0 0 0.5 0 0 cm /Fm1 Do Q",
        );
        let id = engine.open_bytes(bytes, None)?;
        let boxes = engine.image_rects(id, 0)?;
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        assert_rect(&boxes[0], [50.0, 95.0, 60.0, 100.0]);
        Ok(())
    }

    #[test]
    fn image_boxes_follow_rotation_and_shifted_media_box() -> TestResult {
        let mut engine = engine()?;
        // Media box from (50, 20), rotated by 90 degrees: displayed 100 x 200 points.
        // The image covers x 80..120, y 70..90 in PDF space, so u 30..70 and v 50..70
        // from the box origin, displayed at x = v, y = u.
        let bytes = image_pdf_on(
            "/MediaBox [50 20 250 120] /Rotate 90",
            "1 0 0 1 0 0",
            "",
            "q 40 0 0 20 80 70 cm /Im1 Do Q",
        );
        let id = engine.open_bytes(bytes, None)?;
        let size = engine.page_size(id, 0)?;
        assert_close(size.width, 100.0);
        assert_close(size.height, 200.0);
        let boxes = engine.image_rects(id, 0)?;
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        assert_rect(&boxes[0], [50.0, 30.0, 70.0, 70.0]);
        Ok(())
    }

    #[test]
    fn page_without_images_has_no_image_boxes() -> TestResult {
        let (engine, id) = open_sample()?;
        assert!(engine.image_rects(id, 0)?.is_empty());
        assert_eq!(engine.image_rects(id, 3), Err(EngineError::PageOutOfRange));
        Ok(())
    }

    /// Two pages of 200 x 100 points, the second turned by 90 degrees (displayed 100 x 200).
    /// Page 1 carries the links in `annots` (dictionaries of `/Annots`), page 2 one link with
    /// `/FitH 80` to itself. The catalog names the destination `/kap5` in `/Dests`.
    fn link_pdf(annots: &str) -> Vec<u8> {
        pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R /Dests << /kap5 [4 0 R /XYZ null 30 null] >> >>"
                .to_string(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Annots [{annots}] >>"),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Rotate 90 \
             /Annots [<< /Type /Annot /Subtype /Link /Rect [0 0 50 50] /Dest [4 0 R /FitH 80] >>] >>"
                .to_string(),
        ])
    }

    /// Two pages of 200 x 300 points, the second turned by 90 degrees, with an outline:
    /// "Kapitel 1" (XYZ on page 1) with the child "Abschnitt 1.1" (go-to action, FitH on
    /// page 1), "Kapitel 2" (Fit on page 2), "Gedreht" (XYZ on the turned page 2) and
    /// "Ohne Ziel" without a target, "Andere Datei" leading into another file and
    /// "FitH null" (FitH without a top on page 1).
    fn outline_pdf() -> Vec<u8> {
        pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Rotate 90 >>".to_string(),
            stream("", ""),
            "<< /Type /Outlines /First 7 0 R /Last 13 0 R /Count 7 >>".to_string(),
            "<< /Title (Kapitel 1) /Parent 6 0 R /Next 9 0 R /First 8 0 R /Last 8 0 R /Count 1 \
             /Dest [3 0 R /XYZ 0 250 0] >>"
                .to_string(),
            "<< /Title (Abschnitt 1.1) /Parent 7 0 R /A << /S /GoTo /D [3 0 R /FitH 120] >> >>"
                .to_string(),
            "<< /Title (Kapitel 2) /Parent 6 0 R /Prev 7 0 R /Next 10 0 R /Dest [4 0 R /Fit] >>"
                .to_string(),
            "<< /Title (Gedreht) /Parent 6 0 R /Prev 9 0 R /Next 11 0 R \
             /Dest [4 0 R /XYZ 0 250 0] >>"
                .to_string(),
            "<< /Title (Ohne Ziel) /Parent 6 0 R /Prev 10 0 R /Next 12 0 R >>".to_string(),
            "<< /Title (Andere Datei) /Parent 6 0 R /Prev 11 0 R /Next 13 0 R \
             /A << /S /GoToR /F (andere.pdf) /D [1 /Fit] >> >>"
                .to_string(),
            "<< /Title (FitH null) /Parent 6 0 R /Prev 12 0 R /Dest [3 0 R /FitH null] >>"
                .to_string(),
        ])
    }

    fn link(rect: &str, target: &str) -> String {
        format!("<< /Type /Annot /Subtype /Link /Rect [{rect}] {target} >>")
    }

    #[test]
    fn links_lead_to_pages_and_addresses() -> TestResult {
        let mut engine = engine()?;
        let annots = [
            link("10 80 40 90", "/Dest [3 0 R /XYZ 50 80 0]"),
            link("50 80 80 90", "/A << /S /GoTo /D [4 0 R /Fit] >>"),
            link("90 80 120 90", "/Dest /kap5"),
            link(
                "130 80 160 90",
                "/A << /S /URI /URI (https://example.org/norm) >>",
            ),
            link("170 80 190 90", "/A << /S /Launch /F (calc.exe) >>"),
            link(
                "10 10 40 20",
                "/A << /S /GoToR /F (other.pdf) /D [0 /Fit] >>",
            ),
            link("50 10 80 20", "/Dest [7 /Fit]"),
            link("180 40 220 60", "/A << /S /URI /URI ( ) >>"),
            link("180 0 220 20", "/Dest [4 0 R /FitR 10 20 60 70]"),
        ]
        .join(" ");
        let id = engine.open_bytes(link_pdf(&annots), None)?;
        let links = engine.page_links(id, 0)?;
        let targets: Vec<&LinkTarget> = links.iter().map(|l| &l.target).collect();
        assert_eq!(
            targets,
            [
                &LinkTarget::Page {
                    page: 0,
                    left: Some(50.0),
                    top: Some(20.0)
                },
                &LinkTarget::Page {
                    page: 1,
                    left: None,
                    top: None
                },
                // Turned page: PDF y 30 is the displayed left edge.
                &LinkTarget::Page {
                    page: 1,
                    left: Some(30.0),
                    top: None
                },
                &LinkTarget::Uri("https://example.org/norm".into()),
                // FitR 10 20 60 70 on the turned page: displayed x 20..70, y 10..60.
                &LinkTarget::Page {
                    page: 1,
                    left: Some(20.0),
                    top: Some(10.0)
                },
            ]
        );
        assert_rect(&links[0].rect, [10.0, 10.0, 40.0, 20.0]);
        // Half outside the page: clipped to its right edge.
        assert_rect(&links[4].rect, [180.0, 80.0, 200.0, 100.0]);

        // FitH on the turned page sets only the displayed left edge.
        let turned = engine.page_links(id, 1)?;
        assert_eq!(turned.len(), 1, "{turned:?}");
        assert_eq!(
            turned[0].target,
            LinkTarget::Page {
                page: 1,
                left: Some(80.0),
                top: None
            }
        );
        assert_rect(&turned[0].rect, [0.0, 0.0, 50.0, 50.0]);
        assert_eq!(engine.page_links(id, 2), Err(EngineError::PageOutOfRange));
        Ok(())
    }

    #[test]
    fn outline_lists_entries_depth_first_with_targets() -> TestResult {
        let mut engine = engine()?;
        let id = engine.open_bytes(outline_pdf(), None)?;
        let outline = engine.outline(id)?;
        let target = |page, top| Some(OutlineTarget { page, top });
        let expected = [
            ("Kapitel 1", 0, target(0, Some(50.0))),
            ("Abschnitt 1.1", 1, target(0, Some(180.0))),
            ("Kapitel 2", 0, target(1, None)),
            // A PDF y on a page turned by 90 degrees names no top edge.
            ("Gedreht", 0, target(1, None)),
            ("Ohne Ziel", 0, None),
            // Page 1 of another file is no target in this one.
            ("Andere Datei", 0, None),
            // No top given: the top of the page, not its bottom.
            ("FitH null", 0, target(0, None)),
        ];
        assert_eq!(outline.len(), expected.len(), "{outline:?}");
        for (entry, (title, level, target)) in outline.iter().zip(expected) {
            assert_eq!(entry.title, title);
            assert_eq!(entry.level, level, "{title}");
            match (entry.target, target) {
                (Some(got), Some(want)) => {
                    assert_eq!(got.page, want.page, "{title}");
                    match (got.top, want.top) {
                        (Some(a), Some(b)) => assert_close(a, b),
                        (a, b) => assert_eq!(a, b, "{title}"),
                    }
                }
                (got, want) => assert_eq!(got, want, "{title}"),
            }
        }
        Ok(())
    }

    #[test]
    fn page_without_links_has_none() -> TestResult {
        let (engine, id) = open_sample()?;
        assert!(engine.page_links(id, 0)?.is_empty());
        Ok(())
    }

    #[test]
    fn document_without_outline_has_an_empty_one() -> TestResult {
        let (mut engine, id) = open_sample()?;
        assert!(engine.outline(id)?.is_empty());
        engine.close(id)?;
        assert_eq!(engine.outline(id), Err(EngineError::UnknownDocument));
        Ok(())
    }

    /// Fails unless the box of the first character lies on the page and covers dark pixels
    /// of the rendered page.
    fn assert_first_char_drawn(
        engine: &PdfiumEngine,
        id: DocumentId,
        page: u32,
        expected: char,
    ) -> TestResult {
        let scale = 2.0;
        let text = engine.page_text(id, page)?;
        let first = text.chars.first().ok_or("page without text")?;
        assert_eq!(first.ch, expected);
        assert!(!first.generated);
        let bounds = first.bounds.ok_or("first char has no box")?;
        let size = engine.page_size(id, page)?;
        assert!(
            bounds.left >= 0.0
                && bounds.right <= size.width
                && bounds.top >= 0.0
                && bounds.bottom <= size.height,
            "page {page}: {bounds:?} outside {size:?}"
        );
        let tile = full_page(engine, id, page, scale)?;
        let mut dark = 0;
        let (x0, x1) = ((bounds.left * scale) as u32, (bounds.right * scale) as u32);
        let (y0, y1) = ((bounds.top * scale) as u32, (bounds.bottom * scale) as u32);
        for y in y0..y1.min(tile.height) {
            for x in x0..x1.min(tile.width) {
                if pixel(&tile, x, y)[..3].iter().all(|&c| c < 128) {
                    dark += 1;
                }
            }
        }
        assert!(
            dark > 20,
            "page {page}: only {dark} dark pixels in the box of {expected}"
        );
        Ok(())
    }

    #[test]
    fn char_boxes_cover_the_glyphs() -> TestResult {
        let (engine, id) = open_sample()?;
        for page in [0, 2] {
            assert_eq!(engine.page_text(id, page)?.text(), "Hallo Welt");
            assert_first_char_drawn(&engine, id, page, 'H')?;
        }
        Ok(())
    }

    #[test]
    fn boxes_follow_every_rotation() -> TestResult {
        let mut engine = engine()?;
        let mut document = engine.pdfium.create_new_pdf()?;
        let font = document.fonts_mut().helvetica();
        let rotations = [
            PdfPageRenderRotation::None,
            PdfPageRenderRotation::Degrees90,
            PdfPageRenderRotation::Degrees180,
            PdfPageRenderRotation::Degrees270,
        ];
        for rotation in rotations {
            let mut page = document
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())?;
            page.objects_mut().create_text_object(
                PdfPoints::new(72.0),
                PdfPoints::new(700.0),
                "Hallo Welt",
                font,
                PdfPoints::new(24.0),
            )?;
            page.set_rotation(rotation);
        }
        let id = engine.open_bytes(document.save_to_bytes()?, None)?;
        let upright = engine.page_text(id, 0)?.chars[0]
            .bounds
            .ok_or("H has no box")?;
        let (w, h) = (595.0, 842.0);
        for (page, _) in rotations.iter().enumerate() {
            let page = page as u32;
            assert_first_char_drawn(&engine, id, page, 'H')?;
            let b = engine.page_text(id, page)?.chars[0]
                .bounds
                .ok_or("H has no box")?;
            // Expected box: the upright box turned clockwise with the page.
            let (left, top, right, bottom) = match page {
                0 => (upright.left, upright.top, upright.right, upright.bottom),
                1 => (
                    h - upright.bottom,
                    upright.left,
                    h - upright.top,
                    upright.right,
                ),
                2 => (
                    w - upright.right,
                    h - upright.bottom,
                    w - upright.left,
                    h - upright.top,
                ),
                _ => (
                    upright.top,
                    w - upright.right,
                    upright.bottom,
                    w - upright.left,
                ),
            };
            assert_close(b.left, left);
            assert_close(b.top, top);
            assert_close(b.right, right);
            assert_close(b.bottom, bottom);
            // The frame of the page text turns the box back into the same PDF box on
            // every page.
            let frame = engine.page_text(id, page)?.frame;
            assert_eq!(frame.rotation, [0, 90, 180, 270][page as usize]);
            let (ax, ay) = frame.to_pdf(b.left, b.top);
            let (bx, by) = frame.to_pdf(b.right, b.bottom);
            let (ux, uy) = (upright.left, h - upright.bottom);
            assert_close(ax.min(bx), ux);
            assert_close(ay.min(by), uy);
            assert!(
                (ax.min(bx) - 72.0).abs() < 2.0,
                "H starts near x 72: {ax} {bx}"
            );
        }
        Ok(())
    }

    #[test]
    fn boxes_follow_inherited_and_clipped_page_boxes() -> TestResult {
        let mut engine = engine()?;
        let text = "BT /F1 24 Tf 172 800 Td (Hallo Welt) Tj ET";
        for (pages, page) in [
            // Media box inherited from the page tree, with an offset origin.
            ("/MediaBox [100 100 695 942]", ""),
            ("/MediaBox [100 100 695 942]", "/Rotate 90"),
            ("/MediaBox [100 100 695 942]", "/Rotate 180"),
            ("/MediaBox [100 100 695 942]", "/Rotate 270"),
            // Crop box larger than the media box: clipped to the media box.
            ("", "/MediaBox [100 100 695 942] /CropBox [0 0 795 1042]"),
        ] {
            let id = engine.open_bytes(raw_pdf(pages, page, text), None)?;
            let size = engine.page_size(id, 0)?;
            let turned = page.contains("90") || page.contains("270");
            let (w, h) = if turned {
                (842.0, 595.0)
            } else {
                (595.0, 842.0)
            };
            assert_close(size.width, w);
            assert_close(size.height, h);
            assert_first_char_drawn(&engine, id, 0, 'H')?;
            // The frame starts at the visible box, and the H maps back to x 172 in PDF
            // page space whatever the rotation.
            let text = engine.page_text(id, 0)?;
            assert_close(text.frame.origin_x, 100.0);
            assert_close(text.frame.origin_y, 100.0);
            let h_box = text.chars[0].bounds.ok_or("H has no box")?;
            let (ax, _) = text.frame.to_pdf(h_box.left, h_box.top);
            let (bx, _) = text.frame.to_pdf(h_box.right, h_box.bottom);
            assert!((ax.min(bx) - 172.0).abs() < 2.0, "{ax} {bx}");
            if !page.contains("Rotate") {
                // Unrotated: 72 pt from the left edge of the visible box.
                let h_box = engine.page_text(id, 0)?.chars[0]
                    .bounds
                    .ok_or("H has no box")?;
                assert_close(h_box.left, 72.0);
            }
            engine.close(id)?;
        }
        Ok(())
    }

    #[test]
    fn searches_pages_and_document() -> TestResult {
        let (engine, id) = open_sample()?;
        let options = SearchOptions::default();

        let first = engine.search_page(id, 0, "Welt", options)?;
        assert_eq!(first.len(), 1);
        assert_eq!(
            (first[0].page, first[0].char_start, first[0].char_count),
            (0, 6, 4)
        );
        assert!(!first[0].rects.is_empty());

        // The hit box covers the boxes of the matched characters.
        let text = engine.page_text(id, 0)?;
        let hit = first[0].rects[0];
        for c in &text.chars[6..10] {
            let b = c.bounds.ok_or("char without box")?;
            let centre = (b.left + b.right) / 2.0;
            assert!(centre >= hit.left && centre <= hit.right);
        }

        let hallo = engine.search_page(id, 0, "Hallo", options)?;
        assert_eq!((hallo[0].char_start, hallo[0].char_count), (0, 5));
        let across = engine.search_page(id, 0, "o W", options)?;
        assert_eq!((across[0].char_start, across[0].char_count), (4, 3));

        let second = engine.search_page(id, 1, "Welt", options)?;
        assert_eq!(second.len(), 1);
        assert_eq!((second[0].char_start, second[0].char_count), (0, 4));

        let all = engine.search_document(id, "Welt", options)?;
        let pages: Vec<u32> = all.iter().map(|h| h.page).collect();
        assert_eq!(pages, [0, 1, 2]);
        Ok(())
    }

    #[test]
    fn small_text_inside_a_hit_box_is_not_part_of_the_hit() -> TestResult {
        let mut engine = engine()?;
        let content = "BT /F1 48 Tf 72 700 Td (Ab) Tj /F1 8 Tf (cd) Tj ET \
                       BT /F1 8 Tf 80 710 Td (xy) Tj ET";
        let id = engine.open_bytes(raw_pdf("/MediaBox [0 0 595 842]", "", content), None)?;
        let hits = engine.search_page(id, 0, "Ab", SearchOptions::default())?;
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].char_start, hits[0].char_count), (0, 2));

        // Small "xy" inside the box of the large one; PDFium sorts it right behind: "Axyxy".
        let content = "BT /F1 8 Tf 110 710 Td (xy) Tj ET BT /F1 48 Tf 72 700 Td (Axy) Tj ET";
        let id = engine.open_bytes(raw_pdf("/MediaBox [0 0 595 842]", "", content), None)?;
        assert_eq!(engine.page_text(id, 0)?.text(), "Axyxy");
        let ranges = |query| -> Result<Vec<(u32, u32)>, EngineError> {
            Ok(engine
                .search_page(id, 0, query, SearchOptions::default())?
                .iter()
                .map(|h| (h.char_start, h.char_count))
                .collect())
        };
        assert_eq!(ranges("Axy")?, [(0, 3)]);
        assert_eq!(ranges("xy")?, [(1, 2), (3, 2)]);
        Ok(())
    }

    #[test]
    fn search_options_and_empty_query() -> TestResult {
        let (engine, id) = open_sample()?;
        let case = SearchOptions {
            match_case: true,
            whole_word: false,
        };
        assert!(engine.search_page(id, 0, "welt", case)?.is_empty());
        assert_eq!(
            engine
                .search_page(id, 0, "welt", SearchOptions::default())?
                .len(),
            1
        );
        let word = SearchOptions {
            match_case: false,
            whole_word: true,
        };
        assert!(engine.search_page(id, 0, "Wel", word)?.is_empty());
        assert_eq!(
            engine
                .search_page(id, 0, "Wel", SearchOptions::default())?
                .len(),
            1
        );
        assert!(
            engine
                .search_page(id, 0, "", SearchOptions::default())?
                .is_empty()
        );
        assert!(
            engine
                .search_document(id, "", SearchOptions::default())?
                .is_empty()
        );
        assert_eq!(
            engine.search_page(id, 3, "", SearchOptions::default()),
            Err(EngineError::PageOutOfRange)
        );
        Ok(())
    }

    #[test]
    fn reports_errors() -> TestResult {
        let (mut engine, id) = open_sample()?;
        assert_eq!(
            engine.open_bytes(b"no pdf at all".to_vec(), None),
            Err(EngineError::InvalidPdf)
        );
        assert_eq!(
            engine.open_file(Path::new("/does/not/exist.pdf"), None),
            Err(EngineError::FileNotFound)
        );
        assert_eq!(engine.page_size(id, 3), Err(EngineError::PageOutOfRange));
        let zero = TileRequest {
            page: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 10,
            scale: 1.0,
        };
        assert!(matches!(
            engine.render_tile(id, &zero),
            Err(EngineError::InvalidTile(_))
        ));
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, 65.0] {
            let request = TileRequest {
                width: 10,
                scale,
                ..zero
            };
            assert!(matches!(
                engine.render_tile(id, &request),
                Err(EngineError::InvalidTile(_))
            ));
        }

        engine.close(id)?;
        assert_eq!(engine.page_count(id), Err(EngineError::UnknownDocument));
        assert_eq!(engine.close(id), Err(EngineError::UnknownDocument));
        // Ids are not reused.
        let bytes = sample_pdf(&engine)?;
        assert_ne!(engine.open_bytes(bytes, None)?, id);
        Ok(())
    }

    #[test]
    fn reads_the_annotations_of_a_page() -> TestResult {
        use crate::types::AnnotationSubtype as S;
        let mut engine = engine()?;
        let id = engine.open_bytes(std::fs::read(fixture("annots.pdf"))?, None)?;
        let list = engine.page_annotations(id, 0)?;
        let kinds: Vec<S> = list.iter().map(|a| a.subtype).collect();
        assert_eq!(
            kinds,
            [
                S::Highlight,
                S::Popup,
                S::Text,
                S::Square,
                S::Square,
                S::Circle,
                S::Ink,
                S::Line,
                S::Polygon,
                S::PolyLine,
                S::FreeText,
                S::Stamp,
                S::FreeText,
                S::Link,
                S::Highlight,
            ]
        );
        assert!(list.iter().enumerate().all(|(i, a)| a.index as usize == i));

        let highlight = &list[0];
        assert_eq!(highlight.nm.as_deref(), Some("hl-1"));
        assert_eq!(highlight.contents.as_deref(), Some("Wichtig"));
        assert_eq!(highlight.author.as_deref(), Some("Anna"));
        assert_eq!(
            highlight.modified.as_deref(),
            Some("D:20240102030405+01'00'")
        );
        assert_eq!(highlight.rect, Some([19.0, 146.0, 66.0, 166.0]));
        assert_eq!(
            highlight.quads,
            [[19.0, 166.0, 66.0, 166.0, 19.0, 146.0, 66.0, 146.0]]
        );
        assert_eq!(highlight.color, Some([1.0, 0.0, 0.0]));
        assert_eq!(highlight.opacity, Some(0.5));
        assert!(!highlight.hidden);

        let note = &list[2];
        assert_eq!(note.nm, None);
        assert_eq!(note.contents.as_deref(), Some("Eine Notiz"));
        assert_eq!(note.color, Some([0.0, 0.0, 1.0]));
        assert_eq!(note.rect, Some([195.0, 145.0, 225.0, 175.0]));

        assert_eq!(list[3].nm.as_deref(), Some("sq"));
        assert_eq!(list[3].width, Some(3.0));
        assert_eq!(list[3].color, Some([0.0, 1.0, 0.0]));
        // Only an appearance: its stroke color and line width.
        assert_eq!(list[4].nm.as_deref(), Some("sq"));
        assert_eq!(list[4].color, Some([0.0, 0.0, 1.0]));
        assert_eq!(list[4].width, Some(4.0));

        assert_eq!(
            list[6].strokes,
            [vec![[30.0, 100.0], [40.0, 110.0], [50.0, 100.0]]]
        );
        assert_eq!(list[6].width, Some(2.0));
        assert_eq!(list[7].line, Some([200.0, 20.0, 280.0, 80.0]));
        assert_eq!(
            list[8].vertices,
            [[200.0, 100.0], [240.0, 100.0], [220.0, 130.0]]
        );
        assert_eq!(list[9].vertices.len(), 3);

        let textbox = &list[10];
        assert_eq!(textbox.contents.as_deref(), Some("Kasten"));
        assert_eq!(textbox.font_size, Some(14.0));
        assert_eq!(textbox.font_color, Some([0.0, 0.0, 1.0]));
        assert!(list[12].hidden);
        assert_eq!(list[12].font_size, Some(10.0));
        assert_eq!(list[12].font_color, Some([0.0, 0.0, 0.0]));
        assert!(list.iter().filter(|a| a.hidden).count() == 1);
        assert_eq!(
            engine.page_annotations(id, 1),
            Err(EngineError::PageOutOfRange)
        );
        Ok(())
    }

    #[test]
    fn annotations_read_as_before_the_first_tile() -> TestResult {
        let mut engine = engine()?;
        let bytes = std::fs::read(fixture("annots.pdf"))?;
        let fresh = engine.open_bytes(bytes.clone(), None)?;
        let before = engine.page_annotations(fresh, 0)?;
        // Without /C no color, not the black PDFium would report.
        assert_eq!(before[11].color, None);
        let id = engine.open_bytes(bytes, None)?;
        full_page(&engine, id, 0, 1.0)?;
        // Drawing gave the note an appearance and a /Rect of its symbol; the engine kept
        // what stood there before.
        assert_eq!(engine.page_annotations(id, 0)?, before);
        assert_eq!(before[2].rect, Some([195.0, 145.0, 225.0, 175.0]));
        assert_eq!(before[2].color, Some([0.0, 0.0, 1.0]));
        engine.close(id)?;
        assert!(
            engine
                .originals
                .lock()
                .map_err(|_| "poisoned")?
                .pages
                .keys()
                .all(|(doc, _)| *doc == fresh)
        );
        Ok(())
    }

    #[test]
    fn hidden_annotations_stay_hidden_in_memory() -> TestResult {
        let mut engine = engine()?;
        let bytes = std::fs::read(fixture("annots.pdf"))?;
        let id = engine.open_bytes(bytes.clone(), None)?;
        // The middle of the filled blue square (index 4), displayed at (130, 160).
        let blue = |engine: &PdfiumEngine| -> Result<bool, Box<dyn Error>> {
            let tile = full_page(engine, id, 0, 1.0)?;
            let p = pixel(&tile, 130, 160);
            Ok(p[2] > 200 && p[0] < 60 && p[1] < 60)
        };
        assert!(blue(&engine)?);
        engine.hide_annotations(id, 0, &[4, 12, 99])?;
        // Every call loads the page anew: it stays hidden.
        assert!(!blue(&engine)?);
        assert!(!blue(&engine)?);
        let list = engine.page_annotations(id, 0)?;
        // Hidden by the app counts as shown by the PDF; the hidden text box stays hidden.
        assert!(!list[4].hidden);
        assert!(list[12].hidden);
        // Another document of the same bytes shows it: nothing was written.
        let other = engine.open_bytes(bytes, None)?;
        let tile = full_page(&engine, other, 0, 1.0)?;
        assert!(pixel(&tile, 130, 160)[2] > 200);
        engine.close(id)?;
        assert!(engine.hidden.is_empty());
        Ok(())
    }

    #[test]
    fn appearance_gives_the_first_colors_and_width() {
        use crate::raw::{Drawn, appearance};
        assert_eq!(
            appearance("q 1 0 0 rg 0 0 1 RG 2.5 w 0 0 10 10 re B Q 0 1 0 rg"),
            Drawn {
                fill: Some([1.0, 0.0, 0.0]),
                stroke: Some([0.0, 0.0, 1.0]),
                width: Some(2.5),
                font_size: None,
            }
        );
        // Strings, names, arrays and comments are no operands.
        let drawn = appearance("% 1 0 0 rg\n/GS0 gs [3 1] 0 d (0 1 0 rg) Tj 0.5 g 1 0 0 0 K");
        assert_eq!(drawn.fill, Some([0.5, 0.5, 0.5]));
        assert_eq!(drawn.stroke, Some([0.0, 1.0, 1.0]));
        let da = appearance("/Helv 0 Tf 0 0 1 rg");
        assert_eq!((da.font_size, da.fill), (Some(0.0), Some([0.0, 0.0, 1.0])));
        assert_eq!(appearance("BI /W 1 ID 1 0 0 rg EI"), Drawn::default());
    }

    #[test]
    fn wrong_library_folder() {
        let library = Pdfium::pdfium_platform_library_name_at_path("/no/such/folder");
        assert!(matches!(
            PdfiumEngine::new(&library),
            Err(EngineError::LibraryNotFound(_))
        ));
    }

    #[test]
    fn engine_is_object_safe_and_send() -> TestResult {
        fn assert_send<T: Send>(_: &T) {}
        let (engine, id) = open_sample()?;
        let boxed: Box<dyn PdfEngine> = Box::new(engine);
        assert_send(&boxed);
        assert_eq!(boxed.page_count(id)?, 3);
        Ok(())
    }
}
