//! One library as the app sees it: the own logs ([`LogStore`]) and the merged state of
//! all devices ([`LocalState`]) behind one lock (`docs/store.md`).
//!
//! Every change goes through [`LibraryStore::write`]: first into the own log, then into
//! the local state. Markups (#27), documents (#25, [`LibraryStore::recognize`] and the
//! methods beside it) and taking over PDF annotations (#32) write and query here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use annotate_model::{
    DeviceId, Hlc, LineError, ObjectId, ObjectState, ObjectStatus, ObjectType, Op,
};

use crate::clock::{WallClock, date_of};
use crate::device::DeviceIdentity;
use crate::files::{FileError, FileState, LOG_FOLDER, LibraryFiles};
use crate::library::{LIBRARY_FILE, read_library_id};
use crate::log::{
    Appended, Change, LibraryCreation, LogStore, MAX_AHEAD_MS, StoreError, evicted, log_file,
};
use crate::snapshot::{STATE_FOLDER, SnapshotError, state_file, state_path};
use crate::state::{Imported, LocalState, QuarantineEntry, Refresh, Refreshed, TrashEntry};

/// Days an object lies in the trash before every device deletes it for good (data
/// concept, section 15).
pub const TRASH_DAYS: u64 = 30;

const TRASH_MS: u64 = TRASH_DAYS * 86_400_000;

/// How long an empty local state waits for an evicted compacted state to arrive, from the
/// first request in this process, before it reads all logs instead (#38).
pub const SNAPSHOT_WAIT_MS: u64 = 60_000;

/// A compacted state of one local state: its folder and the path of the file.
type AskedKey = (PathBuf, String);

/// Compacted states whose download has been asked for in this process, by local state and
/// path: when first asked, and whether the request went through.
static SNAPSHOT_ASKED: LazyLock<Mutex<HashMap<AskedKey, (u64, bool)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// What an empty local state starts from.
enum Start {
    /// The logs, as without a compacted state.
    Logs,
    /// This compacted state, with what it brought.
    State(String, Imported),
    /// Nothing yet: this compacted state is evicted and asked for.
    Waiting(String),
}

/// A change that is in the own log.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    /// The line as written.
    pub appended: Appended,
    /// State of the object after the change; `None` for an anchor whose annotation is
    /// deleted for good. If the local state failed, the state before the change with the
    /// line applied in memory (without the rule for anchors), `None` if even the state
    /// before could not be read.
    pub state: Option<ObjectState>,
    /// Why the local state did not take the change, if it did not. The change counts as
    /// made anyway: it is in the log, and the next [`LibraryStore::refresh`] reads it.
    pub cache_error: Option<StoreError>,
}

/// Whether a change sets the note text of an annotation.
fn sets_body(change: &Change) -> bool {
    change.t == ObjectType::Annotation
        && matches!(change.op, Op::Put | Op::Patch)
        && change
            .data
            .as_ref()
            .is_some_and(|data| data.contains_key("body"))
}

/// One library: own logs and local state. One store per library and process.
pub struct LibraryStore {
    files: Arc<dyn LibraryFiles>,
    log: LogStore,
    clock: Arc<dyn WallClock>,
    state: Mutex<LocalState>,
    /// What the pass at opening found, until [`Self::take_opening_pass`] takes it.
    opening: Mutex<Option<Refreshed>>,
    /// Folder of the daily backups in the data folder of the app, if this store writes
    /// them (#39, [`crate::backup`]).
    backups: Option<PathBuf>,
    /// The day whose backup is written or found current in this process, so a pass does
    /// not read the file again on that day.
    backup_day: Mutex<Option<String>>,
    /// Why the last try to write the backup failed (#255, [`Self::backup_error`]).
    backup_failed: Mutex<Option<String>>,
    /// The day whose backup of the own log lines is written or found in this process
    /// (#58): lost lines are brought back on the first whole pass of a day only.
    log_backup_day: Mutex<Option<String>>,
    /// The day lost own log lines were last looked for in this process (#58).
    log_restore_day: Mutex<Option<String>>,
}

