//! File access of a library: the trait the shell implements and the types it speaks in.
//!
//! The core never touches the file system of a library itself. It asks the shell of the
//! platform through [`LibraryFiles`]: on Apple devices the Swift side implements the trait
//! as a UniFFI foreign trait with `NSFileCoordinator` and `NSFilePresenter`, on Windows,
//! Linux and Android the shell uses the file system directly (`docs/datenkonzept.md`,
//! section 6.4). [`crate::FsFiles`] is that direct access.

use std::fmt;

/// Companion folder of a library, relative to its root (`docs/datenkonzept.md`, section 3).
/// Everything the app writes beside the PDFs lies below it.
pub const DATA_FOLDER: &str = "Amiscara Annotate/";

/// Folder of the log files inside a library, every file below it is a log file.
pub const LOG_FOLDER: &str = "Amiscara Annotate/log/";

/// Folder of the device entries inside a library, one `<device>.json` per device.
pub const DEVICES_FOLDER: &str = "Amiscara Annotate/devices/";

/// Whether a file of the library lies on the device.
///
/// A file in iCloud Drive is often evicted on the iPad: it shows up in the listing, but its
/// content has to be fetched first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// The content lies on the device and can be read.
    Local,
    /// Only the placeholder lies on the device, the content has to be fetched.
    NotDownloaded,
    /// The download has been asked for and has not arrived yet.
    Downloading,
}

/// One file of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// Size in bytes as the shell reports it, `0` while the file is not downloaded.
    pub size: u64,
    /// Time of the last change in milliseconds since 1970-01-01 UTC, `0` if the shell
    /// cannot tell. Together with `size` it tells the index whether a file changed.
    pub modified: u64,
    pub state: FileState,
}

/// Error of a file access. Carries only owned data, so it can cross the FFI boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// No file lies at this path.
    NotFound,
    /// The file is known but its content is not on the device yet.
    NotDownloaded,
    /// Any other failure of the file system or of the shell.
    Io(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("file not found"),
            Self::NotDownloaded => f.write_str("file not downloaded"),
            Self::Io(detail) => write!(f, "file error: {detail}"),
        }
    }
}

impl std::error::Error for FileError {}

/// File access of one library, implemented by the shell of the platform.
///
/// Every path is relative to the root of the library, parts separated by `/`. The core calls
/// these methods while it holds its own lock, so an implementation must never call back into
/// the core.
pub trait LibraryFiles: Send + Sync {
    /// All files of the library, folders walked recursively, folders themselves left out.
    fn list(&self) -> Result<Vec<FileEntry>, FileError>;

    /// The files below `folder`, walked recursively like [`LibraryFiles::list`], paths
    /// relative to the root of the library. `folder` is relative to the root and ends in
    /// `/`; a folder that does not exist yields no files. The store lists only its logs
    /// this way, so a change in a large library does not walk every PDF (#35).
    ///
    /// The default filters [`LibraryFiles::list`]; an implementation that can walk one
    /// folder alone should do that instead.
    fn list_folder(&self, folder: &str) -> Result<Vec<FileEntry>, FileError> {
        Ok(self
            .list()?
            .into_iter()
            .filter(|entry| entry.path.starts_with(folder))
            .collect())
    }

    /// Whether the folder `folder` lies in the library (#238). `folder` is relative to the
    /// root and ends in `/`. A folder with evicted files counts as there. The store asks
    /// this for its companion folder before it writes or takes a new device id: a library
    /// that is not reachable (unmounted volume, folder moved away) looks the same as an
    /// own log that a sync service cut, and must not be taken for one.
    ///
    /// The default asks [`LibraryFiles::list_folder`] whether the folder holds a file; an
    /// implementation that can look at the folder alone should do that instead.
    fn folder_exists(&self, folder: &str) -> Result<bool, FileError> {
        Ok(!self.list_folder(folder)?.is_empty())
    }

    /// Reads the file from `offset` to its end. An `offset` at or past the end yields no bytes.
    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError>;

    /// Appends `data` to the file, creating it and its folders if needed.
    ///
    /// The bytes are on the disk when the call returns (`docs/datenkonzept.md`, section 6.4).
    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError>;

    /// Creates the file with `data`, and its folders if needed, but only if nothing lies
    /// at `path`, an evicted file included (#157).
    ///
    /// `Ok(true)` if this call created the file; the bytes are on the disk then, as after
    /// [`LibraryFiles::append`]. `Ok(false)` if something was there already; nothing has
    /// been written. Of two calls at the same time on this device exactly one gets
    /// `Ok(true)`. Across devices no sync service can promise that: two devices that create
    /// the same file before the service has brought the other one's both get `Ok(true)`.
    ///
    /// There is no default: checking first and appending then would open the gap between
    /// the two again.
    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError>;

    /// Puts `data` as the whole content of the file at `path`, creating it and its folders
    /// if needed, also over an evicted file (#36).
    ///
    /// A reader sees the old content or the new one, never a piece: the bytes go to a
    /// temporary file in the same folder first, which then takes the place of the file.
    /// The new content is on the disk when the call returns, as after
    /// [`LibraryFiles::append`]. The file keeps its permissions; one the user made read-only
    /// is not replaced ([`FileError::Io`]). Only for files that one
    /// device alone writes, such as its entry in `devices/`, a file of the live export in its
    /// target folder (#43) or a PDF the embedding device embeds into (#47); a log is never
    /// replaced.
    ///
    /// There is no default: appending cannot replace a file.
    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError>;

    /// Deletes the file at `path`, an evicted file included together with its placeholder
    /// (#186). Folders stay, also when they are empty then.
    ///
    /// `Ok(true)` if this call deleted the file; the deletion is on the disk then, as the
    /// bytes after [`LibraryFiles::append`]. `Ok(false)` if nothing lay at `path`. Only for
    /// files the store may delete by the data concept: conflict copies of the own log once
    /// their lines are safe, and the compacted state of an earlier id of this device.
    ///
    /// There is no default: no other method can delete.
    fn remove(&self, path: &str) -> Result<bool, FileError>;

    /// Asks the system to fetch the content of an evicted file. Returns as soon as the
    /// request is placed, not when the file has arrived.
    fn start_download(&self, path: &str) -> Result<(), FileError>;
}
