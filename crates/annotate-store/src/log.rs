//! The own logs of this device in one library (data concept, sections 3, 6.1 and 6.2).
//!
//! [`LogStore`] appends each change as one line to `log/<device>/<yyyy-mm>.jsonl` and
//! returns only when the line is on the disk. It numbers the lines of the device without a
//! gap (`seq`), gives each a time of the [`HlcClock`], and takes a new device id as soon as
//! the own log holds something this store did not write. The rules are described in
//! `docs/store.md`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use annotate_model::{
    DeviceId, FORMAT_VERSION, Hlc, HlcClock, HlcError, LineError, LogLine, MAX_LINE_BYTES,
    ObjectId, ObjectType, Op,
};
use serde_json::{Map, Value};

use crate::clock::{WallClock, date_of, days_of, month_name, month_parts};
use crate::device::{DeviceError, DeviceIdentity};
use crate::files::{DATA_FOLDER, DEVICES_FOLDER, FileError, FileState, LOG_FOLDER, LibraryFiles};
use crate::library::{
    LIBRARY_FILE, LIBRARY_FORMAT, companion_data, create_library_files, exists, read_library_format,
};

/// Format version of the device entry `devices/<device>.json`.
const DEVICE_ENTRY_FORMAT: u64 = 1;

/// Lines more than this far ahead of the wall clock are not taken over by the clock
/// (data concept, section 6.2: they would be quarantined anyway).
pub(crate) const MAX_AHEAD_MS: u64 = 24 * 60 * 60 * 1000;

/// At most this many ids of this device count as its own, the current one included
/// ([`LogStore::own_ids`], #186, #254).
pub(crate) const MAX_IDS: usize = crate::device::MAX_EARLIER + 1;

/// How often one append takes a new device id before it gives up. A new id never has a
/// log yet, so a second round only happens with a shell that reports wrong content.
const MAX_RENEWALS: usize = 3;

/// One change, as the caller hands it in. The store adds `v`, `seq` and `hlc`.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub op: Op,
    pub t: ObjectType,
    pub id: ObjectId,
    pub doc: Option<ObjectId>,
    pub base: Option<Vec<Hlc>>,
    pub data: Option<Map<String, Value>>,
}

/// A line that is on the disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Appended {
    /// The line as written.
    pub line: LogLine,
    /// The log file, relative to the root of the library.
    pub path: String,
    /// Length of the log file after the line, which ends with a line end.
    pub end: u64,
}

/// Error of the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The own log file to read or write is not on the device. Its download has been asked
    /// for; the store reads or writes again once the file is local.
    NotDownloaded(String),
    /// A file access failed. After an append the line may be in the file anyway; the store
    /// finds out before it writes the next one.
    File(FileError),
    /// The device id could not be read or renewed.
    Device(DeviceError),
    /// The change breaks a rule of the format or is too long; nothing was written.
    Line(LineError),
    /// The clock would pass its largest time; nothing was written.
    Clock(HlcError),
    /// The local state (SQLite in the cache folder) failed. The logs are untouched; the
    /// local state is built again from them when it cannot be used.
    Cache(String),
    /// `library.json` names this newer format version: the library is open read-only
    /// until the app restarts, and nothing was written (#158).
    ReadOnly(u64),
    /// A backup could not be read, is not usable or could not be written (#39); the
    /// library is unchanged by it.
    Backup(String),
    /// The companion folder of the library is not there: the folder is not reachable
    /// (unmounted volume, folder moved away or into the trash, #238). Nothing was written
    /// and the device id stays; the store writes again once the folder is back.
    Unreachable,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDownloaded(path) => write!(f, "own log {path} is not downloaded yet"),
            Self::File(err) => err.fmt(f),
            Self::Device(err) => err.fmt(f),
            Self::Line(err) => err.fmt(f),
            Self::Clock(err) => err.fmt(f),
            Self::Cache(detail) => write!(f, "local state: {detail}"),
            Self::ReadOnly(v) => {
                write!(f, "the library has the newer format version {v}: read-only")
            }
            Self::Backup(detail) => write!(f, "backup: {detail}"),
            Self::Unreachable => f.write_str("the library folder is not reachable"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<FileError> for StoreError {
    fn from(err: FileError) -> Self {
        Self::File(err)
    }
}

impl From<DeviceError> for StoreError {
    fn from(err: DeviceError) -> Self {
        Self::Device(err)
    }
}

impl From<LineError> for StoreError {
    fn from(err: LineError) -> Self {
        Self::Line(err)
    }
}

impl From<HlcError> for StoreError {
    fn from(err: HlcError) -> Self {
        Self::Clock(err)
    }
}

/// Path of the log file of `device` for `month` (`yyyy-mm`).
#[must_use]
pub fn log_path(device: DeviceId, month: &str) -> String {
    format!("{LOG_FOLDER}{device}/{month}.jsonl")
}

/// Path of the entry of `device` in `devices/`.
#[must_use]
pub fn device_entry_path(device: DeviceId) -> String {
    format!("{DEVICES_FOLDER}{device}.json")
}

/// The entry of a device in `devices/<device>.json` (data concept, section 3): only the
/// device itself writes it, at opening and once a day (#36, `docs/store.md`,
/// "Geräteeintrag").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    /// Operating system: `macos`, `ios`, `windows`, `linux` or `android`.
    pub platform: String,
    /// Format version of the log lines the device writes.
    pub format: u64,
    /// The day in UTC the device was last active, `yyyy-mm-dd`.
    pub active: String,
    /// The id this device wrote under before it took a new one (#188), so the old id no
    /// longer counts as a silent device.
    pub replaces: Option<DeviceId>,
}