impl LibraryStore {
    /// Opens the library behind `files` with its local state in `cache_dir`, the cache
    /// folder of this library, and reads what is new in the logs ([`Self::refresh`]).
    ///
    /// # Errors
    ///
    /// The errors of [`LogStore::open`]; [`StoreError::NotDownloaded`] if `library.json`
    /// is evicted (its download is asked for, open again once it is local);
    /// [`StoreError::Cache`] if the local state cannot be used; the errors of reading the
    /// logs.
    pub fn open(
        files: Arc<dyn LibraryFiles>,
        identity: Arc<DeviceIdentity>,
        clock: Arc<dyn WallClock>,
        cache_dir: &Path,
    ) -> Result<Self, StoreError> {
        Self::open_with(files, identity, clock, cache_dir, LibraryCreation::Always)
    }

    /// Opens like [`Self::open`], creating `library.json` only as `creation` says
    /// ([`LogStore::open_with`], #193). Without `library.json` the local state has no
    /// library id: no compacted state is taken over or written, and the id is taken on
    /// the next opening after `library.json` has come.
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_with(
        files: Arc<dyn LibraryFiles>,
        identity: Arc<DeviceIdentity>,
        clock: Arc<dyn WallClock>,
        cache_dir: &Path,
        creation: LibraryCreation,
    ) -> Result<Self, StoreError> {
        Self::open_with_backups(files, identity, clock, cache_dir, creation, None)
    }

    /// Opens like [`Self::open_with`] and writes the daily backup of the merged state into
    /// `backups`, the folder of the backups in the data folder of the app (#39,
    /// [`crate::backup`]), at the end of every whole pass ([`Self::refresh`]).
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_with_backups(
        files: Arc<dyn LibraryFiles>,
        identity: Arc<DeviceIdentity>,
        clock: Arc<dyn WallClock>,
        cache_dir: &Path,
        creation: LibraryCreation,
        backups: Option<&Path>,
    ) -> Result<Self, StoreError> {
        let log = LogStore::open_with(Arc::clone(&files), identity, Arc::clone(&clock), creation)?;
        let library = match read_library_id(&*files) {
            Ok(library) => library,
            Err(FileError::NotDownloaded) => return Err(evicted(&*files, LIBRARY_FILE)),
            Err(err) => return Err(err.into()),
        };
        let state = LocalState::open(cache_dir, library.as_deref())?;
        let store = Self {
            files,
            log,
            clock,
            state: Mutex::new(state),
            opening: Mutex::new(None),
            backups: backups.map(Path::to_path_buf),
            backup_day: Mutex::new(None),
            backup_failed: Mutex::new(None),
            log_backup_day: Mutex::new(None),
            log_restore_day: Mutex::new(None),
        };
        let pass = store.refresh()?;
        if let Ok(mut opening) = store.opening.lock() {
            *opening = Some(pass);
        }
        Ok(store)
    }

    /// What the pass over the logs at opening found, once: lines that went into
    /// quarantine then are new only in that pass (#36, error log).
    #[must_use]
    pub fn take_opening_pass(&self) -> Option<Refreshed> {
        self.opening
            .lock()
            .ok()
            .and_then(|mut opening| opening.take())
    }

    /// Whether opening this store created `library.json` ([`LogStore::created_library`]).
    #[must_use]
    pub fn created_library(&self) -> bool {
        self.log.created_library()
    }

    /// The device id this store writes under.
    ///
    /// # Errors
    ///
    /// [`StoreError::File`] if the lock is poisoned.
    pub fn device(&self) -> Result<DeviceId, StoreError> {
        self.log.device()
    }

