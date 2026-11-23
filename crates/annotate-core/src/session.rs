//! A session of the app: one PDF engine, open documents and their tiles.
//!
//! For now the session calls the engine directly, one call after the other behind a lock.
//! Moving it onto the [`annotate_engine::RenderWorker`] later keeps this interface.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use annotate_engine::{
    DocumentId, EngineError, LinkTarget, OutlineEntry, PageLink, PageSize, PdfEngine, PdfiumEngine,
    Rect, RenderWorker, TextChar, Tile, TileRequest, WorkerConfig,
};

use crate::index::{CharRange, IndexError, LibraryIndex};
use crate::library::LibraryFiles;
use crate::style::{self, PageStyle};

type SharedEngine = Arc<Mutex<Box<dyn PdfEngine>>>;

fn lock(engine: &SharedEngine) -> Result<MutexGuard<'_, Box<dyn PdfEngine>>, EngineError> {
    engine
        .lock()
        .map_err(|_| EngineError::Engine("session lock poisoned".into()))
}

/// Entry point of the app: owns the PDF engine and opens documents.
pub struct Session {
    engine: SharedEngine,
    /// Path of the PDFium library, for the engine of the index.
    pdfium_library: PathBuf,
    /// Render worker of the index, started with the first index.
    index_worker: Mutex<Option<Arc<RenderWorker>>>,
}

impl Session {
    /// Starts a session with PDFium loaded from `pdfium_library`, the full path of the
    /// library file. The app passes the library it bundles, tests the one in `vendor/`.
    pub fn new(pdfium_library: &Path) -> Result<Self, EngineError> {
        let engine: Box<dyn PdfEngine> = Box::new(PdfiumEngine::new(pdfium_library)?);
        Ok(Self {
            engine: Arc::new(Mutex::new(engine)),
            pdfium_library: pdfium_library.to_owned(),
            index_worker: Mutex::new(None),
        })
    }

    /// Opens the full-text index of a library in the cache folder `dir` and starts
    /// indexing in the background (see [`LibraryIndex`]). `files` is the file access of
    /// the library; the index learns its files through [`LibraryIndex::update`].
    ///
    /// The index reads text through a render worker of its own with a second PDFium
    /// engine, started with the first index of the session and shared by all of them.
    /// Its calls run at the lowest priority; while documents on screen still go through
    /// the engine of the session, the index can delay a tile by the text of one page.
    /// With #113 the session moves onto a render worker and the index shares it.
    pub fn open_index(
        &self,
        files: Arc<dyn LibraryFiles>,
        dir: &Path,
    ) -> Result<LibraryIndex, IndexError> {
        LibraryIndex::open(self.index_worker()?, files, dir)
    }

    pub(crate) fn index_worker(&self) -> Result<Arc<RenderWorker>, IndexError> {
        let mut worker = self
            .index_worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(worker) = worker.as_ref() {
            return Ok(Arc::clone(worker));
        }
        let library = self.pdfium_library.clone();
        // No tile cache: the index asks only for text.
        let started = Arc::new(
            RenderWorker::start(
                move || PdfiumEngine::new(&library),
                WorkerConfig { cache_bytes: 0 },
            )
            .map_err(|err| IndexError(format!("cannot start the render worker: {err}")))?,
        );
        *worker = Some(Arc::clone(&started));
        Ok(started)
    }

    /// Opens a PDF file. `password` unlocks an encrypted document.
    pub fn open(&self, path: &Path, password: Option<&str>) -> Result<Document, EngineError> {
        let mut engine = lock(&self.engine)?;
        let id = engine.open_file(path, password)?;
        let page_count = match engine.page_count(id) {
            Ok(count) => count,
            Err(err) => {
                // The document is useless without a page count; do not leak it.
                let _ = engine.close(id);
                return Err(err);
            }
        };
        drop(engine);
        Ok(Document {
            engine: Arc::clone(&self.engine),
            id,
            page_count,
            images: Mutex::new(HashMap::new()),
            links: Mutex::new(HashMap::new()),
        })
    }

