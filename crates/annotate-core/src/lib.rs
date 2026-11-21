//! Core logic of Amiscara Annotate: sync, anchoring, export and study logic.
//!
//! Runs unchanged on macOS, iOS, Linux, Windows and Android.

pub mod library;
pub mod session;

pub use annotate_engine::{EngineError, PageSize, Tile, TileRequest};
pub use library::{
    FileEntry, FileError, FileState, Library, LibraryFiles, LibrarySnapshot, LogTail,
};
pub use session::{Document, Session};

/// Version of the core.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
