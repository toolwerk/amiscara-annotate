//! Core logic of Amiscara Annotate: sync, anchoring, export and study logic.
//!
//! Runs unchanged on macOS, iOS, Linux, Windows and Android.

pub mod catalog;
pub mod documents;
pub mod index;
pub mod library;
pub mod markups;
pub mod reading;
pub mod session;
pub mod shelf;
pub mod style;
#[cfg(test)]
mod testing;

pub use annotate_engine::{
    EngineError, LinkTarget, OutlineEntry, OutlineTarget, PageSize, Rect, Tile, TileRequest,
};
pub use annotate_model::{ColorMeaning, ObjectId, StyleKind};
pub use catalog::{CatalogDocument, CatalogFolder, SortKey};
pub use documents::{DocumentError, DocumentPresence, document_facts, reconcile};
pub use index::{
    CharRange, DocumentHits, IndexError, IndexStatus, LibraryIndex, LibrarySearchResult, PageHit,
};
pub use library::{
    AppendResult, DATA_FOLDER, FileEntry, FileError, FileState, LOG_FOLDER, Library, LibraryFiles,
    LibrarySnapshot, LogTail,
};
pub use markups::{
    Annotator, Created, DocumentHandle, DocumentStatus, LibraryMarkups, Markup, MarkupError,
    OtherNote, SHAPE_LINE_WIDTH, Selection, ShapeGeometry, TEXTBOX_FONT_SIZE, Written,
    parse_version,
};
pub use reading::{
    MAX_READING_ENTRIES, READING_FILE, READING_VERSION, ReadingError, ReadingPosition,
    ReadingStore, ReadingView, ReadingZoom,
};
pub use session::{Document, PagePreview, Session};
pub use shelf::{Favorite, LibraryRecord, Recent, RecentTarget, Shelf, ShelfError};
pub use style::PageStyle;

/// Version of the core.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