impl DeviceEntry {
    /// The entry in the first line of `bytes`, `None` if it is no JSON object with `v` of
    /// 1 or more, `platform`, `format` and a date in `active`, or if a field has the wrong
    /// type. Fields a newer version adds are left out.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let first = bytes.split(|byte| *byte == b'\n').next()?;
        let value: Value = serde_json::from_slice(first).ok()?;
        let object = value.as_object()?;
        if object.get("v")?.as_u64()? < DEVICE_ENTRY_FORMAT {
            return None;
        }
        let active = object.get("active")?.as_str()?;
        days_of(active)?;
        let replaces = match object.get("replaces") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let text = value.as_str()?;
                let id: DeviceId = text.parse().ok()?;
                (id.to_string() == text).then_some(id)?;
                Some(id)
            }
        };
        Some(Self {
            platform: object.get("platform")?.as_str()?.to_owned(),
            format: object.get("format")?.as_u64()?,
            active: active.to_owned(),
            replaces,
        })
    }

    /// The entry as one line with line end.
    fn encode(&self) -> String {
        let mut entry = serde_json::json!({
            "v": DEVICE_ENTRY_FORMAT,
            "platform": self.platform,
            "format": self.format,
            "active": self.active,
        });
        if let (Some(replaces), Some(object)) = (self.replaces, entry.as_object_mut()) {
            object.insert("replaces".into(), Value::from(replaces.to_string()));
        }
        let mut text = entry.to_string();
        text.push('\n');
        text
    }
}

/// What a file in a device folder of `log/` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogKind {
    /// A month file `yyyy-mm.jsonl` as the store writes it.
    Month,
    /// Any other file on `.jsonl`: a conflict copy of a sync service, such as
    /// `2026-11 (Konflikt).jsonl` or `2026-11.sync-conflict-<...>.jsonl`. It is read
    /// like a log (data concept 6.5), but never written to.
    Copy,
}

/// Device and kind of a log file `log/<device>/<name>.jsonl`, relative to the root of the
/// library, with the device id written as the store writes it. Names that start with `.`
/// (hidden files and temporary files of sync services) and deeper paths are no logs.
pub(crate) fn log_file(path: &str) -> Option<(DeviceId, LogKind)> {
    let (device, name) = path.strip_prefix(LOG_FOLDER)?.split_once('/')?;
    let id: DeviceId = device.parse().ok()?;
    if id.to_string() != device {
        return None;
    }
    if month_key(name).is_some() {
        return Some((id, LogKind::Month));
    }
    let copy = name.len() > ".jsonl".len()
        && name.ends_with(".jsonl")
        && !name.starts_with('.')
        && !name.contains('/');
    copy.then_some((id, LogKind::Copy))
}

/// Year and month of an own log file name `yyyy-mm.jsonl`, `None` for any other name
/// (conflict copies are left to the reader, [`log_file`]).
pub(crate) fn month_key(name: &str) -> Option<(u64, u64)> {
    let stem = name.strip_suffix(".jsonl")?;
    let (year, month) = stem.split_once('-')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits(year) || !digits(month) {
        return None;
    }
    let key = (year.parse().ok()?, month.parse().ok()?);
    // Only the name the store writes itself: `02026-11` or `2026-1` would stand for the
    // same month under another path.
    ((1..=12).contains(&key.1) && month_name(key) == stem).then_some(key)
}

/// The newest own log file and its length as this store knows it. The length always ends
/// behind a line end (or is 0).
#[derive(Debug, Clone)]
struct OwnFile {
    path: String,
    month: (u64, u64),
    len: u64,
}

/// An append that failed: what was tried, so the next append can find out what landed.
#[derive(Debug)]
struct Pending {
    path: String,
    month: (u64, u64),
    offset: u64,
    bytes: Vec<u8>,
    seq: u64,
}

