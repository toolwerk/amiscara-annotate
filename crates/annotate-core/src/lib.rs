//! Core logic of Amiscara Annotate: sync, anchoring, export and study logic.
//!
//! Runs unchanged on macOS, iOS, Linux, Windows and Android.

pub mod index;
pub mod library;
pub mod reading;
pub mod session;
pub mod style;
#[cfg(test)]
mod testing;

pub use annotate_engine::{
    EngineError, LinkTarget, OutlineEntry, OutlineTarget, PageSize, Tile, TileRequest,
};
pub use index::{
    CharRange, DocumentHits, IndexError, IndexStatus, LibraryIndex, LibrarySearchResult, PageHit,
};
pub use library::{
    AppendResult, DATA_FOLDER, FileEntry, FileError, FileState, LOG_FOLDER, Library, LibraryFiles,
    LibrarySnapshot, LogTail,
};
pub use reading::{
    MAX_READING_ENTRIES, READING_FILE, READING_VERSION, ReadingError, ReadingPosition,
    ReadingStore, ReadingView, ReadingZoom,
};
pub use session::{Document, Session};
pub use style::PageStyle;

/// Version of the core.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
