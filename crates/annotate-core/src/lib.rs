//! Core logic of Amiscara Annotate: sync, anchoring, export and study logic.
//!
//! Runs unchanged on macOS, iOS, Linux, Windows and Android.

pub mod catalog;
pub mod library;
pub mod reading;
pub mod session;
pub mod shelf;
pub mod style;

pub use annotate_engine::{
    EngineError, LinkTarget, OutlineEntry, OutlineTarget, PageSize, Tile, TileRequest,
};
pub use catalog::{CatalogDocument, CatalogFolder, SortKey};
pub use library::{
    AppendResult, DATA_FOLDER, FileEntry, FileError, FileState, LOG_FOLDER, Library, LibraryFiles,
    LibrarySnapshot, LogTail,
};
pub use reading::{
    MAX_READING_ENTRIES, READING_FILE, READING_VERSION, ReadingError, ReadingPosition,
    ReadingStore, ReadingView, ReadingZoom,
};
pub use session::{Document, Session};
pub use shelf::{Favorite, LibraryRecord, Recent, RecentTarget, Shelf, ShelfError};
pub use style::PageStyle;

/// Version of the core.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