#[derive(Debug)]
struct State {
    device: DeviceId,
    clock: HlcClock,
    /// `seq` of the last own line, 0 before the first.
    seq: u64,
    file: Option<OwnFile>,
    pending: Option<Pending>,
    /// The day the device entry was last written or found up to date; `None` before and
    /// after a failed write, so the next [`LogStore::touch`] tries again.
    entry_day: Option<String>,
    /// The id this device wrote under before (`replaces` in the device entry).
    replaces: Option<DeviceId>,
}

impl State {
    const fn fresh(device: DeviceId) -> Self {
        Self {
            device,
            clock: HlcClock::new(device),
            seq: 0,
            file: None,
            pending: None,
            entry_day: None,
            replaces: None,
        }
    }
}

/// What the lines of one own log file say.
enum Lines {
    /// No valid line.
    Empty,
    /// All valid lines are from this device without a gap: the last `seq` and the latest time.
    Own { seq: u64, latest: Hlc },
    /// A gap, a doubled number or a line of another device; the latest time of the lines
    /// up to the horizon, `None` if every line lies beyond it.
    Foreign { latest: Option<Hlc> },
}

/// Checks the valid lines of `bytes`; invalid ones (a half line, a broken checksum) are
/// passed over. Of foreign lines only times up to `horizon` count.
fn check_lines(bytes: &[u8], device: DeviceId, horizon: u64) -> Lines {
    let mut last: Option<(u64, Hlc)> = None;
    let mut near: Option<Hlc> = None;
    let mut foreign = false;
    for raw in bytes.split(|byte| *byte == b'\n') {
        let Some(line) = std::str::from_utf8(raw)
            .ok()
            .and_then(|text| LogLine::decode(text).ok())
        else {
            continue;
        };
        let follows = last.is_none_or(|(seq, _)| seq.checked_add(1) == Some(line.seq));
        if !follows || line.hlc.device != device {
            foreign = true;
        }
        if line.hlc.millis <= horizon {
            near = near.max(Some(line.hlc));
        }
        let latest = last.map_or(line.hlc, |(_, latest)| latest.max(line.hlc));
        last = Some((line.seq, latest));
    }
    match last {
        None => Lines::Empty,
        Some(_) if foreign => Lines::Foreign { latest: near },
        Some((seq, latest)) => Lines::Own { seq, latest },
    }
}

/// Asks for the download of `path` and reports it as not downloaded.
pub(crate) fn evicted(files: &dyn LibraryFiles, path: &str) -> StoreError {
    match files.start_download(path) {
        Ok(()) => StoreError::NotDownloaded(path.to_owned()),
        Err(err) => StoreError::File(err),
    }
}

/// The format version in `library.json` if it is newer than this app, `None` if it is
/// not or names no version ([`read_library_format`]).
fn newer_library_format(files: &dyn LibraryFiles) -> Result<Option<u64>, FileError> {
    Ok(read_library_format(files)?.filter(|v| *v > u64::from(LIBRARY_FORMAT)))
}

/// Brings `devices/<device>.json` up to date (data concept, sections 3 and 6.6): reads it
/// and replaces it whole if it is missing, cannot be read or parsed, names another
/// platform, format or predecessor, or another day than today in UTC. Writes nothing if it
/// is up to date. `replaces` is the id the device wrote under before; without one, the one
/// in the file stays. Returns the predecessor the entry names now.
///
/// An evicted entry is written over only with a known predecessor. Without one it may
/// still name one, which the store forgets on a restart: its download is asked for, and
/// [`StoreError::NotDownloaded`] says to try again once it is there.
fn ensure_entry(
    files: &dyn LibraryFiles,
    device: DeviceId,
    replaces: Option<DeviceId>,
    now: u64,
) -> Result<Option<DeviceId>, StoreError> {
    let path = device_entry_path(device);
    let found = match files.read_from(&path, 0) {
        Ok(bytes) => DeviceEntry::parse(&bytes),
        Err(FileError::NotDownloaded) if replaces.is_none() => return Err(evicted(files, &path)),
        // Missing, evicted with a known predecessor, or not readable: written fresh, only
        // this device writes it.
        Err(_) => None,
    };
    let replaces = replaces.or_else(|| found.as_ref().and_then(|entry| entry.replaces));
    let wanted = DeviceEntry {
        platform: std::env::consts::OS.to_owned(),
        format: u64::from(FORMAT_VERSION),
        active: date_of(now),
        replaces,
    };
    if found.as_ref() != Some(&wanted) {
        files.replace(&path, wanted.encode().as_bytes())?;
    }
    Ok(replaces)
}

/// Writes the device entry of `state` and remembers the day, or that it failed.
fn write_entry(files: &dyn LibraryFiles, state: &mut State, now: u64) -> Result<(), StoreError> {
    match ensure_entry(files, state.device, state.replaces, now) {
        Ok(replaces) => {
            state.replaces = replaces;
            state.entry_day = Some(date_of(now));
            Ok(())
        }
        Err(err) => {
            state.entry_day = None;
            Err(err)
        }
    }
}

