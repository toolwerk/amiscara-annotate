//! Store of Amiscara Annotate: the id of this device, the file access of a library and the
//! own logs (`docs/store.md`, data concept, sections 3, 6.1, 6.2 and 6.4).
//!
//! The store never writes into the log of another device. Each device appends only to
//! `log/<device>/<yyyy-mm>.jsonl` and reports a line as written once it is on the disk.

pub mod clock;
pub mod device;
pub mod files;
pub mod fs;
pub mod log;
#[cfg(test)]
mod testing;

pub use clock::{SystemClock, WallClock, date_of, month_of};
pub use device::{DEVICE_FILE, DeviceError, DeviceIdentity};
pub use files::{
    DATA_FOLDER, DEVICES_FOLDER, FileEntry, FileError, FileState, LOG_FOLDER, LibraryFiles,
};
pub use fs::FsFiles;
pub use log::{Appended, Change, LogStore, StoreError, device_entry_path, log_path};
