//! Store of Amiscara Annotate: the id of this device, the file access of a library, its id,
//! the own logs and the local state (`docs/store.md`, data concept, sections 3, 6.1 to 6.4,
//! 7 and 15).
//!
//! The store never writes into the log of another device. Each device appends only to
//! `log/<device>/<yyyy-mm>.jsonl` and reports a line as written once it is on the disk.
//! The merged state of all devices is a cache in SQLite ([`LocalState`]) that can be built
//! again from the logs at any time; [`LibraryStore`] writes and queries through both.

pub mod backup;
pub mod clock;
pub mod device;
pub mod documents;
pub mod files;
pub mod fs;
pub mod library;
pub mod log;
pub mod snapshot;
pub mod state;
pub mod store;
#[cfg(test)]
mod testing;

pub use backup::{
    BACKUP_FOLDER, BACKUP_KEEP, BackupEntry, MAX_BACKUP_BYTES, backup_path, list_backups,
    list_log_backups, log_backup_path,
};
pub use clock::{DAY_MS, SystemClock, WallClock, date_of, days_of, month_of, time_of};
pub use device::{DEVICE_FILE, DeviceError, DeviceIdentity};
pub use documents::{
    DocumentFacts, FINGERPRINT_MIN_CHARS, FINGERPRINT_PAGE_CHARS, FINGERPRINT_PAGES,
    MissingDocument, Recognition, normalize_path, sha256_hex, text_fingerprint,
};
pub use files::{
    DATA_FOLDER, DEVICES_FOLDER, FileEntry, FileError, FileState, LOG_FOLDER, LibraryFiles,
};
pub use fs::FsFiles;
pub use library::{
    LIBRARY_FILE, LIBRARY_FORMAT, README_FILE, companion_data, create_library_files,
    library_copies, read_library_format, read_library_id,
};
pub use log::{
    Appended, Change, DeviceEntry, LibraryCreation, LogStore, StoreError, device_entry_path,
    log_path,
};
pub use snapshot::{SNAPSHOT_FORMAT, STATE_FOLDER, SnapshotError, state_path};
pub use state::{
    DocumentRow, KnownLog, LocalState, QuarantineEntry, QuarantineReason, Refreshed, STATE_FILE,
    STATE_SCHEMA, TrashEntry,
};
pub use store::sync::{DeviceStatus, EntryState, LogGap, RETIRED_DAYS, SILENT_DAYS, SyncStatus};
pub use store::{
    LIBRARY_CHANGED, LOG_BACKUP_FORMAT, LibraryStore, Restored, RestoredLines, TRASH_DAYS, Written,
};