/// What the own log files of a device say when the store opens.
enum Scan {
    Own {
        file: Option<OwnFile>,
        last: Option<(u64, Hlc)>,
    },
    Foreign {
        latest: Option<Hlc>,
    },
}

/// Reads the own log files of `device`, newest first, until one has a valid line. The
/// newest gets a line end if it stops in the middle of a line, but only once the files
/// count as the device's own: a log that turns out foreign is not written to.
fn scan_own(files: &dyn LibraryFiles, device: DeviceId, now: u64) -> Result<Scan, StoreError> {
    let prefix = format!("{LOG_FOLDER}{device}/");
    let mut own: Vec<((u64, u64), String, FileState)> = files
        .list_folder(&prefix)?
        .into_iter()
        .filter_map(|entry| {
            let month = month_key(entry.path.strip_prefix(&prefix)?)?;
            Some((month, entry.path, entry.state))
        })
        .collect();
    own.sort_by_key(|(month, _, _)| *month);

    let mut newest: Option<OwnFile> = None;
    // The newest file stops in the middle of a line and needs a line end.
    let mut open_end = false;
    while let Some((month, path, state)) = own.pop() {
        if state != FileState::Local {
            return Err(evicted(files, &path));
        }
        let bytes = match files.read_from(&path, 0) {
            Ok(bytes) => bytes,
            // Gone since the listing.
            Err(FileError::NotFound) => continue,
            Err(FileError::NotDownloaded) => return Err(evicted(files, &path)),
            Err(err) => return Err(err.into()),
        };
        if newest.is_none() {
            open_end = bytes.last().is_some_and(|byte| *byte != b'\n');
            newest = Some(OwnFile {
                path,
                month,
                len: bytes.len() as u64 + u64::from(open_end),
            });
        }
        match check_lines(&bytes, device, now.saturating_add(MAX_AHEAD_MS)) {
            Lines::Empty => {}
            Lines::Own { seq, latest } => {
                close(files, newest.as_ref(), open_end)?;
                return Ok(Scan::Own {
                    file: newest,
                    last: Some((seq, latest)),
                });
            }
            Lines::Foreign { latest } => return Ok(Scan::Foreign { latest }),
        }
    }
    close(files, newest.as_ref(), open_end)?;
    Ok(Scan::Own {
        file: newest,
        last: None,
    })
}

/// A write broke off in the middle of the line: closes it, so the next line starts on a
/// line of its own. The half line stays as an invalid line.
fn close(
    files: &dyn LibraryFiles,
    newest: Option<&OwnFile>,
    open_end: bool,
) -> Result<(), StoreError> {
    match newest {
        Some(file) if open_end => Ok(files.append(&file.path, b"\n")?),
        _ => Ok(()),
    }
}

/// Whether opening a store creates `library.json` and `LIESMICH.txt` when `library.json`
/// is missing (#193).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryCreation {
    /// Always, as soon as `library.json` is missing ([`create_library_files`]). For a
    /// folder only this device writes in (the store of single files), for tests and the
    /// sync simulation.
    Always,
    /// Only while the companion folder holds no device entry and no log of any device
    /// ([`companion_data`]): otherwise `library.json` is on its way or lost, and creating
    /// one would give the library a second id. Then the store waits for it and writes its
    /// logs and its device entry anyway.
    IfUnused,
    /// Never: the store opens without `library.json` and waits for it.
    Never,
}

/// The own logs of this device in one library. One store per library and process: two
/// stores on the same library would count `seq` twice.
pub struct LogStore {
    files: Arc<dyn LibraryFiles>,
    identity: Arc<DeviceIdentity>,
    clock: Arc<dyn WallClock>,
    state: Mutex<State>,
    /// Whether opening created `library.json` ([`Self::created_library`]).
    created_library: bool,
    /// The newer format version `library.json` names, 0 while the library can be written
    /// ([`Self::newer_format`]). Outside the state, which a new id builds afresh; it only
    /// ever grows.
    newer: AtomicU64,
}

impl LogStore {
    /// Opens the own logs in the library behind `files`.
    ///
    /// Creates `library.json` and `LIESMICH.txt` if the library has no `library.json` yet
    /// ([`create_library_files`]: exclusively, a store that loses takes over the id that is
    /// there), then reads the newest own log file to
    /// continue `seq` and the clock, and brings the device entry of the id it writes under
    /// up to date ([`Self::touch`]); a failure there does not stop the opening, the next
    /// [`Self::touch`] tries again. A file that stops in the middle of a line gets a line
    /// end. Valid lines with a gap, a doubled number or the time of another device mean
    /// that another device writes under this id: the store takes a new id at once. So it
    /// does when the latest own line lies more than 24 hours ahead of the wall clock.
    ///
    /// If `library.json` names a newer format version ([`Self::newer_format`], #158), the
    /// store opens read-only and writes nothing: no line end, no new id, no device entry.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotDownloaded`] if `library.json` or the newest own log file is not on
    /// the device (its download is asked for, open again once it is local), otherwise the
    /// error of the file access, the device id or the clock.
    pub fn open(
        files: Arc<dyn LibraryFiles>,
        identity: Arc<DeviceIdentity>,
        clock: Arc<dyn WallClock>,
    ) -> Result<Self, StoreError> {
        Self::open_with(files, identity, clock, LibraryCreation::Always)
    }

