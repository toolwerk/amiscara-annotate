//! Local state: the merged state of every object of a library as a cache on this device
//! (data concept, sections 7 and 11).
//!
//! [`LocalState`] keeps one [`ObjectState`] per object in SQLite in the cache folder of
//! the app, together with the position read in each log. It reads only new lines and can
//! always be built again from the logs: deleting the file loses nothing. The rules are
//! described in `docs/store.md`, section "Lokaler Stand".
//!
//! The JSON of [`ObjectState`] in the column `state` is a format of the cache. Every change
//! to it and every new column raises [`STATE_SCHEMA`], so the cache is built again.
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

use annotate_model::{DeviceId, Hlc, LogLine, ObjectId, ObjectState, ObjectStatus, ObjectType, Op};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use serde_json::Value;

use crate::documents::normalize_path;
use crate::files::{FileError, FileState, LibraryFiles};
use crate::log::{Appended, StoreError, log_device};

/// Name of the local state in its cache folder.
pub const STATE_FILE: &str = "state.sqlite";

/// Version of the tables and of the JSON in `state`. A cache with another version is
/// built again.
pub const STATE_SCHEMA: i64 = 2;

/// Lines applied in one transaction, together with the positions.
const BLOCK_LINES: usize = 500;

/// Logs whose download has been asked for in this process, by local state and path.
static ASKED: LazyLock<Mutex<HashSet<(PathBuf, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE logs (path TEXT PRIMARY KEY, offset INTEGER NOT NULL);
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

/// Bytes of a log not applied yet, from `start` in the file.
struct Chunk {
    path: String,
    start: u64,
    bytes: Vec<u8>,
    /// Applied up to here.
    pos: usize,
}

impl Chunk {
    /// Position in the file up to which the lines are applied.
    fn offset(&self) -> u64 {
        self.start + self.pos as u64
    }
}

/// Where a pass over the logs stands between two blocks.
pub(crate) struct Refresh {
    /// This device, whose logs hold no line in transfer.
    own: Option<DeviceId>,
    /// Latest milliseconds that count for [`Refreshed::latest`].
    horizon: u64,
    /// Logs still to read; `None` before the listing.
    queue: Option<VecDeque<String>>,
    chunk: Option<Chunk>,
    pub(crate) result: Refreshed,
}

impl Refresh {
    pub(crate) fn new(own: Option<DeviceId>, horizon: u64) -> Self {
        Self {
            own,
            horizon,
            queue: None,
            chunk: None,
            result: Refreshed::default(),
        }
    }
}

/// Result of applying one line.
struct Applied {
    changed: bool,
    /// The line follows the format and the merge takes it (even if it changes nothing),
    /// so its time counts for the clock.
    accepted: bool,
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
        conn.query_row("SELECT path, offset FROM logs LIMIT 1", [], |_| Ok(()))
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

/// Position read in a log, 0 if none is stored.
fn position(conn: &Connection, path: &str) -> Result<u64, StoreError> {
    let offset: Option<i64> = conn
        .prepare_cached("SELECT offset FROM logs WHERE path = ?1")
        .and_then(|mut stmt| stmt.query_row([path], |row| row.get(0)).optional())
        .map_err(cache)?;
    Ok(offset
        .and_then(|offset| u64::try_from(offset).ok())
        .unwrap_or(0))
}

fn set_position(conn: &Connection, path: &str, offset: u64) -> Result<(), StoreError> {
    conn.prepare_cached(
        "INSERT INTO logs (path, offset) VALUES (?1, ?2)
         ON CONFLICT (path) DO UPDATE SET offset = excluded.offset",
    )
    .and_then(|mut stmt| stmt.execute(params![path, millis(offset)]))
    .map_err(cache)?;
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
            state: None,
        });
    }
    if !valid {
        return Ok(Applied {
            changed: false,
            accepted: false,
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
            state: before,
        });
    }
    let (text, deleted_ms) = match state.status() {
        ObjectStatus::Live => (LIVE, None),
        ObjectStatus::Incomplete => (INCOMPLETE, None),
        ObjectStatus::Deleted { since } => (DELETED, Some(millis(since.millis))),
        ObjectStatus::Purged { .. } => (PURGED, None),
    };
    let json = serde_json::to_string(&state).map_err(cache)?;
    upsert(
        conn,
        t,
        &id,
        state.doc().map(|doc| doc.to_string()),
        text,
        deleted_ms,
        parent.as_deref(),
        pdf_nm(&state),
        Some(json),
    )?;
    if line.t == ObjectType::Document {
        sync_document(conn, &id, &state)?;
    }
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
        state: Some(state),
    })
}