    /// [`StoreError::Unreachable`] if the companion folder of the library is not there
    /// ([`LogStore::reachable`], #238).
    ///
    /// # Errors
    ///
    /// As above, [`StoreError::File`] if looking failed.
    pub fn reachable(&self) -> Result<(), StoreError> {
        self.log.reachable()
    }

    /// The newer format version of `library.json` if the library is open read-only
    /// ([`LogStore::newer_format`], #158): the logs are read, nothing is written.
    #[must_use]
    pub fn newer_format(&self) -> Option<u64> {
        self.log.newer_format()
    }

    /// Why the daily backup failed in the last whole pass ([`Refreshed::backup_error`]),
    /// `None` before the first one and after one without error (#255). A pass that does
    /// not get as far as the backup leaves it as it was.
    #[must_use]
    pub fn backup_error(&self) -> Option<String> {
        self.backup_failed
            .lock()
            .ok()
            .and_then(|failed| failed.clone())
    }

    /// The id of the library before the local state was built again for another one
    /// ([`LocalState::previous_library`], #255): the backups of a library that lost its
    /// companion folder lie under it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`] if the local state fails.
    pub fn previous_library(&self) -> Result<Option<String>, StoreError> {
        self.lock()?.previous_library()
    }

    /// The id of the library the local state belongs to, as `library.json` named it when
    /// the state was opened or built (#255); `None` while it had none. Playing back a
    /// backup checks `library.json` against it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`] if the local state fails.
    pub fn library(&self) -> Result<Option<String>, StoreError> {
        self.lock()?.library()
    }

