//! Local state: the merged state of every object of a library as a cache on this device
//! (data concept, sections 7 and 11).
//!
//! [`LocalState`] keeps one [`ObjectState`] per object in SQLite in the cache folder of
//! the app, together with the position read in each log. It reads only new lines and can
//! always be built again from the logs: deleting the file loses nothing. The rules are
//! described in `docs/store.md`, section "Lokaler Stand".
//!
//! The JSON of [`ObjectState`] in the column `state` is a format of the cache and of the
//! compacted state ([`crate::snapshot`]). Every change to it, every new column and every
//! change to the merge rules, the known types and operations or the rules of this state
//! raises [`STATE_SCHEMA`], so the cache is built again and no compacted state of another
//! version is taken over.
//!
//! Live documents also stand in the table `documents` with their known versions in
//! `doc_versions`, so that recognizing a file (#25) needs no pass over all objects. A
//! document that points to a smaller id (`alias`) forms a group with it; queries of a
//! document ask the whole group ([`LocalState::root`], [`LocalState::group`]); the id that
//! counts is its smallest live document ([`LocalState::canonical`]).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use annotate_model::{
    DeviceId, Hlc, LineError, LogLine, ObjectId, ObjectState, ObjectStatus, ObjectType, Op,
};
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params};
use serde_json::Value;

use crate::documents::{normalize_path, sha256_hex};
use crate::files::{FileError, FileState, LOG_FOLDER, LibraryFiles};
use crate::log::{Appended, LogKind, MAX_AHEAD_MS, StoreError, log_file};

/// Name of the local state in its cache folder.
pub const STATE_FILE: &str = "state.sqlite";

/// Version of the tables, of the JSON in `state` and of the rules that fill them. A cache
/// with another version is built again; a compacted state with another version is not
/// taken over (#38). 5 since reading positions are known (#40).
pub const STATE_SCHEMA: i64 = 5;

/// Lines applied in one transaction, together with the positions.
const BLOCK_LINES: usize = 500;

/// Logs whose download has been asked for in this process, by local state and path.
static ASKED: LazyLock<Mutex<HashSet<(PathBuf, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE logs (
    path TEXT PRIMARY KEY,
    offset INTEGER NOT NULL,
    seq INTEGER,
    seq_end INTEGER,
    waiting_since INTEGER,
    first_seq INTEGER,
    latest INTEGER
);
CREATE TABLE quarantine (
    key TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    offset INTEGER NOT NULL,
    reason TEXT NOT NULL,
    since INTEGER NOT NULL,
    line TEXT
);
CREATE INDEX quarantine_place ON quarantine (path, offset);
CREATE TABLE objects (
    t TEXT NOT NULL,
    id TEXT NOT NULL,
    doc TEXT,
    status TEXT NOT NULL,
    deleted_ms INTEGER,
    parent TEXT,
    pdf_nm TEXT,
    state TEXT,
    PRIMARY KEY (t, id)
);
CREATE INDEX objects_doc ON objects (doc, t);
CREATE INDEX objects_trash ON objects (status, deleted_ms);
CREATE INDEX objects_parent ON objects (parent);
CREATE INDEX objects_pdf ON objects (doc, pdf_nm);
CREATE TABLE documents (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    path_nfc TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    size INTEGER NOT NULL,
    pdfid TEXT,
    fingerprint TEXT,
    alias TEXT
);
CREATE INDEX documents_path ON documents (path_nfc);
CREATE INDEX documents_sha ON documents (sha256);
CREATE INDEX documents_pdfid ON documents (pdfid);
CREATE INDEX documents_fingerprint ON documents (fingerprint);
CREATE INDEX documents_alias ON documents (alias);
CREATE TABLE doc_versions (
    doc TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    PRIMARY KEY (doc, sha256)
);
CREATE INDEX doc_versions_sha ON doc_versions (sha256);
";

/// The documents of the group of `?1`: `?1` itself and every document that points to it
/// with `alias`, also through others. Put before a query that asks `doc IN grp`.
const GROUP: &str = "WITH RECURSIVE grp(id) AS (
    SELECT ?1 UNION SELECT d.id FROM documents d JOIN grp ON d.alias = grp.id
)";

const LIVE: &str = "live";
const INCOMPLETE: &str = "incomplete";
const DELETED: &str = "deleted";
const PURGED: &str = "purged";

/// What one pass over the logs brought.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refreshed {
    /// Lines read and applied (lines that changed nothing included).
    pub lines: usize,
    /// Lines that changed an object.
    pub changed: usize,
    /// The latest time per device of the lines that follow the format and that the merge
    /// takes, for the clock of this device. [`crate::LibraryStore::refresh`] counts only
    /// times up to 24 hours ahead of the wall clock, so a single line far ahead does not
    /// hide the other times of its device (data concept, section 6.2).
    pub latest: BTreeMap<DeviceId, Hlc>,
    /// Logs that could not be read in this pass, with the error. The other logs are read;
    /// these follow with the next pass.
    pub unreadable: Vec<(String, FileError)>,
    /// Logs that are not on the device in this pass; their download is asked for, and
    /// they are read once they are there.
    pub evicted: Vec<String>,
    /// Logs of other devices whose reading waits at a line that may still be in transfer
    /// (no line end or a wrong checksum, data concept 6.5); the line goes into quarantine
    /// after 24 hours. [`crate::LibraryStore::refresh`] treats them like evicted logs.
    pub waiting: Vec<String>,
    /// Lines that went into quarantine in this pass ([`LocalState::quarantine`]).
    pub quarantined: usize,
    /// Those lines, in the order they went into quarantine, for the error log (#36).
    pub new_quarantine: Vec<QuarantineEntry>,
    /// Why the device entry could not be written, if it could not
    /// ([`crate::LibraryStore::refresh`], #36). The next pass tries again.
    pub entry_error: Option<StoreError>,
    /// Objects deleted for good because they lay in the trash for 30 days
    /// ([`crate::LibraryStore::refresh`]).
    pub purged: usize,
    /// Why deleting for good stopped, if it did. The objects left over follow with the
    /// next pass.
    pub purge_error: Option<StoreError>,
    /// Documents pointed to a smaller id because they name the same file at the same path
    /// (`alias`, [`crate::LibraryStore::refresh`]).
    pub joined: usize,
    /// Why pointing documents to each other stopped, if it did. The rest follows with the
    /// next pass.
    pub join_error: Option<StoreError>,
    /// The compacted state this pass started from, `state/<device>.jsonl.zst`
    /// ([`crate::LibraryStore::refresh`], #38): only an empty local state takes one over.
    pub started_from: Option<String>,
    /// Whether this pass wrote the compacted state of this device (at most once a day).
    pub snapshot_written: bool,
    /// Why the compacted state of this device could not be written, if it could not. The
    /// next pass tries again.
    pub snapshot_error: Option<StoreError>,
    /// Conflict copies of the own log that this pass took over and deleted (#186): their
    /// lines stand in another file of the same folder now.
    pub adopted: Vec<String>,
    /// Why taking over a conflict copy of the own log or deleting the compacted state of
    /// an earlier id failed, the first error if several did. The next pass tries again.
    pub adopt_error: Option<StoreError>,
    /// Whether this pass wrote the daily backup into the data folder of the app (#39).
    pub backup_written: bool,
    /// Why the daily backup could not be written, if it could not; the next whole pass
    /// tries again. Also why the backup of the own log lines could not be written or read
    /// (#58), if the backup of the state did not fail.
    pub backup_error: Option<StoreError>,
    /// Files of own log lines this pass brought back from the backup of the own logs,
    /// each with its number of lines (#58): no file of the library held them any more.
    pub restored: Vec<(String, usize)>,
}

/// An object in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashEntry {
    pub t: ObjectType,
    pub id: ObjectId,
    pub doc: Option<ObjectId>,
    /// Time of the `del` that decides.
    pub since: Hlc,
}