/// The bytes of a log from `offset`, or from the start if the file no longer ends a line
/// right before `offset` (it got shorter or was replaced). `None` if the file is gone.
fn read_chunk(
    files: &dyn LibraryFiles,
    path: &str,
    offset: u64,
) -> Result<Option<Chunk>, FileError> {
    let whole = |files: &dyn LibraryFiles| -> Result<Option<Chunk>, FileError> {
        match files.read_from(path, 0) {
            Ok(bytes) => Ok(Some(Chunk {
                path: path.to_owned(),
                start: 0,
                bytes,
                pos: 0,
            })),
            Err(FileError::NotFound) => Ok(None),
            Err(err) => Err(err),
        }
    };
    if offset == 0 {
        return whole(files);
    }
    match files.read_from(path, offset - 1) {
        Ok(bytes) if bytes.first() == Some(&b'\n') => Ok(Some(Chunk {
            path: path.to_owned(),
            start: offset,
            bytes: bytes[1..].to_vec(),
            pos: 0,
        })),
        Ok(_) => whole(files),
        Err(FileError::NotFound) => Ok(None),
        Err(err) => Err(err),
    }
}

impl LocalState {
    /// Opens the local state in `dir`, the cache folder of this library, for the library
    /// with the id `library` (`None`: `library.json` is missing or broken).
    ///
    /// Builds the state again (an empty one, which the next [`Self::refresh`] fills) if the
    /// file is missing, belongs to another version of the tables or another library, or
    /// is no database or a broken one. Once per call; if that fails as well, the error.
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
        remove_database(&path)?;
        match connect(&path, library).map_err(cache)? {
            Some(conn) => Ok(Self::with(conn, path)),
            None => Err(cache("the new local state does not match its library")),
        }
    }

    fn with(conn: Connection, path: PathBuf) -> Self {
        Self { conn, path }
    }

    /// Path of the database.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the new lines of the logs of all devices and applies them. `own` is this
    /// device: in its own logs an invalid line is a piece the store closed after a write
    /// broke off (`docs/store.md`, "Nach einem gescheiterten Anhängen"), never a line in
    /// transfer, so reading goes on behind it.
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
    ) -> Result<Refreshed, StoreError> {
        let mut pass = Refresh::new(own, u64::MAX);
        while !self.refresh_step(files, &mut pass)? {}
        Ok(pass.result)
    }

    /// Asks for the download of a log once per process. A request that fails is asked
    /// again in the next pass; it does not stop the reading of the other logs.
    fn ask(&self, files: &dyn LibraryFiles, path: &str) {
        let key = (self.path.clone(), path.to_owned());
        let Ok(mut asked) = ASKED.lock() else {
            return;
        };
        if !asked.contains(&key) && files.start_download(path).is_ok() {
            asked.insert(key);
        }
    }

    /// Lists the logs: those on the device go to the queue, evicted ones are asked for,
    /// positions of logs that are gone are forgotten.
    fn list(
        &mut self,
        files: &dyn LibraryFiles,
        evicted: &mut Vec<String>,
    ) -> Result<VecDeque<String>, StoreError> {
        let mut queue = VecDeque::new();
        let mut present = HashSet::new();
        for entry in files.list()? {
            if log_device(&entry.path).is_none() {
                continue;
            }
            present.insert(entry.path.clone());
            if entry.state == FileState::Local {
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
        let mut budget = BLOCK_LINES;
        let done = loop {
            if pass.chunk.is_none() {
                let Some(path) = pass.queue.as_mut().and_then(VecDeque::pop_front) else {
                    break true;
                };
                match read_chunk(files, &path, position(&tx, &path)?) {
                    Ok(Some(chunk)) => {
                        set_position(&tx, &path, chunk.start)?;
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
            let Some(chunk) = pass.chunk.as_mut() else {
                continue;
            };
            // A line recorded between two blocks moves the position of the own log.
            if position(&tx, &chunk.path)? != chunk.offset() {
                let path = chunk.path.clone();
                pass.chunk = None;
                if let Some(queue) = pass.queue.as_mut() {
                    queue.push_front(path);
                }
                continue;
            }
            let mut finished = false;
            while budget > 0 {
                let rest = &chunk.bytes[chunk.pos..];
                let Some(end) = rest.iter().position(|byte| *byte == b'\n') else {
                    finished = true;
                    break;
                };
                let Some(line) = std::str::from_utf8(&rest[..end])
                    .ok()
                    .and_then(|text| LogLine::decode(text).ok())
                else {
                    if pass.own.is_some() && log_device(&chunk.path) == pass.own {
                        // A closed piece in the own log: passed over.
                        chunk.pos += end + 1;
                        budget -= 1;
                        continue;
                    }
                    // The position stays before the first invalid line (data concept 6.5).
                    finished = true;
                    break;
                };
                let applied = apply_line(&tx, &line)?;
                chunk.pos += end + 1;
                budget -= 1;
                pass.result.lines += 1;
                pass.result.changed += usize::from(applied.changed);
                if applied.accepted && line.hlc.millis <= pass.horizon {
                    pass.result
                        .latest
                        .entry(line.hlc.device)
                        .and_modify(|latest| *latest = (*latest).max(line.hlc))
                        .or_insert(line.hlc);
                }
            }
            set_position(&tx, &chunk.path, chunk.offset())?;
            if finished {
                pass.chunk = None;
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
        if let Some(start) = appended.end.checked_sub(len)
            && position(&tx, &appended.path)? == start
        {
            set_position(&tx, &appended.path, appended.end)?;
        }
        tx.commit().map_err(cache)?;
        Ok(applied.state)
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
mod tests;
