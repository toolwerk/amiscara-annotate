//! UniFFI shell of Amiscara Annotate for the native apps.
//!
//! Contains no logic of its own, only the bridge to the core: every type here mirrors one
//! of `annotate-core` and every call passes straight through.

use std::path::Path;
use std::sync::Arc;

uniffi::setup_scaffolding!();

/// Version of the core, passed through from `annotate-core` (Swift: `coreVersion()`).
#[uniffi::export]
#[must_use]
pub fn core_version() -> String {
    annotate_core::version().to_owned()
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
            AnnotateError::Engine { detail } => Self::Engine(detail),
        }
    }
}

impl std::fmt::Display for AnnotateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        annotate_core::EngineError::from(self.clone()).fmt(f)
    }
}

impl std::error::Error for AnnotateError {}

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

    /// Renders a tile of a page as RGBA pixels.
    pub fn render_tile(&self, request: TileRequest) -> Result<Tile, AnnotateError> {
        Ok(self.inner.render_tile(&request.into())?.into())
    }
}