    fn lock(&self) -> Result<MutexGuard<'_, LocalState>, StoreError> {
        self.state
            .lock()
            .map_err(|_| StoreError::Cache("lock of the local state poisoned".into()))
    }

    /// Reads the new lines of all logs into the local state, in blocks so that changes
    /// can be written in between. Then the clock of this device takes over the latest
    /// time of every other device, live documents with the same hash at the same path are
    /// joined (`alias` to the smaller id, [`Refreshed::joined`]), and every object of the types with a trash that lies
    /// there for [`TRASH_DAYS`] is deleted for good (`purge`). Every device does that,
    /// so the time limit does not hang on the device that deleted. Joining and deleting
    /// for good wait while a log is evicted, cannot be read or waits at a line in transfer
    /// ([`Refreshed::evicted`], [`Refreshed::unreadable`], [`Refreshed::waiting`]): a
    /// `restore` of another device in it would otherwise be overtaken by a `purge` that
    /// cannot be taken back.
    ///
    /// After the compacted state the daily backup is written if the store has a folder for
    /// it ([`Self::open_with_backups`], [`Refreshed::backup_written`], #39). Before it, on
    /// the first whole pass of a day, own log lines that no file of the library holds any
    /// more come back from the latest backup of the own logs, and the one of today is
    /// written ([`Refreshed::restored`], #58).
    ///
    /// After that, and only then, conflict copies of the own log are taken over and
    /// deleted, and the compacted states of earlier ids of this device once its own one
    /// lies on the device ([`Refreshed::adopted`], [`Refreshed::adopt_error`], #186).
    ///
    /// Before and after reading, the own log is checked against the numbers the local
    /// state knows of it: if a sync service brought back an older version, the store
    /// takes a new device id at once ([`LogStore::verify`], #188).
    ///
    /// First of all the format version in `library.json` is read again: a newer one makes
    /// the library read-only until the app restarts ([`Self::newer_format`], #158). Then the
    /// logs are still read, but nothing is written: no device entry, no new id, no joining
    /// and no deleting for good. While `library.json` cannot be read (evicted, its download
    /// is asked for), joining and deleting for good wait as well. Otherwise the device entry is brought up to date once a
    /// day ([`LogStore::touch`], #36); if that fails, [`Refreshed::entry_error`] says why
    /// and the pass goes on.
    ///
    /// Before anything else the store looks for the companion folder: without it the
    /// library is not reachable, and the pass ends with [`StoreError::Unreachable`] before
    /// it reads or writes anything; the device id stays (#238).
    ///
    /// # Errors
    ///
    /// [`StoreError::Unreachable`] without the companion folder. The error of reading the
    /// logs, of the local state, of the clock or of renewing the device id. Joining and
    /// deleting for good stop at their first error, which [`Refreshed::join_error`] and
    /// [`Refreshed::purge_error`] carry.
    pub fn refresh(&self) -> Result<Refreshed, StoreError> {
        // Without the companion folder the library is not reachable (#238): every log
        // would look missing, the own one cut, and every write would create the folders
        // again at the old place. Nothing is read, written, backed up or taken over.
        self.log.reachable()?;
        // While `library.json` cannot be read, it may name a newer version: joining and
        // deleting for good wait, as for an evicted log.
        let format_read = self.log.check_format();
        // An evicted entry waits for its download, which is no error.
        let entry_error = self
            .log
            .touch()
            .err()
            .filter(|err| !matches!(err, StoreError::NotDownloaded(_)));
        // An empty local state starts from a compacted state (#38). Before the own log is
        // checked, so that the numbers of it the compacted state knows count (#188).
        let start = self.start_from_snapshot()?;
        if let Start::Waiting(path) = start {
            return Ok(Refreshed {
                evicted: vec![path],
                entry_error,
                ..Refreshed::default()
            });
        }
        // Before reading, the local state may still know numbers of the own log that a
        // sync service took back; after a new id the pass reads with that id as its own.
        self.verify_own()?;
        let mut pass = Refresh::new(self.log.device().ok(), self.clock.now_ms());
        if let Start::State(path, imported) = start {
            // The clock runs past the times taken over, so the next change wins against
            // them, as after reading their lines. The objects count as changed, so the
            // app draws the open documents again.
            pass.result.changed += imported.objects;
            for (device, hlc) in imported.times {
                pass.result
                    .latest
                    .entry(device)
                    .and_modify(|latest| *latest = (*latest).max(hlc))
                    .or_insert(hlc);
            }
            pass.result.started_from = Some(path);
        }
        while !self.lock()?.refresh_step(&*self.files, &mut pass)? {}
        // After reading, a conflict copy may show newer own lines. Checked before the
        // clock takes over the times read, so a new id orders after the old one.
        self.verify_own()?;
        let mut result = pass.result;
        result.entry_error = entry_error;
        for latest in result.latest.values() {
            self.log.observe(latest)?;
        }
        // Like deleting for good, joining waits while a log is missing or waits at a line
        // in transfer: a `patch` of the path in it could part two documents, and an
        // `alias` cannot be taken back.
        if !result.evicted.is_empty()
            || !result.unreadable.is_empty()
            || !result.waiting.is_empty()
            || !format_read
            || self.newer_format().is_some()
        {
            return Ok(result);
        }
        let (joined, join_error) = self.join_documents();
        result.joined = joined;
        result.join_error = join_error;
        let cutoff = self.clock.now_ms().saturating_sub(TRASH_MS);
        let expired = self.lock()?.expired(cutoff)?;
        for entry in expired {
            match self.purge_expired(&entry, cutoff) {
                Ok(purged) => result.purged += usize::from(purged),
                Err(err) => {
                    result.purge_error = Some(err);
                    break;
                }
            }
        }
        // The pass may have taken seconds: a folder gone since then gets nothing written, at
        // the old place neither (#238).
        if self.log.reachable().is_err() {
            return Ok(result);
        }
        let snapshot = match self.write_snapshot() {
            Ok(bytes) => {
                result.snapshot_written = bytes.is_some();
                bytes
            }
            Err(err) => {
                result.snapshot_error = Some(err);
                None
            }
        };
        // Lost own lines first, then the backup of today, so it holds them (#58).
        let (restored, log_error) = self.back_up_logs();
        result.restored = restored.files;
        // The backup only after a whole pass as well, so it holds every log (#39).
        match self.write_backup(snapshot) {
            Ok(written) => result.backup_written = written,
            Err(err) => result.backup_error = Some(err),
        }
        if result.backup_error.is_none() {
            result.backup_error = log_error;
        }
        if let Ok(mut failed) = self.backup_failed.lock() {
            *failed = result.backup_error.as_ref().map(ToString::to_string);
        }
        // Like deleting for good, only after a whole pass: every log was read, so a copy
        // whose lines seem missing is no half sync (#186).
        if self.log.reachable().is_err() {
            return Ok(result);
        }
        match self.own_ids() {
            Ok(ids) => {
                let (adopted, adopt_error) = self.adopt_copies(&ids);
                result.adopted = adopted;
                result.adopt_error = adopt_error;
                if let Err(err) = self.remove_old_states(&ids) {
                    result.adopt_error.get_or_insert(err);
                }
            }
            Err(err) => result.adopt_error = Some(err),
        }
        Ok(result)
    }

    /// Takes over the latest usable compacted state if the local state is empty (#38):
    /// the files `state/<device>.jsonl.zst`, latest change first, then by path. The first
    /// one on the device that is usable is taken over; evicted ones are asked for once in
    /// this process. If none is on the device but one is asked for since at most
    /// [`SNAPSHOT_WAIT_MS`] and a log is evicted as well, the pass waits for it; after
    /// that, or with every log on the device, it reads the logs.
    fn start_from_snapshot(&self) -> Result<Start, StoreError> {
        let mut state = self.lock()?;
        if !state.is_empty()? || state.library()?.is_none() {
            return Ok(Start::Logs);
        }
        // The logs always give the same state: a listing that fails is no error.
        let Ok(mut entries) = self.files.list_folder(STATE_FOLDER) else {
            return Ok(Start::Logs);
        };
        entries.retain(|entry| state_file(&entry.path).is_some());
        entries.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| b.path.cmp(&a.path))
        });
        let now = self.clock.now_ms();
        let today = date_of(now);
        let horizon = now.saturating_add(MAX_AHEAD_MS);
        let key = state.path().to_path_buf();
        let mut waiting: Option<(String, u64)> = None;
        for entry in entries {
            let Some(device) = state_file(&entry.path) else {
                continue;
            };
            let bytes = if entry.state == FileState::Local {
                match self.files.read_from(&entry.path, 0) {
                    Ok(bytes) => Some(bytes),
                    Err(FileError::NotDownloaded) => None,
                    Err(_) => continue,
                }
            } else {
                None
            };
            let Some(bytes) = bytes else {
                let asked = ask_snapshot(&*self.files, &key, &entry.path, now);
                if waiting.as_ref().is_none_or(|(_, at)| asked < *at) {
                    waiting = Some((entry.path, asked));
                }
                continue;
            };
            match state.import_snapshot(&bytes, device, &today, horizon) {
                Ok(imported) => return Ok(Start::State(entry.path, imported)),
                Err(SnapshotError::Unusable(_)) => {}
                Err(SnapshotError::Store(err)) => return Err(err),
            }
        }
        // Waiting is worth it only while logs are evicted as well: with every log on the
        // device, reading them gives the whole state at once, and nothing is written
        // against an empty state in the meantime.
        let logs_evicted = || {
            self.files.list_folder(LOG_FOLDER).is_ok_and(|entries| {
                entries
                    .iter()
                    .any(|entry| log_file(&entry.path).is_some() && entry.state != FileState::Local)
            })
        };
        Ok(match waiting {
            // A clock set back before the first request ends the waiting as well.
            Some((path, at))
                if at != 0 && now >= at && now - at <= SNAPSHOT_WAIT_MS && logs_evicted() =>
            {
                Start::Waiting(path)
            }
            _ => Start::Logs,
        })
    }

    /// Writes the compacted state of this device once a day, if something was read since
    /// the last one (#38). Returns the bytes it wrote, `None` if it wrote none. The local
    /// state is locked while it is read, not while the file is compressed and written.
    fn write_snapshot(&self) -> Result<Option<Vec<u8>>, StoreError> {
        let device = self.log.device()?;
        let now = self.clock.now_ms();
        let today = date_of(now);
        let (writer, mark) = {
            let mut state = self.lock()?;
            if state.library()?.is_none() {
                return Ok(None);
            }
            let Some(mark) = state.snapshot_due(&today)? else {
                return Ok(None);
            };
            (state.export_snapshot(device, now)?, mark)
        };
        let bytes = writer.finish()?;
        self.files.replace(&state_path(device), &bytes)?;
        self.lock()?.snapshot_written(&today, &mark)?;
        Ok(Some(bytes))
    }

    /// Takes a new device id if the own log lies behind what the local state has read or
    /// recorded of it (#188, [`LogStore::verify`]). Never holds both locks at once.
    fn verify_own(&self) -> Result<(), StoreError> {
        let device = self.log.device()?;
        let known = self.lock()?.own_seq(device)?;
        self.log.verify(device, known)?;
        Ok(())
    }

    /// Deletes an object for good if it still lies in the trash since `cutoff` or earlier.
    fn purge_expired(&self, entry: &TrashEntry, cutoff: u64) -> Result<bool, StoreError> {
        let mut state = self.lock()?;
        let still = state
            .object(&entry.t, entry.id)?
            .is_some_and(|object| {
                matches!(object.status(), ObjectStatus::Deleted { since } if since.millis <= cutoff)
            });
        if !still {
            return Ok(false);
        }
        self.write_locked(
            &mut state,
            short(Op::Purge, entry.t.clone(), entry.id, entry.doc),
        )?;
        Ok(true)
    }

    /// Writes a change into the own log and then into the local state.
    ///
    /// A `patch` of an annotation that sets `body` names in `base` what the caller passes
    /// and the versions of [`ObjectState::base`] in the local state, latest first, each
    /// once; so the change never brings back a version with the same text as another
    /// version. `base` on any other line is refused.
    ///
    /// # Errors
    ///
    /// [`StoreError::Line`] for `base` on a line that does not set `body`, and the errors
    /// of [`LogStore::append`]; nothing is in the log then. [`StoreError::Cache`] if the
    /// note versions cannot be read for `base`; nothing is written then either. Once the
    /// line is in the log, the change counts as made, also if the local state fails
    /// ([`Written::cache_error`]).
    pub fn write(&self, change: Change) -> Result<Written, StoreError> {
        let mut state = self.lock()?;
        self.write_locked(&mut state, change)
    }

    fn write_locked(
        &self,
        state: &mut LocalState,
        mut change: Change,
    ) -> Result<Written, StoreError> {
        let body = sets_body(&change);
        if change.base.is_some() && !body {
            return Err(LineError::Invalid("base on a line that does not set body".into()).into());
        }
        // The state before the change, for `base` and in case the local state fails
        // after the line is written.
        let before = state.object(&change.t, change.id);
        if body && change.op == Op::Patch {
            let mut base: Vec<Hlc> = change.base.take().unwrap_or_default();
            if let Some(current) = before.as_ref().map_err(Clone::clone)? {
                base.extend(current.base());
            }
            base.sort_unstable_by(|a, b| b.cmp(a));
            base.dedup();
            change.base = Some(base);
        }
        let appended = self.log.append(change)?;
        match state.record(&appended) {
            Ok(object) => Ok(Written {
                appended,
                state: object,
                cache_error: None,
            }),
            Err(err) => {
                let line = &appended.line;
                let object = before.ok().map(|before| {
                    let mut object =
                        before.unwrap_or_else(|| ObjectState::new(line.t.clone(), line.id));
                    // A line the merge rejects leaves the state as it was.
                    let _ = object.apply(line);
                    object
                });
                Ok(Written {
                    appended,
                    state: object,
                    cache_error: Some(err),
                })
            }
        }
    }

    /// Moves an object to the trash (`del`).
    ///
    /// # Errors
    ///
    /// As [`Self::write`].
    pub fn delete(
        &self,
        t: ObjectType,
        id: ObjectId,
        doc: Option<ObjectId>,
    ) -> Result<Written, StoreError> {
        self.write(short(Op::Del, t, id, doc))
    }

    /// Takes an object back from the trash (`restore`).
    ///
    /// # Errors
    ///
    /// As [`Self::write`].
    pub fn restore(
        &self,
        t: ObjectType,
        id: ObjectId,
        doc: Option<ObjectId>,
    ) -> Result<Written, StoreError> {
        self.write(short(Op::Restore, t, id, doc))
    }

    /// Deletes an object for good (`purge`). The anchors of an annotation go with it.
    ///
    /// # Errors
    ///
    /// As [`Self::write`].
    pub fn purge(
        &self,
        t: ObjectType,
        id: ObjectId,
        doc: Option<ObjectId>,
    ) -> Result<Written, StoreError> {
        self.write(short(Op::Purge, t, id, doc))
    }

    /// See [`LocalState::object`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn object(&self, t: &ObjectType, id: ObjectId) -> Result<Option<ObjectState>, StoreError> {
        self.lock()?.object(t, id)
    }

    /// See [`LocalState::annotations`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn annotations(&self, doc: ObjectId) -> Result<Vec<ObjectState>, StoreError> {
        self.lock()?.annotations(doc)
    }

    /// See [`LocalState::readpos`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn readpos(&self, doc: ObjectId) -> Result<Vec<ObjectState>, StoreError> {
        self.lock()?.readpos(doc)
    }

    /// See [`LocalState::anchors`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn anchors(&self, doc: ObjectId) -> Result<Vec<ObjectState>, StoreError> {
        self.lock()?.anchors(doc)
    }

    /// See [`LocalState::trash`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn trash(&self, doc: Option<ObjectId>) -> Result<Vec<TrashEntry>, StoreError> {
        self.lock()?.trash(doc)
    }

    /// See [`LocalState::quarantine`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn quarantine(&self) -> Result<Vec<QuarantineEntry>, StoreError> {
        self.lock()?.quarantine()
    }

    /// See [`LocalState::find_by_pdf_nm`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn find_by_pdf_nm(&self, doc: ObjectId, nm: &str) -> Result<Vec<ObjectState>, StoreError> {
        self.lock()?.find_by_pdf_nm(doc, nm)
    }
}

/// Asks once in this process for the download of the compacted state at `path`, again
/// while the request fails. Returns when it was first asked for; `0` if that cannot be
/// told, so the pass does not wait for it.
fn ask_snapshot(files: &dyn LibraryFiles, state: &Path, path: &str, now: u64) -> u64 {
    let Ok(mut asked) = SNAPSHOT_ASKED.lock() else {
        let _ = files.start_download(path);
        return 0;
    };
    let entry = asked
        .entry((state.to_path_buf(), path.to_owned()))
        .or_insert((now, false));
    if !entry.1 {
        entry.1 = files.start_download(path).is_ok();
    }
    entry.0
}

/// A change without content: `del`, `restore` or `purge`.
const fn short(op: Op, t: ObjectType, id: ObjectId, doc: Option<ObjectId>) -> Change {
    Change {
        op,
        t,
        id,
        doc,
        base: None,
        data: None,
    }
}

mod adopt;
mod backup;
mod log_backup;
mod recognize;
pub use backup::{LIBRARY_CHANGED, Restored};
pub use log_backup::{LOG_BACKUP_FORMAT, RestoredLines};
#[cfg(test)]
mod simulation;
pub mod sync;
#[cfg(test)]
mod tests;
