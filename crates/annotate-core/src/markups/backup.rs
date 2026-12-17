//! The daily backups of the merged state in the data folder of the app and playing one
//! back (#39, data concept, section 10, `docs/store.md`, "Sicherung").
//!
//! The store writes the backup of every library it opens through [`Annotator`] once a day
//! after a whole pass, the store of single files (`single/`) included. Playing back is a
//! wish of the user: the view "Sync" of a library offers the backups of that library
//! ([`LibraryMarkups::backups`], #255).

use std::io::Read;
use std::path::Path;

use annotate_model::{ColorMeaning, ObjectId};
use annotate_store::{
    BackupEntry, FileError, LIBRARY_CHANGED, LIBRARY_FILE, LibraryFiles, MAX_BACKUP_BYTES,
    StoreError, list_backups, log_backup_path, read_library_id,
};

use super::{Annotator, LibraryMarkups, MarkupError};

/// A backup of one library, for the view "Sync" (#255).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryBackup {
    /// The file with its day and size.
    pub entry: BackupEntry,
    /// The backup is of the id the library had before its local state was built again
    /// for another one, as after a lost companion folder, not of the id it has now.
    pub earlier: bool,
}

/// The id in `library.json` of the library behind `files` (#255), as the backups name it;
/// `None` if the file is missing, evicted, cannot be read or holds no id. Reads only that
/// file, so the app can compare libraries it has not opened.
#[must_use]
pub fn library_key(files: &dyn LibraryFiles) -> Option<String> {
    read_library_id(files).ok().flatten()
}

/// What playing back a backup did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoredBackup {
    /// Objects written back into the own log.
    pub written: usize,
    /// Objects of the backup passed over (still known to the library, deleted for good,
    /// or of a type that is not played back).
    pub skipped: usize,
    /// Logs of the library that were evicted, unreadable or waited at a line in transfer:
    /// then nothing was written, and the same call works once they are read.
    pub waiting: Vec<String>,
    /// Whether the colors of the backup became the colors of the library.
    pub colors: bool,
    /// Own log lines brought back unchanged from the backup of the own logs of the same
    /// day (#58), before the objects.
    pub lines: usize,
}

impl Annotator {
    /// The backups in the data folder of the app, latest day first, of every library.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Io`] if the folder of the backups cannot be read.
    pub fn backups(&self) -> Result<Vec<BackupEntry>, MarkupError> {
        list_backups(&self.backups).map_err(|err| MarkupError::Io(format!("backups: {err}")))
    }
}

impl LibraryMarkups {
    /// The backups of this library (#255), latest day first, on one day that of the
    /// current id first: those of the id in
    /// `library.json` (as at opening while it cannot be read) and those of the id before
    /// a lost companion folder ([`annotate_store::LibraryStore::previous_library`],
    /// [`LibraryBackup::earlier`]). Backups of other libraries are left out; without an id
    /// the list holds only those of the earlier one.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Io`] if the folder of the backups cannot be read,
    /// [`MarkupError::Store`] if the local state fails.
    pub fn backups(&self) -> Result<Vec<LibraryBackup>, MarkupError> {
        let current = Some(self.library_key()).filter(|key| !key.is_empty());
        let previous = self
            .store
            .previous_library()?
            .filter(|previous| Some(previous) != current.as_ref());
        let mut list: Vec<LibraryBackup> = list_backups(&self.backups)
            .map_err(|err| MarkupError::Io(format!("backups: {err}")))?
            .into_iter()
            .filter_map(|entry| {
                let earlier = if current.as_ref() == Some(&entry.library) {
                    false
                } else if previous.as_ref() == Some(&entry.library) {
                    true
                } else {
                    return None;
                };
                Some(LibraryBackup { entry, earlier })
            })
            .collect();
        // On the same day the backup of the current id first.
        list.sort_by(|a, b| {
            b.entry
                .date
                .cmp(&a.entry.date)
                .then(a.earlier.cmp(&b.earlier))
        });
        Ok(list)
    }

