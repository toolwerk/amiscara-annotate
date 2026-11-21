//! [`PdfEngine`] with PDFium through `pdfium-render`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use pdfium_render::prelude::{
    PdfBitmap, PdfBitmapFormat, PdfColor, PdfDocument, PdfPage, PdfPageRenderRotation, PdfPageText,
    PdfRect, PdfRenderConfig, PdfSearchOptions, Pdfium, PdfiumError, PdfiumInternalError,
};

use crate::PdfEngine;
use crate::error::EngineError;
use crate::types::{
    DocumentId, PageSize, PageText, Rect, SearchHit, SearchOptions, TextChar, Tile, TileRequest,
};

/// Largest tile edge in pixels.
const MAX_TILE_EDGE: u32 = 4096;
/// Largest scale in pixels per point.
const MAX_SCALE: f32 = 64.0;
/// Tolerance in points when matching characters to the boxes of a search hit.
const HIT_TOLERANCE: f32 = 0.01;

/// PDFium is initialised once per process. Every engine shares this instance.
static PDFIUM: OnceLock<Pdfium> = OnceLock::new();
/// Serialises binding, so two engines created at the same time bind the library once.
static BIND: Mutex<()> = Mutex::new(());

/// [`PdfEngine`] backed by PDFium.
///
/// PDFium is not thread safe. `pdfium-render` (feature `thread_safe`) serialises every call
/// behind one lock, so an engine can be moved to a render worker thread.
pub struct PdfiumEngine {
    pdfium: &'static Pdfium,
    documents: HashMap<DocumentId, PdfDocument<'static>>,
    next_id: u64,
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
        })
    }

    fn insert(&mut self, document: PdfDocument<'static>) -> DocumentId {
        let id = DocumentId(self.next_id);
        self.next_id += 1;
        self.documents.insert(id, document);
        id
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
}

impl PdfEngine for PdfiumEngine {
    fn open_file(
        &mut self,
        path: &Path,
        password: Option<&str>,
    ) -> Result<DocumentId, EngineError> {
        let document = self
            .pdfium
            .load_pdf_from_file(path, password)
            .map_err(open_error)?;
        Ok(self.insert(document))
    }

    fn open_bytes(
        &mut self,
        bytes: Vec<u8>,
        password: Option<&str>,
    ) -> Result<DocumentId, EngineError> {
        let document = self
            .pdfium
            .load_pdf_from_byte_vec(bytes, password)
            .map_err(open_error)?;
        Ok(self.insert(document))
    }