    /// Opens like [`Self::open`], but creates `library.json` only as `creation` says
    /// (#193). Without it the store goes on as with a `library.json` that names no newer
    /// version: it reads and closes the own log and writes its device entry and its lines.
    ///
    /// # Errors
    ///
    /// As [`Self::open`]; with [`LibraryCreation::IfUnused`] also the error of listing the
    /// companion folder, before anything is written.
    pub fn open_with(
        files: Arc<dyn LibraryFiles>,
        identity: Arc<DeviceIdentity>,
        clock: Arc<dyn WallClock>,
        creation: LibraryCreation,
    ) -> Result<Self, StoreError> {
        let now = clock.now_ms();
        let device = identity.id();
        let created_library = match creation {
            LibraryCreation::Always => create_library_files(&*files)?,
            // The folders are listed only while `library.json` is missing.
            LibraryCreation::IfUnused => {
                !exists(&*files, LIBRARY_FILE)?
                    && !companion_data(&*files)?
                    && create_library_files(&*files)?
            }
            LibraryCreation::Never => false,
        };
        let newer = if created_library {
            None
        } else {
            match newer_library_format(&*files) {
                Ok(newer) => newer,
                Err(FileError::NotDownloaded) => return Err(evicted(&*files, LIBRARY_FILE)),
                Err(err) => return Err(err.into()),
            }
        };
        if let Some(newer) = newer {
            // Read-only: the own log is neither read nor closed, the entry not written.
            return Ok(Self {
                files,
                identity,
                clock,
                state: Mutex::new(State::fresh(device)),
                created_library,
                newer: AtomicU64::new(newer),
            });
        }
        let mut state = match scan_own(&*files, device, now)? {
            // The own lines lie more than 24 hours ahead: the clock was set ahead when they
            // were written. Going on would carry every later line of this device into the
            // future, so the device takes a new id with a clock after the wall clock.
            Scan::Own {
                last: Some((_, latest)),
                ..
            } if latest.millis > now.saturating_add(MAX_AHEAD_MS) => {
                let renewed = identity.renew(device)?;
                let mut state = State::fresh(renewed);
                state.replaces = Some(device);
                state
            }
            Scan::Own { file, last } => {
                let mut state = State::fresh(device);
                state.file = file;
                if let Some((seq, latest)) = last {
                    state.seq = seq;
                    state.clock = HlcClock::resume(latest);
                }
                state
            }
            Scan::Foreign { latest } => {
                let renewed = identity.renew(device)?;
                let mut state = State::fresh(renewed);
                state.replaces = Some(device);
                // The new id orders after the lines found, unless a clock set ahead wrote
                // them: those would carry every later line of this device into the future.
                if let Some(latest) = latest {
                    state.clock.observe(&latest, now)?;
                }
                state
            }
        };
        // A failed write is remembered in the state and tried again by `touch`.
        let _ = write_entry(&*files, &mut state, now);
        Ok(Self {
            files,
            identity,
            clock,
            state: Mutex::new(state),
            created_library,
            newer: AtomicU64::new(0),
        })
    }

    /// The format version `library.json` names if it is newer than this app (#158): then
    /// the library is open read-only. [`Self::append`] refuses with
    /// [`StoreError::ReadOnly`], [`Self::touch`] and the check of the own log write nothing.
    /// `None` while the library can be written.
    #[must_use]
    pub fn newer_format(&self) -> Option<u64> {
        match self.newer.load(Ordering::Relaxed) {
            0 => None,
            v => Some(v),
        }
    }

    /// Reads the format version in `library.json` again, so a store that is open stops
    /// writing once another device has moved the library to a newer version. Any error,
    /// and a file without a version, leave everything as it is; an evicted file is asked
    /// for, so the next check can read it. Once read-only, the store stays so until the
    /// app restarts.
    ///
    /// Returns whether the file could be read: if not, a newer version may stand in it,
    /// and [`crate::LibraryStore::refresh`] holds back what it cannot take back.
    pub(crate) fn check_format(&self) -> bool {
        match newer_library_format(&*self.files) {
            Ok(Some(newer)) => {
                self.newer.fetch_max(newer, Ordering::Relaxed);
                true
            }
            Ok(None) => true,
            Err(FileError::NotDownloaded) => {
                let _ = self.files.start_download(LIBRARY_FILE);
                false
            }
            Err(_) => false,
        }
    }