    /// Renders the first page of the PDF at `path` whole, its longer edge `max_edge_px`
    /// pixels long (at most 4096), for the grid of the library. Opens the document and
    /// closes it again.
    pub fn thumbnail(&self, path: &Path, max_edge_px: u32) -> Result<Tile, EngineError> {
        let document = self.open(path, None)?;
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

/// Boxes of the lines that `chars` cover, in their order. Characters without a box
/// (generated ones) are left out. A character joins the box being built if it overlaps it
/// vertically by at least half the smaller of both heights and the horizontal gap between
/// them is at most its own height; otherwise it starts a new box.
pub(crate) fn line_rects(chars: &[TextChar]) -> Vec<Rect> {
    let mut rects: Vec<Rect> = Vec::new();
    for bounds in chars.iter().filter_map(|c| c.bounds) {
        if let Some(line) = rects.last_mut()
            && same_line(line, &bounds)
        {
            line.left = line.left.min(bounds.left);
            line.top = line.top.min(bounds.top);
            line.right = line.right.max(bounds.right);
            line.bottom = line.bottom.max(bounds.bottom);
        } else {
            rects.push(bounds);
        }
    }
    rects
}

/// Whether `next` continues the line `line` (see [`line_rects`]).
fn same_line(line: &Rect, next: &Rect) -> bool {
    let overlap = line.bottom.min(next.bottom) - line.top.max(next.top);
    let smaller = line.height().min(next.height());
    let gap = (next.left - line.right).max(line.left - next.right);
    overlap >= 0.5 * smaller && gap <= next.height()
}

/// Longest edge of a thumbnail in pixels, the largest tile the engine renders.
const THUMBNAIL_MAX_EDGE: u32 = 4096;
/// Scale bounds of a thumbnail: a huge page still gets a few pixels, a tiny one is not
/// scaled past what the engine accepts.
const THUMBNAIL_MIN_SCALE: f32 = 0.01;
const THUMBNAIL_MAX_SCALE: f32 = 64.0;

/// An open document. Dropping it closes the document in the engine.
pub struct Document {
    engine: SharedEngine,
    id: DocumentId,
    page_count: u32,
    /// Image boxes per page, fetched once for [`PageStyle::Night`].
    images: Mutex<HashMap<u32, Arc<Vec<Rect>>>>,
    /// Links per page, fetched once for [`Document::link_at`].
    links: Mutex<HashMap<u32, Arc<Vec<PageLink>>>>,
}

/// Address schemes a link may open, compared without regard to case. Everything else
/// (files, programs, scripts) is no link for the app.
const OPEN_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

impl Document {
    /// Number of pages.
    pub fn page_count(&self) -> u32 {
        self.page_count
    }

    /// Size of the displayed page in points. Page indexes start at 0.
    pub fn page_size(&self, page: u32) -> Result<PageSize, EngineError> {
        lock(&self.engine)?.page_size(self.id, page)
    }

    /// The outline (bookmarks) of the document, flat in reading order
    /// (see [`PdfEngine::outline`]). Empty if the PDF has none.
    pub fn outline(&self) -> Result<Vec<OutlineEntry>, EngineError> {
        lock(&self.engine)?.outline(self.id)
    }

    /// Boxes of the characters `start .. start + count` of the text of `page`, one per
    /// line, in points of the displayed page (see [`line_rects`]). Character indexes are
    /// those of the page text of the engine, as the index reports them in a hit. The range
    /// is cut at the end of the text; a range beyond it gives no box.
    pub fn text_rects(&self, page: u32, start: u32, count: u32) -> Result<Vec<Rect>, EngineError> {
        let text = lock(&self.engine)?.page_text(self.id, page)?;
        let len = text.chars.len();
        let from = usize::try_from(start).unwrap_or(usize::MAX).min(len);
        let to = from
            .saturating_add(usize::try_from(count).unwrap_or(usize::MAX))
            .min(len);
        Ok(line_rects(&text.chars[from..to]))
    }

    /// Renders a tile of a page as RGBA pixels.
    pub fn render_tile(&self, request: &TileRequest) -> Result<Tile, EngineError> {
        lock(&self.engine)?.render_tile(self.id, request)
    }

    /// Renders a tile like [`Document::render_tile`] and colours it in `style`
    /// (see [`style::apply`]).
    pub fn render_tile_styled(
        &self,
        request: &TileRequest,
        style: PageStyle,
    ) -> Result<Tile, EngineError> {
        if style == PageStyle::Normal {
            return self.render_tile(request);
        }
        let (mut tile, size, images) = {
            let engine = lock(&self.engine)?;
            let tile = engine.render_tile(self.id, request)?;
            let size = engine.page_size(self.id, request.page)?;
            let images = if style == PageStyle::Night {
                self.image_rects(&**engine, request.page)
            } else {
                Arc::new(Vec::new())
            };
            (tile, size, images)
        };
        style::apply(&mut tile, request, size, &images, style);
        Ok(tile)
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

    /// Links of `page`, from the cache or the engine. The engine is locked only when the
    /// page is not cached yet.
    fn page_links(&self, page: u32) -> Result<Arc<Vec<PageLink>>, EngineError> {
        if let Some(links) = self
            .links
            .lock()
            .ok()
            .and_then(|cache| cache.get(&page).cloned())
        {
            return Ok(links);
        }
        let engine = lock(&self.engine)?;
        // Another call may have fetched the page while this one waited for the engine.
        if let Some(links) = self
            .links
            .lock()
            .ok()
            .and_then(|cache| cache.get(&page).cloned())
        {
            return Ok(links);
        }
        let links = Arc::new(engine.page_links(self.id, page)?);
        drop(engine);
        if let Ok(mut cache) = self.links.lock() {
            cache.insert(page, Arc::clone(&links));
        }
        Ok(links)
    }

    /// Image boxes of `page`, from the cache or the engine. If the engine cannot tell them,
    /// the page is treated as having no images and nothing is cached, so a later tile
    /// tries again.
    fn image_rects(&self, engine: &dyn PdfEngine, page: u32) -> Arc<Vec<Rect>> {
        if let Some(images) = self
            .images
            .lock()
            .ok()
            .and_then(|cache| cache.get(&page).cloned())
        {
            return images;
        }
        match engine.image_rects(self.id, page) {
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

impl Drop for Document {
    fn drop(&mut self) {
        // Nothing to report from a drop: a failed close only leaves the document open.
        if let Ok(mut engine) = lock(&self.engine) {
            let _ = engine.close(self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::path::PathBuf;
    use std::thread;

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

    fn char_at(left: f32, top: f32) -> TextChar {
        TextChar {
            ch: 'x',
            bounds: Some(Rect {
                left,
                top,
                right: left + 5.0,
                bottom: top + 10.0,
            }),
            generated: false,
        }
    }

    #[test]
    fn line_rects_join_a_line_and_split_lines() {
        assert!(line_rects(&[]).is_empty());
        let space = TextChar {
            ch: ' ',
            bounds: None,
            generated: true,
        };
        // One line: the space has no box, the gap of 5 points is below the height.
        let one = line_rects(&[char_at(10.0, 20.0), space, char_at(20.0, 21.0)]);
        assert_eq!(
            one,
            [Rect {
                left: 10.0,
                top: 20.0,
                right: 25.0,
                bottom: 31.0
            }]
        );
        // The next line starts left again, below the first.
        let two = line_rects(&[
            char_at(10.0, 20.0),
            char_at(15.0, 20.0),
            char_at(10.0, 32.0),
        ]);
        assert_eq!(two.len(), 2, "{two:?}");
        assert_eq!((two[1].left, two[1].top), (10.0, 32.0));
        // Same height, but far apart: two boxes.
        assert_eq!(
            line_rects(&[char_at(10.0, 20.0), char_at(100.0, 20.0)]).len(),
            2
        );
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