    fn close(&mut self, document: DocumentId) -> Result<(), EngineError> {
        self.documents
            .remove(&document)
            .map(drop)
            .ok_or(EngineError::UnknownDocument)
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

    fn page_text(&self, document: DocumentId, page: u32) -> Result<PageText, EngineError> {
        let page = self.page(document, page)?;
        let frame = PageFrame::of(&page);
        let text = page.text().map_err(engine_error)?;
        let chars = text
            .chars()
            .iter()
            .map(|c| {
                let generated = c.is_generated().unwrap_or(false);
                let bounds = if generated {
                    None
                } else {
                    c.loose_bounds().ok().map(|r| frame.to_display(&r))
                };
                TextChar {
                    ch: c.unicode_char().unwrap_or(char::REPLACEMENT_CHARACTER),
                    bounds,
                    generated,
                }
            })
            .collect();
        Ok(PageText { chars })
    }

    fn search_page(
        &self,
        document: DocumentId,
        page: u32,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<SearchHit>, EngineError> {
        if query.is_empty() {
            // Checks only the id; PDFium rejects an empty query.
            self.document(document)?;
            return Ok(Vec::new());
        }
        let page_index = page;
        let page = self.page(document, page)?;
        let frame = PageFrame::of(&page);
        let text = page.text().map_err(engine_error)?;
        let search = text
            .search(
                query,
                &PdfSearchOptions::new()
                    .match_case(options.match_case)
                    .match_whole_word(options.whole_word),
            )
            .map_err(engine_error)?;

        let mut char_boxes: Option<Vec<(usize, PdfRect)>> = None;
        let mut hits = Vec::new();
        while let Some(segments) = search.find_next() {
            let boxes: Vec<PdfRect> = segments.iter().map(|s| s.bounds()).collect();
            let char_boxes = char_boxes.get_or_insert_with(|| tight_char_boxes(&text));
            let (char_start, char_count) = hit_chars(&boxes, char_boxes)
                .or_else(|| segment_chars(&segments))
                .unwrap_or((0, 0));
            hits.push(SearchHit {
                page: page_index,
                char_start,
                char_count,
                rects: boxes.iter().map(|r| frame.to_display(r)).collect(),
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

/// Tight boxes of all drawn characters, in PDF page space.
fn tight_char_boxes(text: &PdfPageText) -> Vec<(usize, PdfRect)> {
    text.chars()
        .iter()
        .filter(|c| !c.is_generated().unwrap_or(false))
        .filter_map(|c| c.tight_bounds().ok().map(|r| (c.index(), r)))
        .collect()
}

/// Character range of a search hit: the characters whose box centre lies in one of the hit
/// boxes. PDFium builds the hit boxes from these character boxes. Generated characters inside
/// the match (a space between runs) fall into the range between first and last.
fn hit_chars(boxes: &[PdfRect], char_boxes: &[(usize, PdfRect)]) -> Option<(u32, u32)> {
    let inside = |r: &PdfRect, x: f32, y: f32| {
        x >= r.left().value - HIT_TOLERANCE
            && x <= r.right().value + HIT_TOLERANCE
            && y >= r.bottom().value - HIT_TOLERANCE
            && y <= r.top().value + HIT_TOLERANCE
    };
    let mut range: Option<(usize, usize)> = None;
    for (index, c) in char_boxes {
        let x = (c.left().value + c.right().value) / 2.0;
        let y = (c.bottom().value + c.top().value) / 2.0;
        if boxes.iter().any(|r| inside(r, x, y)) {
            range = Some(match range {
                None => (*index, *index),
                Some((first, last)) => (first.min(*index), last.max(*index)),
            });
        }
    }
    let (first, last) = range?;
    Some((
        u32::try_from(first).ok()?,
        u32::try_from(last - first + 1).ok()?,
    ))
}

/// Fallback for a hit without drawn characters (only generated ones): the first character
/// `pdfium-render` reports for the hit boxes.
fn segment_chars(segments: &pdfium_render::prelude::PdfPageTextSegments) -> Option<(u32, u32)> {
    let first = segments.iter().next()?.chars().ok()?.first_char_index()?;
    Some((u32::try_from(first).ok()?, 1))
}

/// Maps PDF page space (origin bottom left of the media box, unrotated) to display space.
struct PageFrame {
    /// Crop box origin.
    x0: f32,
    y0: f32,
    /// Crop box size, unrotated.
    width: f32,
    height: f32,
    rotation: PdfPageRenderRotation,
}

impl PageFrame {
    fn of(page: &PdfPage) -> Self {
        let boundaries = page.boundaries();
        let rect = boundaries
            .crop()
            .or_else(|_| boundaries.media())
            .map(|b| b.bounds)
            .unwrap_or_else(|_| {
                PdfRect::new_from_values(0.0, 0.0, page.height().value, page.width().value)
            });
        Self {
            x0: rect.left().value,
            y0: rect.bottom().value,
            width: rect.right().value - rect.left().value,
            height: rect.top().value - rect.bottom().value,
            rotation: page.rotation().unwrap_or(PdfPageRenderRotation::None),
        }
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let (u, v) = (x - self.x0, y - self.y0);
        let (w, h) = (self.width, self.height);
        match self.rotation {
            PdfPageRenderRotation::None => (u, h - v),
            PdfPageRenderRotation::Degrees90 => (v, u),
            PdfPageRenderRotation::Degrees180 => (w - u, v),
            PdfPageRenderRotation::Degrees270 => (h - v, w - u),
        }
    }

    fn to_display(&self, r: &PdfRect) -> Rect {
        let (ax, ay) = self.point(r.left().value, r.bottom().value);
        let (bx, by) = self.point(r.right().value, r.top().value);
        Rect {
            left: ax.min(bx),
            top: ay.min(by),
            right: ax.max(bx),
            bottom: ay.max(by),
        }
    }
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

    #[test]
    fn char_boxes_cover_the_glyphs() -> TestResult {
        let (engine, id) = open_sample()?;
        let scale = 2.0;
        for page in [0, 2] {
            let text = engine.page_text(id, page)?;
            assert_eq!(text.text(), "Hallo Welt");
            let h = text.chars[0];
            assert_eq!(h.ch, 'H');
            assert!(!h.generated);
            let bounds = h.bounds.ok_or("H has no box")?;
            let size = engine.page_size(id, page)?;
            assert!(bounds.left >= 0.0 && bounds.right <= size.width);
            assert!(bounds.top >= 0.0 && bounds.bottom <= size.height);

            let tile = full_page(&engine, id, page, scale)?;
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
                "page {page}: only {dark} dark pixels in the box of H"
            );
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

        let second = engine.search_page(id, 1, "Welt", options)?;
        assert_eq!(second.len(), 1);
        assert_eq!((second[0].char_start, second[0].char_count), (0, 4));

        let all = engine.search_document(id, "Welt", options)?;
        let pages: Vec<u32> = all.iter().map(|h| h.page).collect();
        assert_eq!(pages, [0, 1, 2]);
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