    /// [`StoreError::Unreachable`] if the companion folder of the library is not there
    /// (#238): the library is not reachable, and a missing own log file says nothing about
    /// the log. Asked before every write and right before every new device id, so neither
    /// a write creates the folders again at the old place nor a short absence costs the
    /// device its id. A failed look is [`StoreError::File`].
    ///
    /// # Errors
    ///
    /// As above.
    pub fn reachable(&self) -> Result<(), StoreError> {
        if self.files.folder_exists(DATA_FOLDER)? {
            Ok(())
        } else {
            Err(StoreError::Unreachable)
        }
    }

    /// [`StoreError::ReadOnly`] if the library is open read-only.
    fn writable(&self) -> Result<(), StoreError> {
        self.newer_format()
            .map_or(Ok(()), |v| Err(StoreError::ReadOnly(v)))
    }

    /// Brings the device entry up to date once a day, or again after a failed write, and
    /// first takes over an id that another store of this device has renewed. Called by
    /// [`crate::LibraryStore::refresh`] before reading.
    ///
    /// # Errors
    ///
    /// The error of writing the entry ([`StoreError::File`]); the next call tries again.
    /// The error of taking over the id, [`StoreError::File`] if the lock is poisoned.
    /// [`StoreError::Unreachable`] without the companion folder ([`Self::reachable`]),
    /// nothing written.
    pub fn touch(&self) -> Result<(), StoreError> {
        if self.newer_format().is_some() {
            return Ok(());
        }
        self.reachable()?;
        let mut state = self.lock()?;
        let now = self.clock.now_ms();
        let current = self.identity.id();
        if current != state.device {
            // As before the next append: the entry of the new id is written there.
            return self.switch(&mut state, current, now);
        }
        if state.entry_day.as_deref() == Some(date_of(now).as_str()) {
            return Ok(());
        }
        write_entry(&*self.files, &mut state, now)
    }

    /// Whether opening this store created `library.json`, so the library is new and this
    /// device gave it its id. `false` if the file was there, evicted or not, another
    /// creator was faster (#157) or the store waits for it ([`LibraryCreation`], #193).
    #[must_use]
    pub fn created_library(&self) -> bool {
        self.created_library
    }

    /// The device id this store writes under.
    ///
    /// # Errors
    ///
    /// [`StoreError::File`] if the lock is poisoned.
    pub fn device(&self) -> Result<DeviceId, StoreError> {
        Ok(self.lock()?.device)
    }

