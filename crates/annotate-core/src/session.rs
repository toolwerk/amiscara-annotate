//! A session of the app: one PDF engine, open documents and their tiles.
//!
//! For now the session calls the engine directly, one call after the other behind a lock.
//! Moving it onto the [`annotate_engine::RenderWorker`] later keeps this interface.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use annotate_engine::{
    DocumentId, EngineError, OutlineEntry, PageSize, PdfEngine, PdfiumEngine, Rect, Tile,
    TileRequest,
};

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
}

impl Session {
    /// Starts a session with PDFium loaded from `pdfium_library`, the full path of the
    /// library file. The app passes the library it bundles, tests the one in `vendor/`.
    pub fn new(pdfium_library: &Path) -> Result<Self, EngineError> {
        let engine: Box<dyn PdfEngine> = Box::new(PdfiumEngine::new(pdfium_library)?);
        Ok(Self {
            engine: Arc::new(Mutex::new(engine)),
        })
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
        })
    }
}

/// An open document. Dropping it closes the document in the engine.
pub struct Document {
    engine: SharedEngine,
    id: DocumentId,
    page_count: u32,
    /// Image boxes per page, fetched once for [`PageStyle::Night`].
    images: Mutex<HashMap<u32, Arc<Vec<Rect>>>>,
}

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

    type TestResult = Result<(), Box<dyn Error>>;

    /// PDFium library: folder from `AMISCARA_PDFIUM_DIR`, else the package that
    /// `scripts/fetch-pdfium.sh` unpacks for this platform.
    fn library() -> Result<PathBuf, Box<dyn Error>> {
        let file = match std::env::consts::OS {
            "macos" => "libpdfium.dylib",
            "windows" => "pdfium.dll",
            _ => "libpdfium.so",
        };
        let dir = match std::env::var_os("AMISCARA_PDFIUM_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => {
                let package = match (std::env::consts::OS, std::env::consts::ARCH) {
                    ("macos", _) => "mac-univ",
                    ("linux", "aarch64") => "linux-arm64",
                    ("linux", "x86_64") => "linux-x64",
                    (os, arch) => return Err(format!("no PDFium package for {os}/{arch}").into()),
                };
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../vendor")
                    .join(format!("pdfium-{package}"))
                    .join("lib")
            }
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

    fn session() -> Result<Session, Box<dyn Error>> {
        Ok(Session::new(&library()?)?)
    }

    /// One page of 200 x 100 points, the left half filled black.
    fn sample_pdf() -> Vec<u8> {
        let content = "0 0 0 rg 0 0 100 100 re f\n";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_owned(),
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
        let path = std::env::temp_dir().join(format!(
            "amiscara-annotate-core-{}-{name}.pdf",
            std::process::id()
        ));
        std::fs::write(&path, sample_pdf())?;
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