    /// Plays the backup at `path` back into this library (#39,
    /// [`annotate_store::LibraryStore::restore_backup`]): every document, annotation and
    /// anchor the library does not know any more comes back as a change of this device.
    /// The colors of the backup come back only if the library has none of its own, that is
    /// only the colors passed at opening, as a library created again after its companion
    /// folder was lost ([`RestoredBackup::colors`]). Without `library.json`, or with another
    /// one than at opening (than the local state was built for, if it could not be read
    /// then), nothing is played back: open the library again, with `create` after a lost
    /// companion folder.
    ///
    /// Only a backup that [`Self::backups`] names is played back (#255), and no more than
    /// [`MAX_BACKUP_BYTES`] of it are read.
    ///
    /// Lies the backup of the own log lines of the same day and library beside it (#58),
    /// its lines that no file of the library holds any more come back first, unchanged
    /// with their number and time ([`annotate_store::LibraryStore::restore_log_lines`],
    /// [`RestoredBackup::lines`]); so the objects of the state come back with their
    /// history, and only what the logs do not bring is written anew. An unusable backup
    /// of the logs is passed over.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Io`] if the file cannot be read, [`MarkupError::Store`] with the
    /// errors of playing back ([`annotate_store::StoreError::Backup`] for an unusable
    /// file, for one larger than [`MAX_BACKUP_BYTES`] by its size before it is read and
    /// for a path that is no backup of this library, #255; [`StoreError::NotDownloaded`]
    /// while `library.json` is not on the device, whose download is asked for; the error of
    /// reading `library.json`), [`MarkupError::Invalid`] for colors against the rules of
    /// the format.
    pub fn restore_backup(&self, path: &Path) -> Result<RestoredBackup, MarkupError> {
        // Another id than at opening: the list follows `library.json` already, the local
        // state not yet. Said first, so the app can name the next step (#255). A file that
        // cannot be read says so instead.
        let now = match read_library_id(&*self.files) {
            Ok(id) => id.and_then(|id| format!("urn:uuid:{id}").parse::<ObjectId>().ok()),
            Err(FileError::NotDownloaded) => {
                let _ = self.files.start_download(LIBRARY_FILE);
                return Err(StoreError::NotDownloaded(LIBRARY_FILE.into()).into());
            }
            Err(err) => return Err(StoreError::from(err).into()),
        };
        // Without an id from opening (`library.json` evicted or half then) the id the local
        // state was built for counts, so a file that has come since is no change.
        let opened = match self.opened_library {
            Some(id) => Some(id),
            None => self
                .store
                .library()?
                .and_then(|id| format!("urn:uuid:{id}").parse::<ObjectId>().ok()),
        };
        if now != opened {
            return Err(StoreError::Backup(LIBRARY_CHANGED.into()).into());
        }
        let Some(backup) = self
            .backups()?
            .into_iter()
            .find(|backup| backup.entry.path == path)
        else {
            return Err(StoreError::Backup(format!(
                "{} is no backup of this library",
                path.display()
            ))
            .into());
        };
        let bytes = read_backup_file(path)?;
        // The own log lines of the same day first: the objects they bring count as known.
        let logs = log_backup_path(&self.backups, &backup.entry.date, &backup.entry.library);
        let lines = if logs.is_file() {
            match read_backup_file(&logs) {
                Ok(log_bytes) => match self.store.restore_log_lines(&log_bytes) {
                    Ok(restored) => restored.lines(),
                    Err(StoreError::Backup(_)) => 0,
                    Err(err) => return Err(err.into()),
                },
                Err(MarkupError::Store(StoreError::Backup(_))) => 0,
                Err(err) => return Err(err),
            }
        } else {
            0
        };
        let restored = self.store.restore_backup(&bytes)?;
        let mut result = RestoredBackup {
            written: restored.written,
            skipped: restored.skipped,
            waiting: restored.waiting,
            colors: false,
            lines,
        };
        let colors = restored
            .colors
            .and_then(|value| serde_json::from_value::<Vec<ColorMeaning>>(value).ok())
            .filter(|colors| !colors.is_empty());
        if let Some(colors) = colors
            && self.library_id().is_some()
            && self.colors()? == self.defaults
            && colors != self.defaults
        {
            self.set_colors(&colors)?;
            result.colors = true;
        }
        Ok(result)
    }
}

/// The bytes of the backup at `path`, at most [`MAX_BACKUP_BYTES`] of them.
fn read_backup_file(path: &Path) -> Result<Vec<u8>, MarkupError> {
    let io = |err: std::io::Error| MarkupError::Io(format!("backup {}: {err}", path.display()));
    // By its size first, so a large file is refused before anything of it is read.
    let size = std::fs::metadata(path).map_err(io)?.len();
    if size > MAX_BACKUP_BYTES {
        return Err(StoreError::Backup(format!(
            "backup of {size} bytes, larger than {MAX_BACKUP_BYTES}"
        ))
        .into());
    }
    // Read with the limit as well: the file may grow after the look.
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BACKUP_BYTES + 1).read_to_end(&mut bytes))
        .map_err(io)?;
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err(
            StoreError::Backup(format!("backup larger than {MAX_BACKUP_BYTES} bytes")).into(),
        );
    }
    Ok(bytes)
}