    /// The ids of this device (#254): the one this store writes under first, then the ids
    /// of [`DeviceIdentity::ids`], that is the current one (another store may have
    /// renewed it already) and the ones this device wrote under before, as `device.json`
    /// names them, each once and at most [`MAX_IDS`]. No device entry of the library
    /// counts: any member of a shared library can change those.
    ///
    /// # Errors
    ///
    /// [`StoreError::File`] if the lock is poisoned.
    pub(crate) fn own_ids(&self) -> Result<Vec<DeviceId>, StoreError> {
        let mut ids = vec![self.lock()?.device];
        for id in self.identity.ids() {
            if ids.len() == MAX_IDS {
                break;
            }
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    /// Appends `change` as the next own line and returns when it is on the disk.
    ///
    /// The line goes to the file of the month of its time, never to an older month than
    /// the last line. If the own file holds anything this store did not write (other
    /// bytes, or less than it wrote), the store takes a new device id and writes the line
    /// there, with `seq` 1 and a time after everything it has seen.
    ///
    /// # Errors
    ///
    /// [`StoreError::Line`] and [`StoreError::Clock`] write nothing, nor does
    /// [`StoreError::ReadOnly`] for a library in a newer format version
    /// ([`Self::newer_format`]), nor [`StoreError::Unreachable`] without the companion
    /// folder ([`Self::reachable`], #238), which keeps the device id as well.
    /// [`StoreError::NotDownloaded`] if the own file has been
    /// evicted. [`StoreError::File`]
    /// after a failed write: the line may still have landed, the next append (or the
    /// check on reading, [`Self::verify`]) finds out and counts it.
    pub fn append(&self, change: Change) -> Result<Appended, StoreError> {
        let mut state = self.lock()?;
        self.writable()?;
        self.reachable()?;
        let now = self.clock.now_ms();
        let current = self.identity.id();
        if current != state.device {
            // Another store of this device has renewed the id.
            self.switch(&mut state, current, now)?;
        }
        self.settle(&mut state, now)?;

        for _ in 0..MAX_RENEWALS {
            let mut clock = state.clock.clone();
            let hlc = clock.tick(now)?;
            let line = LogLine {
                v: FORMAT_VERSION,
                seq: state.seq + 1,
                op: change.op.clone(),
                t: change.t.clone(),
                id: change.id,
                doc: change.doc,
                hlc,
                base: change.base.clone(),
                data: change.data.clone(),
                extra: Map::new(),
            };
            line.validate()?;
            let text = line.encode();
            if text.len() > MAX_LINE_BYTES {
                return Err(LineError::TooLong(text.len()).into());
            }

            // Never back to an older month, even when the newest file has no valid line.
            let month = state.file.as_ref().map_or(month_parts(hlc.millis), |file| {
                file.month.max(month_parts(hlc.millis))
            });
            let path = log_path(state.device, &month_name(month));
            let (offset, left) = match &state.file {
                Some(file) if file.path == path => (file.len, None),
                Some(file) => (0, Some(file)),
                None => (0, None),
            };
            // On a new month the file before must still end where the store left it, or
            // a copy of this device kept writing there with the same numbers. An evicted
            // file is not fetched for that: the line does not go there.
            let left_foreign = match left {
                Some(file) => self.differs(&file.path, file.len)?.unwrap_or(false),
                None => false,
            };
            if left_foreign || self.is_foreign(&path, offset)? {
                // The folder may have gone since the check above: then the file is missing,
                // not cut.
                self.reachable()?;
                let renewed = self.identity.renew(state.device)?;
                self.switch(&mut state, renewed, now)?;
                continue;
            }

            state.clock = clock;
            let mut bytes = text.into_bytes();
            bytes.push(b'\n');
            return match self.files.append(&path, &bytes) {
                Ok(()) => {
                    let end = offset + bytes.len() as u64;
                    state.seq = line.seq;
                    state.file = Some(OwnFile {
                        path: path.clone(),
                        month,
                        len: end,
                    });
                    Ok(Appended { line, path, end })
                }
                Err(err) => {
                    state.pending = Some(Pending {
                        path,
                        month,
                        offset,
                        bytes,
                        seq: line.seq,
                    });
                    Err(err.into())
                }
            };
        }
        Err(StoreError::File(FileError::Io(
            "the own log keeps changing under a new device id".into(),
        )))
    }

    /// Takes over the time of a line of another device read from its log, so that every
    /// later own line orders after it. Times of this device and times more than 24 hours
    /// ahead of the wall clock are left out (data concept, section 6.2).
    ///
    /// # Errors
    ///
    /// [`StoreError::Clock`] if the clock would pass its largest time,
    /// [`StoreError::File`] if the lock is poisoned.
    pub fn observe(&self, remote: &Hlc) -> Result<(), StoreError> {
        let mut state = self.lock()?;
        let now = self.clock.now_ms();
        if remote.device == state.device || remote.millis > now.saturating_add(MAX_AHEAD_MS) {
            return Ok(());
        }
        state.clock.observe(remote, now)?;
        Ok(())
    }

    /// Checks the own log against `known_seq`, the highest number the local state has
    /// read or recorded in the logs of `device` (#188). Is it higher than the last own
    /// line, or does the own file no longer end where this store left it, a sync service
    /// brought back an older version of the own log: the store takes a new device id at
    /// once, as after a restored backup, so it never writes a number or a time twice.
    /// A failed append is settled first, as before the next append; a line of it that
    /// landed in the file counts as written.
    ///
    /// Does nothing if the store no longer writes under `device`, another store of this
    /// device has renewed the id (the next append switches) or the library is open
    /// read-only ([`Self::newer_format`]) or its companion folder is not there
    /// ([`Self::reachable`], #238), and leaves out the check of the file while it is
    /// evicted.
    ///
    /// Returns whether the store took a new id.
    ///
    /// # Errors
    ///
    /// The error of renewing the id or of writing the device entry,
    /// [`StoreError::File`] if the lock is poisoned.
    pub(crate) fn verify(
        &self,
        device: DeviceId,
        known_seq: Option<u64>,
    ) -> Result<bool, StoreError> {
        let mut state = self.lock()?;
        if state.device != device
            || self.identity.id() != state.device
            || self.newer_format().is_some()
        {
            return Ok(false);
        }
        // Without the companion folder every own file is missing: no sign of a cut log.
        if self.reachable().is_err() {
            return Ok(false);
        }
        let now = self.clock.now_ms();
        // First find out what a failed append left, as the next append would: a restart
        // before it would forget the try, and with it a cut file behind it. While the
        // file cannot be read, the try stays and the check of the file waits; any other
        // error (a new id that could not be taken) is passed on.
        match self.settle(&mut state, now) {
            Ok(()) => {}
            Err(StoreError::NotDownloaded(_) | StoreError::File(_)) if state.pending.is_some() => {}
            Err(err) => return Err(err),
        }
        if state.device != device {
            return Ok(true);
        }
        let written = state
            .pending
            .as_ref()
            .map_or(state.seq, |pending| state.seq.max(pending.seq));
        let behind = known_seq.is_some_and(|known| known > written);
        // With a failed append the file may hold more than the store left; `settle`
        // finds out with the next append.
        let cut = state.pending.is_none()
            && match &state.file {
                Some(file) => self
                    .differs(&file.path, file.len)
                    .ok()
                    .flatten()
                    .unwrap_or(false),
                None => false,
            };
        if !behind && !cut {
            return Ok(false);
        }
        self.reachable()?;
        let renewed = self.identity.renew(state.device)?;
        self.switch(&mut state, renewed, now)?;
        Ok(true)
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>, StoreError> {
        self.state
            .lock()
            .map_err(|_| StoreError::File(FileError::Io("store lock poisoned".into())))
    }

    /// Whether the own file at `path` differs from what this store left: with `offset` 0
    /// it must be missing or empty, otherwise end with the store's last line end at
    /// `offset`. Reading from the byte before `offset` shows both added and cut off bytes.
    /// `None` if the file is not on the device.
    fn differs(&self, path: &str, offset: u64) -> Result<Option<bool>, FileError> {
        match self.files.read_from(path, offset.saturating_sub(1)) {
            Ok(bytes) if offset == 0 => Ok(Some(!bytes.is_empty())),
            Ok(bytes) => Ok(Some(bytes != b"\n")),
            Err(FileError::NotFound) => Ok(Some(offset > 0)),
            Err(FileError::NotDownloaded) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// [`Self::differs`] for the file the line goes to, which has to be on the device.
    fn is_foreign(&self, path: &str, offset: u64) -> Result<bool, StoreError> {
        self.differs(path, offset)?
            .ok_or_else(|| evicted(&*self.files, path))
    }

    /// Writes under `device` from now on: `seq` from 1, a clock after everything seen so
    /// far, and its device entry naming the id before as `replaces`. A failed write of the
    /// entry does not stop the switch; [`Self::touch`] tries again.
    fn switch(&self, state: &mut State, device: DeviceId, now: u64) -> Result<(), StoreError> {
        let mut clock = HlcClock::new(device);
        if let Some(last) = state.clock.last() {
            clock.observe(&last, now)?;
        }
        *state = State {
            clock,
            replaces: Some(state.device),
            ..State::fresh(device)
        };
        let _ = write_entry(&*self.files, state, now);
        Ok(())
    }

    /// Finds out what a failed append left in the file and counts it: nothing, the whole
    /// line, or a piece of it, which gets a line end. Anything else is foreign.
    fn settle(&self, state: &mut State, now: u64) -> Result<(), StoreError> {
        let Some(pending) = state.pending.take() else {
            return Ok(());
        };
        let read = match self
            .files
            .read_from(&pending.path, pending.offset.saturating_sub(1))
        {
            Ok(bytes) => Some(bytes),
            Err(FileError::NotFound) => None,
            Err(err) => {
                let err = match err {
                    FileError::NotDownloaded => evicted(&*self.files, &pending.path),
                    other => other.into(),
                };
                state.pending = Some(pending);
                return Err(err);
            }
        };
        // What follows the store's last line end, `None` if that line end is gone.
        let rest = match (read, pending.offset) {
            (None, 0) => Some(Vec::new()),
            (None, _) => None,
            (Some(bytes), 0) => Some(bytes),
            (Some(bytes), _) => bytes.strip_prefix(b"\n").map(<[u8]>::to_vec),
        };
        let line_len = pending.bytes.len() - 1;
        let own = |len: u64| OwnFile {
            path: pending.path.clone(),
            month: pending.month,
            len: pending.offset + len,
        };
        match rest {
            Some(rest) if rest.is_empty() => Ok(()),
            Some(rest) if rest == pending.bytes => {
                state.seq = pending.seq;
                state.file = Some(own(rest.len() as u64));
                Ok(())
            }
            Some(rest) if pending.bytes.starts_with(&rest) => {
                // A piece of the line: close it. Only the whole line without its line end
                // counts as written.
                if let Err(err) = self.files.append(&pending.path, b"\n") {
                    state.pending = Some(pending);
                    return Err(err.into());
                }
                if rest.len() == line_len {
                    state.seq = pending.seq;
                }
                state.file = Some(own(rest.len() as u64 + 1));
                Ok(())
            }
            Some(rest)
                if rest.last() == Some(&b'\n')
                    && pending.bytes.starts_with(&rest[..rest.len() - 1]) =>
            {
                // A piece closed by an earlier try whose report failed.
                state.file = Some(own(rest.len() as u64));
                Ok(())
            }
            _ => {
                // A missing file of an unreachable library is no sign: the try stays.
                if let Err(err) = self.reachable() {
                    state.pending = Some(pending);
                    return Err(err);
                }
                let renewed = self.identity.renew(state.device)?;
                self.switch(state, renewed, now)
            }
        }
    }
}

#[cfg(test)]
mod tests;