/// Why a line is in quarantine (data concept 6.5, `docs/store.md`, "Einlesen").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuarantineReason {
    /// The rest of a write that broke off: a broken line followed by a valid line whose
    /// number follows the line before without a gap. Nothing is missing.
    Rest,
    /// A broken line (no valid text or a wrong checksum) with a gap in the numbers behind
    /// it, or one that stayed broken for 24 hours at the end of its log.
    Damaged,
    /// A line with a valid checksum that is no log line or breaks a rule of the format.
    Format,
    /// A line of a newer format version. It is checked again in every pass and applied
    /// once this version of the app reads it.
    Newer,
    /// A line more than 24 hours ahead of the clock of this device. It is checked again in
    /// every pass and applied once its time is near enough.
    Future,
}

impl QuarantineReason {
    /// The reason as the local state stores it: `rest`, `damaged`, `format`, `newer` or
    /// `future`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rest => "rest",
            Self::Damaged => "damaged",
            Self::Format => "format",
            Self::Newer => "newer",
            Self::Future => "future",
        }
    }

    fn parse(text: &str) -> Result<Self, StoreError> {
        Ok(match text {
            "rest" => Self::Rest,
            "damaged" => Self::Damaged,
            "format" => Self::Format,
            "newer" => Self::Newer,
            "future" => Self::Future,
            other => return Err(cache(format!("reason of a quarantined line: {other}"))),
        })
    }
}

/// A line in quarantine: not applied, reading goes on behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantineEntry {
    /// The log, relative to the root of the library.
    pub path: String,
    /// Where the line starts in the log.
    pub offset: u64,
    pub reason: QuarantineReason,
    /// When the line went into quarantine, milliseconds of the wall clock.
    pub since: u64,
}

/// What the local state knows about one log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LogPosition {
    /// Read up to here, always right behind a line end (or 0).
    offset: u64,
    /// `seq` of the last valid line before `offset`, `None` if unknown.
    seq: Option<u64>,
    /// Where that line ends: broken lines between here and the next valid line are the
    /// rest of a crash if the next number follows `seq`.
    seq_end: Option<u64>,
    /// Since when reading waits at `offset` for a line that may still be in transfer.
    waiting_since: Option<u64>,
    /// `seq` of the first valid line of the file, read from its start (#36).
    first_seq: Option<u64>,
    /// Largest time (`hlc.millis`) of the lines applied from the file.
    latest: Option<u64>,
}

/// What the local state has read of one log ([`LocalState::log_positions`], #36).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownLog {
    /// The log, relative to the root of the library.
    pub path: String,
    /// Read up to here, always right behind a line end (or 0).
    pub offset: u64,
    /// `seq` of the first valid line of the file, `None` if none is read yet.
    pub first_seq: Option<u64>,
    /// `seq` of the last valid line read, `None` if unknown.
    pub last_seq: Option<u64>,
    /// Largest time (`hlc.millis`) of the lines applied from the file.
    pub latest: Option<u64>,
    /// Since when reading waits for a line that may still be in transfer.
    pub waiting_since: Option<u64>,
}

/// Bytes of a log not applied yet, from `start` in the file.
struct Chunk {
    path: String,
    /// A month file of this device: an invalid line in it is a closed piece, never a line
    /// in transfer.
    own: bool,
    start: u64,
    bytes: Vec<u8>,
    /// Applied up to here.
    pos: usize,
    /// `seq` of the last valid line before `pos`.
    seq: Option<u64>,
    /// Where that line ends in the file.
    seq_end: Option<u64>,
    /// Since when reading waits at `pos`.
    waiting_since: Option<u64>,
    /// `seq` of the first valid line of the file.
    first_seq: Option<u64>,
    /// Largest time of the lines applied from the file.
    latest: Option<u64>,
}

impl Chunk {
    /// Position in the file up to which the lines are applied.
    fn offset(&self) -> u64 {
        self.start + self.pos as u64
    }

    fn position(&self) -> LogPosition {
        LogPosition {
            offset: self.offset(),
            seq: self.seq,
            seq_end: self.seq_end,
            waiting_since: self.waiting_since,
            first_seq: self.first_seq,
            latest: self.latest,
        }
    }

    /// Notes the number of a valid line.
    fn saw(&mut self, seq: u64) {
        self.first_seq.get_or_insert(seq);
    }
}

/// What becomes of the next line of a chunk.
enum Verdict {
    /// Apply it.
    Apply(Box<LogLine>),
    /// Pass over it, into quarantine if a reason is given (with the text of the line for
    /// the reasons that are checked again). `seq` is the number of the line if it is valid.
    Pass {
        entry: Option<(QuarantineReason, Option<String>)>,
        seq: Option<u64>,
    },
    /// The log ends here for this pass: the line may still be in transfer.
    Wait,
}

/// Where a pass over the logs stands between two blocks.
pub(crate) struct Refresh {
    /// This device, whose logs hold no line in transfer.
    own: Option<DeviceId>,
    /// Wall clock at the start of the pass.
    now: u64,
    /// Lines up to here are applied, later ones wait in quarantine (data concept 6.2).
    horizon: u64,
    /// Whether the lines in quarantine have been checked again in this pass.
    retried: bool,
    /// Logs still to read; `None` before the listing.
    queue: Option<VecDeque<String>>,
    chunk: Option<Chunk>,
    pub(crate) result: Refreshed,
}

impl Refresh {
    pub(crate) fn new(own: Option<DeviceId>, now: u64) -> Self {
        Self {
            own,
            now,
            horizon: now.saturating_add(MAX_AHEAD_MS),
            retried: false,
            queue: None,
            chunk: None,
            result: Refreshed::default(),
        }
    }

    /// Counts an applied line.
    fn count(&mut self, line: &LogLine, applied: &Applied) {
        self.result.lines += 1;
        self.result.changed += usize::from(applied.changed);
        if applied.accepted && line.hlc.millis <= self.horizon {
            self.result
                .latest
                .entry(line.hlc.device)
                .and_modify(|latest| *latest = (*latest).max(line.hlc))
                .or_insert(line.hlc);
        }
    }

    fn wait(&mut self, path: &str) {
        if !self.result.waiting.iter().any(|known| known == path) {
            self.result.waiting.push(path.to_owned());
        }
    }

    /// Counts a line that went into quarantine in this pass.
    fn quarantined(&mut self, path: &str, offset: u64, reason: QuarantineReason) {
        self.result.quarantined += 1;
        self.result.new_quarantine.push(QuarantineEntry {
            path: path.to_owned(),
            offset,
            reason,
            since: self.now,
        });
    }
}

/// Result of applying one line.
struct Applied {
    changed: bool,
    /// The line follows the format and the merge takes it (even if it changes nothing),
    /// so its time counts for the clock.
    accepted: bool,
    /// The line passes `LogLine::validate`.
    valid: bool,
    /// The state of the object after the line; `None` if it has no state (not stored yet,
    /// or an anchor deleted for good with its annotation).
    state: Option<ObjectState>,
}

/// The local state of one library.
pub struct LocalState {
    conn: Connection,
    path: PathBuf,
}

impl std::fmt::Debug for LocalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalState")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

fn cache(err: impl std::fmt::Display) -> StoreError {
    StoreError::Cache(err.to_string())
}

/// Whether SQLite says the file is no database or a broken one.
fn is_broken(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// The library id a state built again for `library` keeps from the old database at
/// `path`: the library of the old one if it was another, otherwise what the old one kept.
/// `None` if there is nothing to keep or the old database cannot be read.
fn previous_of(path: &Path, library: &str) -> Option<String> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let meta = |key: &str| -> Option<String> {
        conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .ok()
        .filter(|value| !value.is_empty())
    };
    let old = meta("library").filter(|old| old != library);
    old.or_else(|| meta("previous_library"))
        .filter(|previous| previous != library)
}

/// Removes the database with its WAL files.
fn remove_database(path: &Path) -> Result<(), StoreError> {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match fs::remove_file(PathBuf::from(name)) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(cache(format!("{}: {err}", path.display()))),
        }
    }
    Ok(())
}

