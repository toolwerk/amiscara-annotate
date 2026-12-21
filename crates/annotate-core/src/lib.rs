//! Core logic of Amiscara Annotate: sync, anchoring, export and study logic.
//!
//! Runs unchanged on macOS, iOS, Linux, Windows and Android.

pub mod catalog;
pub mod documents;
pub mod errorlog;
pub mod index;
pub mod library;
pub mod markups;
pub mod reading;
pub mod removed_devices;
pub mod session;
pub mod settings;
pub mod shelf;
pub mod style;
#[cfg(test)]
mod testing;
pub mod tools;

pub use annotate_anchor::{LineStep, TextLine};
pub use annotate_engine::{
    EngineError, JobError, LinkTarget, OutlineEntry, OutlineTarget, PageSize, Priority, Rect, Tile,
    TileRequest,
};
pub use annotate_export::{EXPORTS_FILE, ExportRecord, LiveExports, LiveExportsError, LiveTarget};
pub use annotate_export::{
    ExportAnnotation, ExportDocument, MAX_TEMPLATE_BYTES, NAMES as TEMPLATE_NAMES, STANDARD_NAME,
    STANDARD_TEMPLATE, Template, TemplateError, TemplateErrorKind, TemplateStore,
    TemplateStoreError, file_name,
};
pub use annotate_model::{
    ColorMeaning, DeviceId, InkTool, LinkError, ObjectId, OpenLink, StyleKind, parse_id,
};
pub use annotate_store::{BACKUP_FOLDER, BACKUP_KEEP, BackupEntry};
pub use annotate_store::{
    DeviceStatus, EntryState, LogGap, QuarantineEntry, QuarantineReason, RETIRED_DAYS, SILENT_DAYS,
    SyncStatus,
};
pub use catalog::{CatalogDocument, CatalogFolder, SortKey};
pub use documents::{DocumentError, DocumentPresence, document_facts, reconcile};
pub use errorlog::{ERROR_LOG_DAYS, ERROR_LOG_FILE, ErrorEntry, ErrorLevel, ErrorLog};
pub use index::{
    CharRange, DocumentHits, IndexError, IndexStatus, LibraryIndex, LibrarySearchResult, PageHit,
};
pub use library::{
    AppendResult, DATA_FOLDER, FileEntry, FileError, FileState, LOG_FOLDER, Library, LibraryFiles,
    LibrarySnapshot, LogTail,
};
pub use markups::{
    Annotator, Candidate, Created, DocumentHandle, DocumentStatus, Embedded, InkPoint, InkStroke,
    LibraryMarkups, MARKER_OPACITY, Markup, MarkupError, MarkupsRefreshed, Orphan, OrphanReason,
    OtherNote, PDF_LINE_WIDTH, PdfImport, Reanchoring, SHAPE_LINE_WIDTH, Selection, ShapeGeometry,
    Suggestion, TEXTBOX_FONT_SIZE, Written, parse_version, stores_tilt,
};
pub use markups::{Applied, READING_OFFSET_STEP, ReadPlace, ReadingNews, UndoStep};
pub use markups::{
    AuthorKey, Bookmark, CreatedBookmark, Facet, Facets, KindGroup, ListFilter, ListItem,
    ListResult, filter_list, normalize_tag,
};
pub use markups::{AutoEmbedded, EmbedCheck, EmbedDevice, EmbedSummary, EmbeddedOriginal, Undone};
pub use markups::{LibraryBackup, RestoredBackup, library_key};
pub use markups::{LiveProblem, LiveProblemKind, LiveReport};
pub use reading::{
    MAX_READING_ENTRIES, READING_FILE, READING_VERSION, ReadingError, ReadingPosition,
    ReadingStore, ReadingView, ReadingZoom,
};
pub use removed_devices::{REMOVED_DEVICES_FILE, RemovedDevice, RemovedDevices};
pub use session::{Document, LinkEntry, PagePreview, Session, TileJob};
pub use settings::{MAX_AUTHOR_CHARS, SETTINGS_FILE, SettingsError, SettingsStore};
pub use shelf::{Favorite, LibraryRecord, Recent, RecentTarget, Shelf, ShelfError};
pub use style::PageStyle;
pub use tools::{MAX_FAVORITES, Tool, ToolError, ToolFavorite, ToolSettings, ToolStore, ToolWidth};

/// Version of the core.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
