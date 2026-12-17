//! Daily backups of the merged state in the data folder of the app (#39, data concept,
//! section 10, `docs/store.md`, "Sicherung").
//!
//! A backup is a file `backup/<yyyy-mm-dd>/<library>.jsonl.zst` in the form of the
//! compacted state (data concept 7.1): the merged state of all devices as this device sees
//! it. The data folder is not synchronized, so a backup survives a companion folder that a
//! device deleted and a sync service deleted everywhere. The app keeps the
//! [`BACKUP_KEEP`] latest backups per library, not the backups of the last days, so the
//! last one of a library not opened for weeks is still there when it is opened again.
//!
//! Beside it lies the backup of the own log lines, `<library>.logs.jsonl.zst` (#58,
//! `crate::store` in `store/log_backup.rs`), kept the same way on its own.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Folder of the backups in the data folder of the app.
pub const BACKUP_FOLDER: &str = "backup";

/// Backups kept per library, the latest ones.
pub const BACKUP_KEEP: usize = 14;

/// Largest backup that is played back, in bytes (#255): a larger file is refused before it
/// is read into memory.
pub const MAX_BACKUP_BYTES: u64 = 256 * 1024 * 1024;

/// End of the name of a backup.
const SUFFIX: &str = ".jsonl.zst";

/// End of the name of a backup of the own log lines (#58).
const LOG_SUFFIX: &str = ".logs.jsonl.zst";

/// One backup in the folder of the backups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    /// Day it was written, `yyyy-mm-dd` in UTC.
    pub date: String,
    /// Id of the library as in `library.json`.
    pub library: String,
    /// Path of the file.
    pub path: PathBuf,
    /// Size of the file in bytes.
    pub size: u64,
}

/// Path of the backup of `library` on `date` in the folder of the backups `dir`.
#[must_use]
pub fn backup_path(dir: &Path, date: &str, library: &str) -> PathBuf {
    dir.join(date).join(format!("{library}{SUFFIX}"))
}

/// Path of the backup of the own log lines of `library` on `date` in the folder of the
/// backups `dir` (#58).
#[must_use]
pub fn log_backup_path(dir: &Path, date: &str, library: &str) -> PathBuf {
    dir.join(date).join(format!("{library}{LOG_SUFFIX}"))
}

/// Whether `name` is a day `yyyy-mm-dd`.
fn is_date(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, byte)| match i {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// Whether `library` is a library id as the store writes it, a UUID in lowercase with
/// hyphens. Only such an id names a backup: an id from `library.json`, which any device of
/// the library can write, never leads out of the folder of the backups (`..`, `/`), and
/// every backup written is one [`list_backups`] and [`prune`] find.
pub(crate) fn is_library_id(library: &str) -> bool {
    uuid::Uuid::parse_str(library).is_ok_and(|id| id.hyphenated().to_string() == library)
}

/// The library of a backup `<uuid>.jsonl.zst`, the id written as `library.json` has it;
/// `None` for any other name (temporary files, copies).
fn library_of(name: &str) -> Option<String> {
    let stem = name.strip_suffix(SUFFIX)?;
    is_library_id(stem).then(|| stem.to_owned())
}

/// The library of a backup of the own log lines `<uuid>.logs.jsonl.zst`; `None` for any
/// other name.
fn log_library_of(name: &str) -> Option<String> {
    let stem = name.strip_suffix(LOG_SUFFIX)?;
    is_library_id(stem).then(|| stem.to_owned())
}

/// The backups in `dir`, latest day first, then by library. Folders that are no day and
/// files that are no backup are passed over; a missing folder has none.
///
/// # Errors
///
/// The error of reading a folder other than a missing one.
pub fn list_backups(dir: &Path) -> io::Result<Vec<BackupEntry>> {
    list_with(dir, library_of)
}

/// The backups of the own log lines in `dir` (#58), in the order of [`list_backups`],
/// which passes them over.
///
/// # Errors
///
/// As [`list_backups`].
pub fn list_log_backups(dir: &Path) -> io::Result<Vec<BackupEntry>> {
    list_with(dir, log_library_of)
}

/// The files in the day folders of `dir` whose name `library` turns into a library id.
fn list_with(dir: &Path, library: fn(&str) -> Option<String>) -> io::Result<Vec<BackupEntry>> {
    let days = match fs::read_dir(dir) {
        Ok(days) => days,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut entries = Vec::new();
    for day in days {
        let day = day?;
        let Some(date) = day.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !is_date(&date) || !day.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(day.path())? {
            let file = file?;
            let Some(library) = file.file_name().to_str().and_then(library) else {
                continue;
            };
            let meta = file.metadata()?;
            if !meta.is_file() {
                continue;
            }
            entries.push(BackupEntry {
                date: date.clone(),
                library,
                path: file.path(),
                size: meta.len(),
            });
        }
    }
    entries.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.library.cmp(&b.library)));
    Ok(entries)
}

/// Writes `bytes` to `path` as a whole: into a temporary file of its own beside it (a name
/// per process and call, so two passes at once never write into the same one), onto the
/// disk, then renamed into place, so no reader sees a part. Under Unix the folder of the
/// file and the one above it go onto the disk as well, so a new day folder survives a
/// crash with its file.
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("backup without folder"))?;
    fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("backup without name"))?;
    let tmp = parent.join(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    #[cfg(unix)]
    {
        // A failure here costs at most the rename after a crash: no error.
        for folder in [Some(parent), parent.parent()].into_iter().flatten() {
            let _ = fs::File::open(folder).and_then(|dir| dir.sync_all());
        }
    }
    Ok(())
}

/// Deletes the backups of `library` in `dir` but the [`BACKUP_KEEP`] latest, and the day
/// folders left empty by that. Other libraries and other files stay.
///
/// # Errors
///
/// The error of listing or deleting.
pub(crate) fn prune(dir: &Path, library: &str) -> io::Result<()> {
    prune_entries(list_backups(dir)?, library)
}

/// [`prune`] for the backups of the own log lines (#58): the [`BACKUP_KEEP`] latest of
/// `library` stay, counted apart from the backups of the merged state.
///
/// # Errors
///
/// The error of listing or deleting.
pub(crate) fn prune_logs(dir: &Path, library: &str) -> io::Result<()> {
    prune_entries(list_log_backups(dir)?, library)
}

fn prune_entries(entries: Vec<BackupEntry>, library: &str) -> io::Result<()> {
    let old = entries
        .into_iter()
        .filter(|entry| entry.library == library)
        .skip(BACKUP_KEEP);
    for entry in old {
        fs::remove_file(&entry.path)?;
        if let Some(day) = entry.path.parent() {
            // Only an empty folder goes; one with other files is no error.
            let _ = fs::remove_dir(day);
        }
    }
    Ok(())
}