/// Opens the database at `path`. Creates the tables in an empty file; `None` if the file
/// belongs to another version or library or its tables do not fit.
fn connect(path: &Path, library: &str) -> rusqlite::Result<Option<Connection>> {
    let mut conn = Connection::open(path)?;
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 0 {
        let tables: i64 =
            conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
        if tables != 0 {
            return Ok(None);
        }
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('library', ?1)",
            [library],
        )?;
        tx.pragma_update(None, "user_version", STATE_SCHEMA)?;
        tx.commit()?;
        return Ok(Some(conn));
    }
    if version != STATE_SCHEMA {
        return Ok(None);
    }
    // A table that is missing or lacks a column counts like another version.
    let fits = |conn: &Connection| -> rusqlite::Result<bool> {
        conn.query_row(
            "SELECT t, id, doc, status, deleted_ms, parent, pdf_nm, state FROM objects LIMIT 1",
            [],
            |_| Ok(()),
        )
        .optional()?;
        conn.query_row(
            "SELECT path, offset, seq, seq_end, waiting_since, first_seq, latest FROM logs LIMIT 1",
            [],
            |_| Ok(()),
        )
        .optional()?;
        conn.query_row(
            "SELECT key, path, offset, reason, since, line FROM quarantine LIMIT 1",
            [],
            |_| Ok(()),
        )
        .optional()?;
        conn.query_row(
            "SELECT id, path, path_nfc, sha256, size, pdfid, fingerprint, alias
             FROM documents LIMIT 1",
            [],
            |_| Ok(()),
        )
        .optional()?;
        conn.query_row("SELECT doc, sha256 FROM doc_versions LIMIT 1", [], |_| {
            Ok(())
        })
        .optional()?;
        let stored: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = 'library'", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(stored.as_deref() == Some(library))
    };
    match fits(&conn) {
        Ok(fits) => Ok(fits.then_some(conn)),
        Err(err) if is_broken(&err) => Err(err),
        Err(_) => Ok(None),
    }
}

/// Text of a time for SQLite, which counts in `i64`; times stay below `2^53`.
fn millis(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn parse_state(text: &str) -> Result<ObjectState, StoreError> {
    serde_json::from_str(text).map_err(|err| cache(format!("state of an object: {err}")))
}

fn parse_id(text: &str) -> Result<ObjectId, StoreError> {
    text.parse()
        .map_err(|err| cache(format!("id of an object: {err}")))
}

/// What is stored about a log, all empty if nothing is.
type PositionRow = (
    i64,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);

const POSITION_COLUMNS: &str = "offset, seq, seq_end, waiting_since, first_seq, latest";

fn position_row(row: &rusqlite::Row<'_>, from: usize) -> rusqlite::Result<PositionRow> {
    Ok((
        row.get(from)?,
        row.get(from + 1)?,
        row.get(from + 2)?,
        row.get(from + 3)?,
        row.get(from + 4)?,
        row.get(from + 5)?,
    ))
}

fn position_of(row: PositionRow) -> LogPosition {
    let number = |value: i64| u64::try_from(value).ok();
    let (offset, seq, seq_end, waiting, first_seq, latest) = row;
    LogPosition {
        offset: number(offset).unwrap_or(0),
        seq: seq.and_then(number),
        seq_end: seq_end.and_then(number),
        waiting_since: waiting.and_then(number),
        first_seq: first_seq.and_then(number),
        latest: latest.and_then(number),
    }
}

fn position(conn: &Connection, path: &str) -> Result<LogPosition, StoreError> {
    let row: Option<PositionRow> = conn
        .prepare_cached(&format!(
            "SELECT {POSITION_COLUMNS} FROM logs WHERE path = ?1"
        ))
        .and_then(|mut stmt| {
            stmt.query_row([path], |row| position_row(row, 0))
                .optional()
        })
        .map_err(cache)?;
    Ok(row.map_or_else(LogPosition::default, position_of))
}

fn set_position(conn: &Connection, path: &str, position: LogPosition) -> Result<(), StoreError> {
    conn.prepare_cached(
        "INSERT INTO logs (path, offset, seq, seq_end, waiting_since, first_seq, latest)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (path) DO UPDATE SET offset = excluded.offset, seq = excluded.seq,
             seq_end = excluded.seq_end, waiting_since = excluded.waiting_since,
             first_seq = excluded.first_seq, latest = excluded.latest",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            path,
            millis(position.offset),
            position.seq.map(millis),
            position.seq_end.map(millis),
            position.waiting_since.map(millis),
            position.first_seq.map(millis),
            position.latest.map(millis)
        ])
    })
    .map_err(cache)?;
    Ok(())
}

/// Key of a line in quarantine: SHA-256 of its bytes without the line end.
fn line_key(raw: &[u8]) -> String {
    sha256_hex(raw)
}

fn quarantined(conn: &Connection, key: &str) -> Result<bool, StoreError> {
    conn.prepare_cached("SELECT 1 FROM quarantine WHERE key = ?1")
        .and_then(|mut stmt| stmt.exists([key]))
        .map_err(cache)
}

/// Puts a line into quarantine unless it is there; returns whether it is new. The same
/// line at the same place, judged again, keeps its entry with the new reason.
fn put_in_quarantine(
    conn: &Connection,
    key: &str,
    path: &str,
    offset: u64,
    reason: QuarantineReason,
    since: u64,
    line: Option<&str>,
) -> Result<bool, StoreError> {
    let known = quarantined(conn, key)?;
    // The same line at the same place keeps its entry and time with the new reason. A
    // line that waits for its time or for a newer app takes over an entry of the same
    // bytes elsewhere that has no text, or it would never be applied.
    conn.prepare_cached(
        "INSERT INTO quarantine (key, path, offset, reason, since, line)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (key) DO UPDATE SET reason = excluded.reason, line = excluded.line,
             path = excluded.path, offset = excluded.offset
         WHERE (quarantine.path = excluded.path AND quarantine.offset = excluded.offset)
             OR (excluded.line IS NOT NULL AND quarantine.line IS NULL)",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            key,
            path,
            millis(offset),
            reason.as_str(),
            millis(since),
            line
        ])
    })
    .map_err(cache)?;
    Ok(!known)
}

/// Whether a valid line waits in quarantine for its time or for a newer app.
fn put_back(conn: &Connection, key: &str) -> Result<bool, StoreError> {
    conn.prepare_cached("SELECT 1 FROM quarantine WHERE key = ?1 AND line IS NOT NULL")
        .and_then(|mut stmt| stmt.exists([key]))
        .map_err(cache)
}

/// Forgets the entries for a line that waited at this place and was quarantined as
/// damaged before it was complete, except the entry of `keep`, the line as it is now.
fn forget_waiting(
    conn: &Connection,
    path: &str,
    offset: u64,
    keep: Option<&str>,
) -> Result<(), StoreError> {
    conn.prepare_cached(
        "DELETE FROM quarantine WHERE path = ?1 AND offset = ?2 AND reason = 'damaged'
             AND (?3 IS NULL OR key <> ?3)",
    )
    .and_then(|mut stmt| stmt.execute(params![path, millis(offset), keep]))
    .map_err(cache)?;
    Ok(())
}

/// A valid line right after broken ones whose number follows the valid line before them:
/// the broken lines in between are the rest of a crash, also those that went into
/// quarantine as damaged while they were the last line.
fn mark_rests(
    conn: &Connection,
    chunk: &Chunk,
    line: &LogLine,
    start: u64,
) -> Result<(), StoreError> {
    let (Some(seq), Some(seq_end)) = (chunk.seq, chunk.seq_end) else {
        return Ok(());
    };
    if seq_end >= start || seq.checked_add(1) != Some(line.seq) {
        return Ok(());
    }
    conn.prepare_cached(
        "UPDATE quarantine SET reason = 'rest'
         WHERE path = ?1 AND reason = 'damaged' AND offset >= ?2 AND offset < ?3",
    )
    .and_then(|mut stmt| stmt.execute(params![chunk.path, millis(seq_end), millis(start)]))
    .map_err(cache)?;
    Ok(())
}

/// The bytes of a line as text and as a log line: `Err(None)` if they are no UTF-8.
pub(crate) fn decode(raw: &[u8]) -> Result<LogLine, Option<LineError>> {
    let text = std::str::from_utf8(raw).map_err(|_| None)?;
    LogLine::decode(text).map_err(Some)
}

