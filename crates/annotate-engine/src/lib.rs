//! PDF engine abstraction for Amiscara Annotate.
//!
//! [`PdfEngine`] wraps rendering, image boxes, outline, links, page text, search and the ids
//! of a document (`/ID`, info dictionary) behind a trait so the core stays
//! engine-neutral. The trait exchanges only plain data ([`types`]): no pointers, tiles as
//! bytes. That keeps it usable across a process boundary, for example when rendering moves
//! into a separate service later.
//!
//! [`PdfiumEngine`] implements it with PDFium through `pdfium-render`. This crate is the only
//! one that knows PDFium, and its module `raw` the only place of the workspace with unsafe
//! code: calls `pdfium-render` does not wrap, or wraps in a way that does not fit (the ids
//! of a document, the annotations of a page; reasons there).
//!
//! [`RenderWorker`] runs all calls to an engine on one thread, ordered by [`Priority`], with
//! cancellation, page tiles and an in-memory tile cache (see [`worker`]).

mod error;
mod pdfium;
mod raw;
pub mod types;
pub mod worker;

use std::path::Path;

pub use error::EngineError;
pub use pdfium::PdfiumEngine;
pub use types::{
    AnnotationSubtype, DocumentId, LinkTarget, OutlineEntry, OutlineTarget, PageFrame, PageLink,
    PageSize, PageText, PdfAnnotation, Rect, SearchHit, SearchOptions, TextChar, Tile, TileRequest,
};
pub use worker::{
    Canceller, JobError, Priority, RenderWorker, Ticket, TileCoord, TileGrid, WorkerConfig,
    WorkerDocument,
};

/// Version of PDFium the workspace is built and tested with: the release tag of the
/// binaries in `vendor/pdfium.lock`. An anchor names it in `engine` (data concept, 5.2).
/// Change both together; a test compares them.
pub const PDFIUM_VERSION: &str = "chromium/8165";

/// A PDF engine: opens documents and answers page size, tiles, text and search.
///
/// Page indexes start at 0. Coordinates are points of the displayed page (see [`types`]).
/// The trait is object safe, so callers can hold a `Box<dyn PdfEngine>`.
pub trait PdfEngine: Send {
    /// Opens a PDF file. `password` unlocks an encrypted document.
    fn open_file(&mut self, path: &Path, password: Option<&str>)
    -> Result<DocumentId, EngineError>;

    /// Opens a PDF from memory. The engine keeps the bytes until `close`.
    fn open_bytes(
        &mut self,
        bytes: Vec<u8>,
        password: Option<&str>,
    ) -> Result<DocumentId, EngineError>;

    /// Closes a document. Its id stays invalid afterwards.
    fn close(&mut self, document: DocumentId) -> Result<(), EngineError>;

    /// Number of pages.
    fn page_count(&self, document: DocumentId) -> Result<u32, EngineError>;

    /// Size of the displayed page in points.
    fn page_size(&self, document: DocumentId, page: u32) -> Result<PageSize, EngineError>;

    /// Renders a tile of a page with annotations and form fields. Pixels outside the page
    /// are opaque white.
    fn render_tile(&self, document: DocumentId, request: &TileRequest)
    -> Result<Tile, EngineError>;

    /// Boxes of the images on a page, in points of the displayed page and clipped to it.
    ///
    /// Covers image objects on the page and inside form XObjects, each as the rectangle
    /// enclosing its transformed corners. Empty boxes are left out.
    fn image_rects(&self, document: DocumentId, page: u32) -> Result<Vec<Rect>, EngineError>;

    /// The outline (bookmarks) of the document, flat in reading order: depth first, a child
    /// right after its parent, `level` 0 for the top entries. Empty if the PDF has none.
    fn outline(&self, document: DocumentId) -> Result<Vec<OutlineEntry>, EngineError>;

    /// Links on a page that lead to a place in the document or to an address, in the order
    /// of the page. Their areas are clipped to the page; links with an empty area, with
    /// other actions (files, programs, scripts) or with a target page beyond the document
    /// are left out.
    fn page_links(&self, document: DocumentId, page: u32) -> Result<Vec<PageLink>, EngineError>;

    /// All characters of a page with their boxes.
    fn page_text(&self, document: DocumentId, page: u32) -> Result<PageText, EngineError>;

    /// Matches of `query` on one page, in reading order of the engine.
    fn search_page(
        &self,
        document: DocumentId,
        page: u32,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<SearchHit>, EngineError>;

    /// The first part of the document id (`/ID` in the trailer) as bytes, `None` if the
    /// PDF has none. Most programs keep it when they change a file (data concept, 4).
    /// An engine that cannot read it answers `None`.
    fn file_id(&self, document: DocumentId) -> Result<Option<Vec<u8>>, EngineError> {
        let _ = document;
        Ok(None)
    }

    /// The text under `key` in the info dictionary of the PDF, `None` if it is missing or
    /// empty. The app reads its embedded id from `/AmiscaraDocID` (data concept, 4). An
    /// engine that cannot read it answers `None`.
    fn info_text(&self, document: DocumentId, key: &str) -> Result<Option<String>, EngineError> {
        let _ = (document, key);
        Ok(None)
    }

    /// Whether the PDF allows copying its text (rights flags, data concept 12). Without
    /// encryption, or opened with the owner password, every right is granted. The core
    /// leaves quotes out of every export when copying is denied. An engine that cannot read
    /// the rights answers `true`.
    fn copy_allowed(&self, document: DocumentId) -> Result<bool, EngineError> {
        let _ = document;
        Ok(true)
    }

    /// The annotations that stand in the PDF on `page`, in the order of `/Annots`, at most
    /// 4096; places in PDF page space (see [`PdfAnnotation`]). Every kind is listed, also
    /// links, form fields and pop-ups. An engine that cannot read them answers none.
    fn page_annotations(
        &self,
        document: DocumentId,
        page: u32,
    ) -> Result<Vec<PdfAnnotation>, EngineError> {
        let _ = (document, page);
        Ok(Vec::new())
    }

    /// Hides the annotations of `page` at the positions `indexes` of `/Annots` (see
    /// [`PdfAnnotation::index`]) from rendering, because the app draws them itself. Only in
    /// memory: the file is never written, and the next opening shows them again. A position
    /// the page does not have is skipped. An engine that cannot hide them does nothing.
    fn hide_annotations(
        &mut self,
        document: DocumentId,
        page: u32,
        indexes: &[u32],
    ) -> Result<(), EngineError> {
        let _ = (document, page, indexes);
        Ok(())
    }

    /// Matches of `query` on all pages, page by page.
    fn search_document(
        &self,
        document: DocumentId,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<SearchHit>, EngineError> {
        let mut hits = Vec::new();
        for page in 0..self.page_count(document)? {
            hits.extend(self.search_page(document, page, query, options)?);
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdfium_version_matches_the_lock_file() -> Result<(), Box<dyn std::error::Error>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium.lock");
        let lock = std::fs::read_to_string(&path)?;
        let tag = lock
            .lines()
            .find_map(|line| line.strip_prefix("tag "))
            .ok_or("no line `tag` in vendor/pdfium.lock")?;
        assert_eq!(PDFIUM_VERSION, tag.trim());
        Ok(())
    }
}