/// Whether the checksum of a line was found right: it was transferred whole.
pub(crate) const fn checked(decoded: &Result<LogLine, Option<LineError>>) -> bool {
    matches!(
        decoded,
        Ok(_)
            | Err(Some(
                LineError::Json(_) | LineError::NewerVersion(_) | LineError::Invalid(_)
            ))
    )
}

/// The first line with a line end and a right checksum in `bytes`: whether there is one,
/// and its `seq` if it is a valid line.
fn next_checked(bytes: &[u8]) -> Option<Option<u64>> {
    let mut rest = bytes;
    while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
        let decoded = decode(&rest[..end]);
        if checked(&decoded) {
            return Some(decoded.ok().map(|line| line.seq));
        }
        rest = &rest[end + 1..];
    }
    None
}

/// Checks the lines in quarantine that wait for their time or for this version of the
/// app again and applies those that are due.
fn retry_quarantine(conn: &Connection, pass: &mut Refresh) -> Result<(), StoreError> {
    let rows: Vec<(String, String, String)> = conn
        .prepare_cached(
            "SELECT key, path, line FROM quarantine
             WHERE reason IN ('future', 'newer') AND line IS NOT NULL ORDER BY since, key",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(cache)?;
    for (key, path, text) in rows {
        let Ok(line) = LogLine::decode(&text) else {
            continue;
        };
        if line.hlc.millis > pass.horizon {
            continue;
        }
        let applied = apply_line(conn, &line)?;
        // A line against the format stays listed, as `format`, unless it is an own one.
        let own =
            pass.own.is_some() && log_file(&path) == pass.own.map(|own| (own, LogKind::Month));
        let sql = if applied.valid || own {
            "DELETE FROM quarantine WHERE key = ?1"
        } else {
            "UPDATE quarantine SET reason = 'format', line = NULL WHERE key = ?1"
        };
        conn.prepare_cached(sql)
            .and_then(|mut stmt| stmt.execute([&key]))
            .map_err(cache)?;
        conn.prepare_cached(
            "UPDATE logs SET latest = max(coalesce(latest, 0), ?2) WHERE path = ?1",
        )
        .and_then(|mut stmt| stmt.execute(params![path, millis(line.hlc.millis)]))
        .map_err(cache)?;
        pass.count(&line, &applied);
    }
    Ok(())
}

/// Status of a stored object.
fn stored_status(conn: &Connection, t: &str, id: &str) -> Result<Option<String>, StoreError> {
    conn.prepare_cached("SELECT status FROM objects WHERE t = ?1 AND id = ?2")
        .and_then(|mut stmt| stmt.query_row([t, id], |row| row.get(0)).optional())
        .map_err(cache)
}

/// The annotation an anchor belongs to, from `data.annotation` of its `put`.
fn anchor_parent(line: &LogLine) -> Option<String> {
    if line.t != ObjectType::Anchor || line.op != Op::Put {
        return None;
    }
    let text = line.data.as_ref()?.get("annotation")?.as_str()?;
    text.parse::<ObjectId>().ok().map(|id| id.to_string())
}

/// `aa:pdf.nm` of an annotation that is not purged.
fn pdf_nm(state: &ObjectState) -> Option<String> {
    if *state.object_type() != ObjectType::Annotation {
        return None;
    }
    let fields = state.fields()?;
    fields.get("aa:pdf")?.get("nm")?.as_str().map(str::to_owned)
}

/// One live document as the table `documents` holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentRow {
    pub id: ObjectId,
    /// Path as the line wrote it.
    pub path: String,
    /// The path in normalization form C, as paths are compared.
    pub path_nfc: String,
    pub sha256: String,
    pub size: u64,
    pub pdfid: Option<String>,
    pub fingerprint: Option<String>,
    /// The smaller id this one points to, if any.
    pub alias: Option<ObjectId>,
    /// Known versions, SHA-256.
    pub versions: Vec<String>,
}

impl DocumentRow {
    /// Whether `sha256` is the current or a known version of this document.
    #[must_use]
    pub fn knows(&self, sha256: &str) -> bool {
        self.sha256 == sha256 || self.versions.iter().any(|version| version == sha256)
    }
}

/// Puts a document into the table `documents` while it is live, else takes it out.
fn sync_document(conn: &Connection, id: &str, state: &ObjectState) -> Result<(), StoreError> {
    conn.prepare_cached("DELETE FROM documents WHERE id = ?1")
        .and_then(|mut stmt| stmt.execute([id]))
        .map_err(cache)?;
    conn.prepare_cached("DELETE FROM doc_versions WHERE doc = ?1")
        .and_then(|mut stmt| stmt.execute([id]))
        .map_err(cache)?;
    if state.status() != ObjectStatus::Live {
        return Ok(());
    }
    let Some(fields) = state.fields() else {
        return Ok(());
    };
    let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_owned);
    let (Some(path), Some(sha256), Some(size)) = (
        text("path"),
        text("sha256"),
        fields.get("size").and_then(Value::as_f64),
    ) else {
        return Ok(());
    };
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the line was checked: a whole number up to 2^53 - 1"
    )]
    let size = size as i64;
    conn.prepare_cached(
        "INSERT INTO documents (id, path, path_nfc, sha256, size, pdfid, fingerprint, alias)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            id,
            path,
            normalize_path(&path),
            sha256,
            size,
            text("pdfid"),
            text("fingerprint"),
            state.alias().map(|alias| alias.to_string()),
        ])
    })
    .map_err(cache)?;
    for version in state.tags() {
        conn.prepare_cached("INSERT OR IGNORE INTO doc_versions (doc, sha256) VALUES (?1, ?2)")
            .and_then(|mut stmt| stmt.execute([id, version.as_str()]))
            .map_err(cache)?;
    }
    Ok(())
}

/// Stores one object as a row.
#[allow(clippy::too_many_arguments)]
fn upsert(
    conn: &Connection,
    t: &str,
    id: &str,
    doc: Option<String>,
    status: &str,
    deleted_ms: Option<i64>,
    parent: Option<&str>,
    pdf_nm: Option<String>,
    state: Option<String>,
) -> Result<(), StoreError> {
    conn.prepare_cached(
        "INSERT INTO objects (t, id, doc, status, deleted_ms, parent, pdf_nm, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (t, id) DO UPDATE SET doc = excluded.doc, status = excluded.status,
             deleted_ms = excluded.deleted_ms, parent = excluded.parent,
             pdf_nm = excluded.pdf_nm, state = excluded.state",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            t, id, doc, status, deleted_ms, parent, pdf_nm, state
        ])
    })
    .map_err(cache)?;
    Ok(())
}

/// Stores the state of an object as its row, a document also in `documents`. Returns the
/// status as stored.
fn store_state(
    conn: &Connection,
    id: &str,
    parent: Option<&str>,
    state: &ObjectState,
) -> Result<&'static str, StoreError> {
    let (text, deleted_ms) = match state.status() {
        ObjectStatus::Live => (LIVE, None),
        ObjectStatus::Incomplete => (INCOMPLETE, None),
        ObjectStatus::Deleted { since } => (DELETED, Some(millis(since.millis))),
        ObjectStatus::Purged { .. } => (PURGED, None),
    };
    let json = serde_json::to_string(state).map_err(cache)?;
    upsert(
        conn,
        state.object_type().as_str(),
        id,
        state.doc().map(|doc| doc.to_string()),
        text,
        deleted_ms,
        parent,
        pdf_nm(state),
        Some(json),
    )?;
    if *state.object_type() == ObjectType::Document {
        sync_document(conn, id, state)?;
    }
    Ok(text)
}

/// Applies one line to the stored state of its object.
///
/// Lines that break a rule of the format or that the merge rejects change nothing. An
/// anchor whose annotation is deleted for good counts as deleted for good itself, without
/// a line of its own; its later lines are ignored.
fn apply_line(conn: &Connection, line: &LogLine) -> Result<Applied, StoreError> {
    let t = line.t.as_str();
    let id = line.id.to_string();
    let row: Option<(String, Option<String>, Option<String>)> = conn
        .prepare_cached("SELECT status, parent, state FROM objects WHERE t = ?1 AND id = ?2")
        .and_then(|mut stmt| {
            stmt.query_row([t, id.as_str()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()
        })
        .map_err(cache)?;
    let (status, parent, stored) = match row {
        Some((status, parent, stored)) => (Some(status), parent, stored),
        None => (None, None, None),
    };
    let before = stored.as_deref().map(parse_state).transpose()?;
    let valid = line.validate().is_ok();
    if status.as_deref() == Some(PURGED) && before.is_none() {
        // An anchor deleted with its annotation.
        return Ok(Applied {
            changed: false,
            accepted: valid,
            valid,
            state: None,
        });
    }
    if !valid {
        return Ok(Applied {
            changed: false,
            accepted: false,
            valid,
            state: before,
        });
    }

    let known_parent = parent.is_some();
    let parent = parent.or_else(|| anchor_parent(line));
    if line.t == ObjectType::Anchor
        && let Some(parent) = parent.as_deref()
        && stored_status(conn, ObjectType::Annotation.as_str(), parent)?.as_deref() == Some(PURGED)
    {
        upsert(conn, t, &id, None, PURGED, None, Some(parent), None, None)?;
        return Ok(Applied {
            changed: true,
            accepted: true,
            valid,
            state: None,
        });
    }

    let mut state = before
        .clone()
        .unwrap_or_else(|| ObjectState::new(line.t.clone(), line.id));
    let applied = state.apply(line);
    if !matches!(applied, Ok(true)) {
        // The `put` of an anchor that is a tombstone already changes nothing, but its
        // annotation counts: a later `purge` of the annotation clears it like any other
        // anchor, whatever order the lines come in.
        if applied.is_ok()
            && !known_parent
            && before.is_some()
            && let Some(parent) = parent.as_deref()
        {
            conn.prepare_cached("UPDATE objects SET parent = ?1 WHERE t = ?2 AND id = ?3")
                .and_then(|mut stmt| stmt.execute([parent, t, id.as_str()]))
                .map_err(cache)?;
        }
        return Ok(Applied {
            changed: false,
            accepted: applied.is_ok(),
            valid,
            state: before,
        });
    }
    let text = store_state(conn, &id, parent.as_deref(), &state)?;
    if line.t == ObjectType::Annotation && text == PURGED && status.as_deref() != Some(PURGED) {
        conn.prepare_cached(
            "UPDATE objects SET doc = NULL, status = 'purged', deleted_ms = NULL,
                 pdf_nm = NULL, state = NULL
             WHERE t = 'anchor' AND parent = ?1",
        )
        .and_then(|mut stmt| stmt.execute([id.as_str()]))
        .map_err(cache)?;
    }
    Ok(Applied {
        changed: true,
        accepted: true,
        valid,
        state: Some(state),
    })
}

/// The bytes of a log from the stored position, or from the start if the file no longer
/// ends a line right before it (it got shorter or was replaced); then the stored number
/// and waiting are forgotten. `None` if the file is gone.
fn read_chunk(
    files: &dyn LibraryFiles,
    path: &str,
    own: bool,
    stored: LogPosition,
) -> Result<Option<Chunk>, FileError> {
    let chunk = |start: u64, bytes: Vec<u8>| {
        let kept = start == stored.offset;
        Chunk {
            path: path.to_owned(),
            own,
            start,
            bytes,
            pos: 0,
            seq: stored.seq.filter(|_| kept),
            seq_end: stored.seq_end.filter(|_| kept),
            waiting_since: stored.waiting_since.filter(|_| kept),
            // Read from the start again, the first number and the latest time are found
            // again as well.
            first_seq: stored.first_seq.filter(|_| kept && start > 0),
            latest: stored.latest.filter(|_| kept && start > 0),
        }
    };
    let whole = |files: &dyn LibraryFiles| -> Result<Option<Chunk>, FileError> {
        match files.read_from(path, 0) {
            Ok(bytes) => Ok(Some(chunk(0, bytes))),
            Err(FileError::NotFound) => Ok(None),
            Err(err) => Err(err),
        }
    };
    let offset = stored.offset;
    if offset == 0 {
        return whole(files);
    }
    match files.read_from(path, offset - 1) {
        Ok(bytes) if bytes.first() == Some(&b'\n') => Ok(Some(chunk(offset, bytes[1..].to_vec()))),
        Ok(_) => whole(files),
        Err(FileError::NotFound) => Ok(None),
        Err(err) => Err(err),
    }
}

/// Reads the lines of `chunk` while `budget` lasts. Returns whether the chunk is done for
/// this pass (read to its end, or stopped at a line that may still be in transfer).
fn read_lines(
    conn: &Connection,
    pass: &mut Refresh,
    chunk: &mut Chunk,
    budget: &mut usize,
) -> Result<bool, StoreError> {
    while *budget > 0 {
        let rest = &chunk.bytes[chunk.pos..];
        let Some(end) = rest.iter().position(|byte| *byte == b'\n') else {
            if rest.is_empty() {
                // What reading waited for is gone (an older version of the file ends
                // here): a line arriving later waits from its own start.
                if chunk.waiting_since.take().is_some() {
                    forget_waiting(conn, &chunk.path, chunk.offset(), None)?;
                }
            } else if !chunk.own {
                wait_for_tail(conn, pass, chunk)?;
            }
            return Ok(true);
        };
        let verdict = judge(conn, pass, chunk, end)?;
        let line_start = chunk.offset();
        let waited = chunk.waiting_since.take();
        let (entry, line) = match verdict {
            Verdict::Wait => {
                chunk.waiting_since = waited.or(Some(pass.now));
                pass.wait(&chunk.path);
                return Ok(true);
            }
            Verdict::Apply(line) => (None, Some(line)),
            Verdict::Pass { entry, seq } => {
                if let Some(seq) = seq {
                    chunk.saw(seq);
                    chunk.seq = Some(seq);
                    chunk.seq_end = Some(line_start + end as u64 + 1);
                }
                (entry, None)
            }
        };
        let key = line_key(&chunk.bytes[chunk.pos..chunk.pos + end]);
        if waited.is_some() {
            // The entry of the line itself stays only if it goes into quarantine again.
            let keep = entry.as_ref().map(|_| key.as_str());
            forget_waiting(conn, &chunk.path, line_start, keep)?;
        }
        if let Some((reason, text)) = entry {
            if put_in_quarantine(
                conn,
                &key,
                &chunk.path,
                line_start,
                reason,
                pass.now,
                text.as_deref(),
            )? {
                pass.quarantined(&chunk.path, line_start, reason);
            }
            if matches!(reason, QuarantineReason::Format | QuarantineReason::Newer) {
                // The number of such a line is not read: a broken line behind it counts
                // as damaged, never as the rest of a write.
                chunk.seq = None;
                chunk.seq_end = None;
            }
        }
        chunk.pos += end + 1;
        *budget -= 1;
        if let Some(line) = line {
            if !chunk.own {
                mark_rests(conn, chunk, &line, line_start)?;
            }
            let applied = apply_line(conn, &line)?;
            chunk.saw(line.seq);
            chunk.seq = Some(line.seq);
            chunk.seq_end = Some(chunk.offset());
            chunk.latest = chunk.latest.max(Some(line.hlc.millis));
            pass.count(&line, &applied);
            if !applied.valid
                && !chunk.own
                && put_in_quarantine(
                    conn,
                    &key,
                    &chunk.path,
                    line_start,
                    QuarantineReason::Format,
                    pass.now,
                    None,
                )?
            {
                pass.quarantined(&chunk.path, line_start, QuarantineReason::Format);
            }
        }
    }
    Ok(false)
}

/// What becomes of the line of `chunk` that ends `end` bytes after its position. The
/// first rule that fits counts (`docs/store.md`, "Einlesen").
fn judge(
    conn: &Connection,
    pass: &Refresh,
    chunk: &Chunk,
    end: usize,
) -> Result<Verdict, StoreError> {
    let raw = &chunk.bytes[chunk.pos..chunk.pos + end];
    let decoded = decode(raw);
    if let Ok(line) = decoded {
        if line.hlc.millis <= pass.horizon {
            return Ok(Verdict::Apply(Box::new(line)));
        }
        let seq = Some(line.seq);
        let entry = (!put_back(conn, &line_key(raw))?).then(|| {
            (
                QuarantineReason::Future,
                Some(String::from_utf8_lossy(raw).into_owned()),
            )
        });
        return Ok(Verdict::Pass { entry, seq });
    }
    let pass_over = |entry| Ok(Verdict::Pass { entry, seq: None });
    // The line reading waited for is judged again, even if its piece is in quarantine:
    // completed, it may be the rest of a crash.
    if chunk.own || (chunk.waiting_since.is_none() && quarantined(conn, &line_key(raw))?) {
        return pass_over(None);
    }
    let text = || String::from_utf8_lossy(raw).into_owned();
    match decoded {
        Err(Some(LineError::NewerVersion(_))) => {
            return pass_over(Some((QuarantineReason::Newer, Some(text()))));
        }
        Err(Some(LineError::Json(_) | LineError::Invalid(_) | LineError::TooLong(_))) => {
            return pass_over(Some((QuarantineReason::Format, None)));
        }
        _ => {}
    }
    // No text or a wrong checksum. A sync service does not leave a line half transferred
    // in the middle of a file: only the last line with a line end may still be in
    // transfer, any line before it is broken for good.
    let after = &chunk.bytes[chunk.pos + end + 1..];
    if after.contains(&b'\n') {
        let follows = chunk.seq.and_then(|seq| seq.checked_add(1));
        let reason = match next_checked(after) {
            Some(Some(next)) if Some(next) == follows => QuarantineReason::Rest,
            _ => QuarantineReason::Damaged,
        };
        return pass_over(Some((reason, None)));
    }
    match chunk.waiting_since {
        Some(since) if pass.now >= since.saturating_add(MAX_AHEAD_MS) => {
            pass_over(Some((QuarantineReason::Damaged, None)))
        }
        _ => Ok(Verdict::Wait),
    }
}

/// The end of a log of another device without a line end: reading waits there. After
/// 24 hours the piece is in quarantine and the log no longer counts as waiting; the
/// position stays, and the entry goes again once the line is complete.
fn wait_for_tail(
    conn: &Connection,
    pass: &mut Refresh,
    chunk: &mut Chunk,
) -> Result<(), StoreError> {
    let key = line_key(&chunk.bytes[chunk.pos..]);
    if quarantined(conn, &key)? {
        return Ok(());
    }
    let since = *chunk.waiting_since.get_or_insert(pass.now);
    if pass.now < since.saturating_add(MAX_AHEAD_MS) {
        pass.wait(&chunk.path);
        return Ok(());
    }
    // A piece that grew since its entry: only the latest stays.
    forget_waiting(conn, &chunk.path, chunk.offset(), None)?;
    if put_in_quarantine(
        conn,
        &key,
        &chunk.path,
        chunk.offset(),
        QuarantineReason::Damaged,
        pass.now,
        None,
    )? {
        pass.quarantined(&chunk.path, chunk.offset(), QuarantineReason::Damaged);
    }
    Ok(())
}

impl LocalState {
    /// Opens the local state in `dir`, the cache folder of this library, for the library
    /// with the id `library` (`None`: `library.json` is missing or broken).
    ///
    /// Builds the state again (an empty one, which the next [`Self::refresh`] fills) if the
    /// file is missing, belongs to another version of the tables or another library, or
    /// is no database or a broken one. Once per call; if that fails as well, the error.
    /// A state built again for another library keeps the id of the one before as
    /// [`Self::previous_library`] (#255), one built again for the same library the one it
    /// had kept.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`] if the folder or the database cannot be used.
    pub fn open(dir: &Path, library: Option<&str>) -> Result<Self, StoreError> {
        fs::create_dir_all(dir).map_err(|err| cache(format!("{}: {err}", dir.display())))?;
        let path = dir.join(STATE_FILE);
        let library = library.unwrap_or_default();
        match connect(&path, library) {
            Ok(Some(conn)) => return Ok(Self::with(conn, path)),
            Ok(None) => {}
            Err(err) if is_broken(&err) => {}
            Err(err) => return Err(cache(err)),
        }
        let previous = previous_of(&path, library);
        remove_database(&path)?;
        match connect(&path, library).map_err(cache)? {
            Some(conn) => {
                if let Some(previous) = previous {
                    conn.execute(
                        "INSERT INTO meta (key, value) VALUES ('previous_library', ?1)",
                        [previous],
                    )
                    .map_err(cache)?;
                }
                Ok(Self::with(conn, path))
            }
            None => Err(cache("the new local state does not match its library")),
        }
    }

    /// The id of the library this local state belonged to before it was built again for
    /// another one (#255): after a lost companion folder the library gets a new id, and
    /// its backups lie under the old one. `None` if it never belonged to another library.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn previous_library(&self) -> Result<Option<String>, StoreError> {
        self.conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'previous_library'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map(|value| value.filter(|value| !value.is_empty()))
            .map_err(cache)
    }

    fn with(conn: Connection, path: PathBuf) -> Self {
        Self { conn, path }
    }

    /// Path of the database.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the new lines of the logs of all devices and applies them, with `now` as
    /// the wall clock (data concept 6.5, `docs/store.md`, "Einlesen"). `own` is this
    /// device: in its own logs an invalid line is a piece the store closed after a write
    /// broke off (`docs/store.md`, "Nach einem gescheiterten Anhängen"), never a line in
    /// transfer, so reading goes on behind it. In the logs of other devices and in
    /// conflict copies, a line that may still be in transfer stops the reading of its log
    /// for up to 24 hours ([`Refreshed::waiting`]); other broken lines, lines against the
    /// format, of a newer version and more than 24 hours ahead go into quarantine
    /// ([`Self::quarantine`]), and reading goes on behind them.
    ///
    /// # Errors
    ///
    /// The error of listing the library or [`StoreError::Cache`]. What was applied before
    /// stays, with its positions. A log that cannot be read is passed over and named in
    /// [`Refreshed::unreadable`].
    pub fn refresh(
        &mut self,
        files: &dyn LibraryFiles,
        own: Option<DeviceId>,
        now: u64,
    ) -> Result<Refreshed, StoreError> {
        let mut pass = Refresh::new(own, now);
        while !self.refresh_step(files, &mut pass)? {}
        Ok(pass.result)
    }

    /// Asks for the download of a log once while it is evicted. A request that fails is
    /// asked again in the next pass; it does not stop the reading of the other logs.
    fn ask(&self, files: &dyn LibraryFiles, path: &str) {
        let key = (self.path.clone(), path.to_owned());
        let Ok(mut asked) = ASKED.lock() else {
            return;
        };
        if !asked.contains(&key) && files.start_download(path).is_ok() {
            asked.insert(key);
        }
    }

    /// Lists the logs (month files and conflict copies): those on the device go to the
    /// queue and may be asked for again once they are evicted again, evicted ones are
    /// asked for, positions of logs that are gone are forgotten.
    fn list(
        &mut self,
        files: &dyn LibraryFiles,
        evicted: &mut Vec<String>,
    ) -> Result<VecDeque<String>, StoreError> {
        let mut queue = VecDeque::new();
        let mut present = HashSet::new();
        // Only the folder of the logs: a library with many PDFs is not walked on every
        // change (#35).
        for entry in files.list_folder(LOG_FOLDER)? {
            if log_file(&entry.path).is_none() {
                continue;
            }
            present.insert(entry.path.clone());
            if entry.state == FileState::Local {
                if let Ok(mut asked) = ASKED.lock() {
                    asked.remove(&(self.path.clone(), entry.path.clone()));
                }
                queue.push_back(entry.path);
            } else {
                self.ask(files, &entry.path);
                evicted.push(entry.path);
            }
        }
        let known: Vec<String> = self
            .conn
            .prepare_cached("SELECT path FROM logs")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()
            })
            .map_err(cache)?;
        for path in known.iter().filter(|path| !present.contains(*path)) {
            self.conn
                .execute("DELETE FROM logs WHERE path = ?1", [path])
                .map_err(cache)?;
        }
        Ok(queue)
    }

    /// Applies up to [`BLOCK_LINES`] lines in one transaction. Returns whether the pass is
    /// done.
    pub(crate) fn refresh_step(
        &mut self,
        files: &dyn LibraryFiles,
        pass: &mut Refresh,
    ) -> Result<bool, StoreError> {
        if pass.queue.is_none() {
            pass.queue = Some(self.list(files, &mut pass.result.evicted)?);
        }
        let mut evicted = Vec::new();
        let tx = self.conn.transaction().map_err(cache)?;
        if !pass.retried {
            retry_quarantine(&tx, pass)?;
            pass.retried = true;
        }
        let mut budget = BLOCK_LINES;
        let done = loop {
            if pass.chunk.is_none() {
                let Some(path) = pass.queue.as_mut().and_then(VecDeque::pop_front) else {
                    break true;
                };
                let own = pass.own.is_some()
                    && log_file(&path) == pass.own.map(|own| (own, LogKind::Month));
                match read_chunk(files, &path, own, position(&tx, &path)?) {
                    Ok(Some(chunk)) => {
                        set_position(&tx, &path, chunk.position())?;
                        pass.chunk = Some(chunk);
                    }
                    Ok(None) => {
                        tx.execute("DELETE FROM logs WHERE path = ?1", [&path])
                            .map_err(cache)?;
                        continue;
                    }
                    Err(FileError::NotDownloaded) => {
                        evicted.push(path);
                        continue;
                    }
                    Err(err) => {
                        pass.result.unreadable.push((path, err));
                        continue;
                    }
                }
            }
            let Some(mut chunk) = pass.chunk.take() else {
                continue;
            };
            // A line recorded between two blocks moves the position of the own log.
            if position(&tx, &chunk.path)?.offset != chunk.offset() {
                if let Some(queue) = pass.queue.as_mut() {
                    queue.push_front(chunk.path);
                }
                continue;
            }
            let finished = read_lines(&tx, pass, &mut chunk, &mut budget)?;
            set_position(&tx, &chunk.path, chunk.position())?;
            if !finished {
                pass.chunk = Some(chunk);
            }
            if budget == 0 {
                break false;
            }
        };
        tx.commit().map_err(cache)?;
        for path in evicted {
            self.ask(files, &path);
            pass.result.evicted.push(path);
        }
        Ok(done)
    }

    /// Applies a line this device has just written. The position of its log moves past
    /// the line only if it stood right before it; otherwise [`Self::refresh`] reads the
    /// lines in between later.
    ///
    /// Returns the state of the object after the line, `None` for an anchor whose
    /// annotation is deleted for good.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`]; then nothing changed, and the next [`Self::refresh`] reads the
    /// line from the log.
    pub fn record(&mut self, appended: &Appended) -> Result<Option<ObjectState>, StoreError> {
        let tx = self.conn.transaction().map_err(cache)?;
        let applied = apply_line(&tx, &appended.line)?;
        let len = appended.line.encode().len() as u64 + 1;
        let stored = position(&tx, &appended.path)?;
        if let Some(start) = appended.end.checked_sub(len)
            && stored.offset == start
        {
            let first_seq = if start == 0 {
                Some(appended.line.seq)
            } else {
                stored.first_seq
            };
            set_position(
                &tx,
                &appended.path,
                LogPosition {
                    offset: appended.end,
                    seq: Some(appended.line.seq),
                    seq_end: Some(appended.end),
                    waiting_since: None,
                    first_seq,
                    latest: stored.latest.max(Some(appended.line.hlc.millis)),
                },
            )?;
        }
        tx.commit().map_err(cache)?;
        Ok(applied.state)
    }

    /// What this state has read of each log it knows, sorted by path (#36): how far, the
    /// first and last number, the latest time and whether reading waits.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn log_positions(&self) -> Result<Vec<KnownLog>, StoreError> {
        let rows: Vec<(String, PositionRow)> = self
            .conn
            .prepare_cached(&format!(
                "SELECT path, {POSITION_COLUMNS} FROM logs ORDER BY path"
            ))
            .and_then(|mut stmt| {
                stmt.query_map([], |row| Ok((row.get(0)?, position_row(row, 1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(cache)?;
        Ok(rows
            .into_iter()
            .map(|(path, row)| {
                let position = position_of(row);
                KnownLog {
                    path,
                    offset: position.offset,
                    first_seq: position.first_seq,
                    last_seq: position.seq,
                    latest: position.latest,
                    waiting_since: position.waiting_since,
                }
            })
            .collect())
    }

    /// The lines in quarantine, latest first: not applied, reading goes on behind them
    /// (data concept 6.5). Lines that wait for their time or for a newer version of the
    /// app leave the list once they are applied.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn quarantine(&self) -> Result<Vec<QuarantineEntry>, StoreError> {
        let rows: Vec<(String, i64, String, i64)> = self
            .conn
            .prepare_cached(
                "SELECT path, offset, reason, since FROM quarantine
                 ORDER BY since DESC, path, offset",
            )
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(cache)?;
        rows.into_iter()
            .map(|(path, offset, reason, since)| {
                Ok(QuarantineEntry {
                    path,
                    offset: u64::try_from(offset).unwrap_or(0),
                    reason: QuarantineReason::parse(&reason)?,
                    since: u64::try_from(since).unwrap_or(0),
                })
            })
            .collect()
    }

    /// The state of an object, also in the trash and as a tombstone. `None` if no line
    /// has reached it, or for an anchor deleted for good with its annotation.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn object(&self, t: &ObjectType, id: ObjectId) -> Result<Option<ObjectState>, StoreError> {
        let text: Option<Option<String>> = self
            .conn
            .prepare_cached("SELECT state FROM objects WHERE t = ?1 AND id = ?2")
            .and_then(|mut stmt| {
                stmt.query_row(params![t.as_str(), id.to_string()], |row| row.get(0))
                    .optional()
            })
            .map_err(cache)?;
        text.flatten().as_deref().map(parse_state).transpose()
    }

    fn states(
        &self,
        sql: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<ObjectState>, StoreError> {
        let texts: Vec<String> = self
            .conn
            .prepare_cached(sql)
            .and_then(|mut stmt| {
                stmt.query_map(args, |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()
            })
            .map_err(cache)?;
        texts.iter().map(|text| parse_state(text)).collect()
    }

    /// The annotations of a document and of the documents of its group that are not in
    /// the trash, ordered by id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn annotations(&self, doc: ObjectId) -> Result<Vec<ObjectState>, StoreError> {
        let root = self.root(doc)?;
        self.states(
            &format!(
                "{GROUP} SELECT state FROM objects
                 WHERE doc IN grp AND t = 'annotation' AND status = 'live'
                 ORDER BY id"
            ),
            &[&root.to_string()],
        )
    }

    /// The reading positions of all devices in a document and in the documents of its
    /// group that are not in the trash, ordered by id (#40).
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn readpos(&self, doc: ObjectId) -> Result<Vec<ObjectState>, StoreError> {
        let root = self.root(doc)?;
        self.states(
            &format!(
                "{GROUP} SELECT state FROM objects
                 WHERE doc IN grp AND t = 'readpos' AND status = 'live'
                 ORDER BY id"
            ),
            &[&root.to_string()],
        )
    }

    /// The anchors of a document and of the documents of its group whose annotation is not
    /// in the trash, ordered by id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn anchors(&self, doc: ObjectId) -> Result<Vec<ObjectState>, StoreError> {
        let root = self.root(doc)?;
        self.states(
            &format!(
                "{GROUP} SELECT a.state FROM objects a
                 JOIN objects p ON p.t = 'annotation' AND p.id = a.parent AND p.status = 'live'
                 WHERE a.doc IN grp AND a.t = 'anchor' AND a.status = 'live'
                 ORDER BY a.id"
            ),
            &[&root.to_string()],
        )
    }

    /// Annotations of a document and of the documents of its group with this
    /// `aa:pdf.nm`, in the trash included, ordered by id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn find_by_pdf_nm(&self, doc: ObjectId, nm: &str) -> Result<Vec<ObjectState>, StoreError> {
        let root = self.root(doc)?;
        self.states(
            &format!(
                "{GROUP} SELECT state FROM objects
                 WHERE doc IN grp AND pdf_nm = ?2 AND t = 'annotation'
                     AND status IN ('live', 'deleted')
                 ORDER BY id"
            ),
            &[&root.to_string(), &nm],
        )
    }

    /// Annotations, excerpts and cards in the trash, of one document with its group or of
    /// all, latest deletion first.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn trash(&self, doc: Option<ObjectId>) -> Result<Vec<TrashEntry>, StoreError> {
        let root = doc.map(|doc| self.root(doc)).transpose()?;
        self.trash_where(root, None)
    }

    /// The document id that counts for `doc`: the root of its group ([`Self::root`]) if it
    /// is a live document, else the smallest live document of the group (the root went to
    /// the trash), else `doc` itself.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn canonical(&self, doc: ObjectId) -> Result<ObjectId, StoreError> {
        let root = self.root(doc)?;
        if self.document(root)?.is_some() {
            return Ok(root);
        }
        // Every member of the group but the root has a row in `documents`, so it is live.
        Ok(self
            .group(root)?
            .into_iter()
            .find(|id| *id != root)
            .unwrap_or(doc))
    }

    /// The root of the group of `doc`: following `alias` as long as the table `documents`
    /// names one, also to a document that is no longer live. `doc` itself if it points
    /// nowhere or is no live document. Groups and the joining of two ids (`alias`) go by
    /// the root, so every device ends with the same groups.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn root(&self, doc: ObjectId) -> Result<ObjectId, StoreError> {
        let mut current = doc;
        // Every step goes to a smaller id, so the chain ends; the set guards a broken cache.
        let mut seen = HashSet::new();
        while seen.insert(current) {
            let alias: Option<Option<String>> = self
                .conn
                .prepare_cached("SELECT alias FROM documents WHERE id = ?1")
                .and_then(|mut stmt| {
                    stmt.query_row([current.to_string()], |row| row.get(0))
                        .optional()
                })
                .map_err(cache)?;
            match alias.flatten() {
                Some(next) => current = parse_id(&next)?,
                None => break,
            }
        }
        Ok(current)
    }

    /// The documents of the group with the root `root` ([`Self::root`]): `root` and every
    /// live document that points to it, also through others, ordered by id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn group(&self, root: ObjectId) -> Result<Vec<ObjectId>, StoreError> {
        let ids: Vec<String> = self
            .conn
            .prepare_cached(&format!("{GROUP} SELECT id FROM grp ORDER BY id"))
            .and_then(|mut stmt| {
                stmt.query_map([root.to_string()], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()
            })
            .map_err(cache)?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    /// A live document, `None` if it is none.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn document(&self, doc: ObjectId) -> Result<Option<DocumentRow>, StoreError> {
        Ok(self
            .document_rows("WHERE id = ?1", &[&doc.to_string()])?
            .into_iter()
            .next())
    }

    /// All live documents, ordered by id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn documents(&self) -> Result<Vec<DocumentRow>, StoreError> {
        self.document_rows("", &[])
    }

    /// Live documents that name the same file at the same path: per hash and path (in
    /// normalization form C) with more than one document, their ids ordered by id.
    pub(crate) fn same_files(&self) -> Result<Vec<Vec<ObjectId>>, StoreError> {
        let lists: Vec<String> = self
            .conn
            .prepare_cached(
                "SELECT group_concat(id, ' ') FROM (SELECT id, sha256, path_nfc FROM documents
                 ORDER BY id) GROUP BY sha256, path_nfc HAVING count(*) > 1",
            )
            .and_then(|mut stmt| {
                stmt.query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()
            })
            .map_err(cache)?;
        lists
            .iter()
            .map(|list| list.split(' ').map(parse_id).collect())
            .collect()
    }

    /// Live documents at this path, compared in normalization form C.
    pub(crate) fn documents_at(&self, path: &str) -> Result<Vec<DocumentRow>, StoreError> {
        self.document_rows("WHERE path_nfc = ?1", &[&normalize_path(path)])
    }

    /// Live documents whose current or known version has this SHA-256.
    pub(crate) fn documents_with_hash(&self, sha256: &str) -> Result<Vec<DocumentRow>, StoreError> {
        self.document_rows(
            "WHERE sha256 = ?1 OR id IN (SELECT doc FROM doc_versions WHERE sha256 = ?1)",
            &[&sha256],
        )
    }

    /// Live documents with this PDF id.
    pub(crate) fn documents_with_pdfid(&self, pdfid: &str) -> Result<Vec<DocumentRow>, StoreError> {
        self.document_rows("WHERE pdfid = ?1", &[&pdfid])
    }

    /// Live documents with this text fingerprint.
    pub(crate) fn documents_with_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Vec<DocumentRow>, StoreError> {
        self.document_rows("WHERE fingerprint = ?1", &[&fingerprint])
    }

    fn document_rows(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<DocumentRow>, StoreError> {
        type Row = (
            String,
            String,
            String,
            String,
            i64,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let rows: Vec<Row> = self
            .conn
            .prepare_cached(&format!(
                "SELECT id, path, path_nfc, sha256, size, pdfid, fingerprint, alias
                 FROM documents {filter} ORDER BY id"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(args, |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<Row>>>()
            })
            .map_err(cache)?;
        let mut documents = Vec::with_capacity(rows.len());
        for (id, path, path_nfc, sha256, size, pdfid, fingerprint, alias) in rows {
            let versions: Vec<String> = self
                .conn
                .prepare_cached("SELECT sha256 FROM doc_versions WHERE doc = ?1 ORDER BY sha256")
                .and_then(|mut stmt| {
                    stmt.query_map([&id], |row| row.get(0))?
                        .collect::<rusqlite::Result<Vec<String>>>()
                })
                .map_err(cache)?;
            documents.push(DocumentRow {
                id: parse_id(&id)?,
                path,
                path_nfc,
                sha256,
                size: u64::try_from(size).unwrap_or(0),
                pdfid,
                fingerprint,
                alias: alias.as_deref().map(parse_id).transpose()?,
                versions,
            });
        }
        Ok(documents)
    }

    /// The highest number of a valid line this state has read or recorded in a log of
    /// `device`, month files and conflict copies alike; `None` if it knows none. The
    /// store compares it with its own log to find out that a sync service brought back
    /// an older version (#188, `docs/store.md`, "Gerätekennung").
    pub(crate) fn own_seq(&self, device: DeviceId) -> Result<Option<u64>, StoreError> {
        let rows: Vec<(String, i64)> = self
            .conn
            .prepare_cached("SELECT path, seq FROM logs WHERE seq IS NOT NULL")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(cache)?;
        Ok(rows
            .into_iter()
            .filter(|(path, _)| log_file(path).is_some_and(|(id, _)| id == device))
            .filter_map(|(_, seq)| u64::try_from(seq).ok())
            .max())
    }

    /// Annotations, excerpts and cards in the trash since `cutoff_ms` or earlier.
    pub(crate) fn expired(&self, cutoff_ms: u64) -> Result<Vec<TrashEntry>, StoreError> {
        self.trash_where(None, Some(cutoff_ms))
    }

    fn trash_where(
        &self,
        doc: Option<ObjectId>,
        cutoff_ms: Option<u64>,
    ) -> Result<Vec<TrashEntry>, StoreError> {
        let rows: Vec<(String, String, Option<String>, String)> = self
            .conn
            .prepare_cached(&format!(
                "{GROUP} SELECT t, id, doc, state FROM objects
                 WHERE status = 'deleted' AND t IN ('annotation', 'excerpt', 'card')
                     AND (?1 IS NULL OR doc IN grp) AND (?2 IS NULL OR deleted_ms <= ?2)"
            ))
            .and_then(|mut stmt| {
                stmt.query_map(
                    params![doc.map(|doc| doc.to_string()), cutoff_ms.map(millis)],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(cache)?;
        let mut entries = Vec::with_capacity(rows.len());
        for (t, id, doc, state) in rows {
            let ObjectStatus::Deleted { since } = parse_state(&state)?.status() else {
                continue;
            };
            entries.push(TrashEntry {
                t: ObjectType::parse(&t),
                id: parse_id(&id)?,
                doc: doc.as_deref().map(parse_id).transpose()?,
                since,
            });
        }
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.since));
        Ok(entries)
    }
}

#[cfg(test)]
mod fuzz;
mod snapshot;
pub(crate) use snapshot::Imported;
#[cfg(test)]
pub(crate) mod tests;
