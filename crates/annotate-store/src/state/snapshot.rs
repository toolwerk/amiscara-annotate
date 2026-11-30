//! Writing the local state as a compacted state and starting from one (#38,
//! `docs/store.md`, "Verdichteter Stand"). The format is in [`crate::snapshot`].

use std::collections::BTreeMap;

use annotate_model::document::hex;
use annotate_model::{DeviceId, Hlc, LineError, LogLine, ObjectId};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::{
    LocalState, LogPosition, PURGED, QuarantineReason, STATE_SCHEMA, cache, line_key,
    put_in_quarantine, set_position, store_state, upsert,
};
use crate::log::{StoreError, log_file};
use crate::snapshot::{
    Deferred, Header, Item, SNAPSHOT_FORMAT, SnapshotError, SnapshotLog, SnapshotWriter,
    read_snapshot,
};

/// Day (`yyyy-mm-dd`, UTC) on which this device last wrote or took over a compacted state.
const SNAPSHOT_DAY: &str = "snapshot_day";
/// What the local state had read when this device last wrote its compacted state.
const SNAPSHOT_MARK: &str = "snapshot_mark";

fn unusable(detail: impl std::fmt::Display) -> SnapshotError {
    SnapshotError::Unusable(detail.to_string())
}

fn number(value: Option<i64>) -> Option<u64> {
    value.and_then(|value| u64::try_from(value).ok())
}

/// What taking over a compacted state brought.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Imported {
    /// Objects taken over.
    pub(crate) objects: usize,
    /// The latest time per device the objects hold, for the clock.
    pub(crate) times: BTreeMap<DeviceId, Hlc>,
}

/// Checks a line that waits in quarantine as the reading of a log would have put it
/// there: in a log, at most [`annotate_model::MAX_LINE_BYTES`] long (`LogLine::decode`
/// refuses a longer one), of a newer format version (or one
/// this app reads already) for `newer`, a line that decodes for `future`. Whether it is
/// due is decided by the next pass.
fn check_deferred(deferred: &Deferred) -> Result<QuarantineReason, SnapshotError> {
    if log_file(&deferred.path).is_none() {
        return Err(unusable(format!("deferred line in {}", deferred.path)));
    }
    // As the reading of a log decides: a line of a newer version (which this app may
    // already read), or a line that decodes; the rules of the format are checked once it
    // is due.
    match (deferred.deferred.as_str(), LogLine::decode(&deferred.line)) {
        ("newer", Err(LineError::NewerVersion(_)) | Ok(_)) => Ok(QuarantineReason::Newer),
        ("future", Ok(_)) => Ok(QuarantineReason::Future),
        (reason, _) => Err(unusable(format!("deferred line that is not {reason}"))),
    }
}

/// SHA-256 over what a state has read: path, position and latest time of every log and
/// the keys of the lines that wait for their time or a newer app.
fn mark_of(conn: &Connection) -> Result<String, StoreError> {
    let mut hash = Sha256::new();
    let logs: Vec<(String, i64, Option<i64>)> = conn
        .prepare_cached("SELECT path, offset, latest FROM logs ORDER BY path")
        .and_then(|mut stmt| {
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(cache)?;
    for (path, offset, latest) in logs {
        hash.update(format!("{path}\t{offset}\t{latest:?}\n").as_bytes());
    }
    let keys: Vec<String> = conn
        .prepare_cached(
            "SELECT key FROM quarantine
             WHERE reason IN ('future', 'newer') AND line IS NOT NULL ORDER BY key",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(cache)?;
    for key in keys {
        hash.update(format!("{key}\n").as_bytes());
    }
    Ok(hex(&hash.finalize()))
}

impl LocalState {
    /// Whether nothing has been read or recorded yet: no position, no object and no line in
    /// quarantine. Only such a state starts from a compacted state.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub(crate) fn is_empty(&self) -> Result<bool, StoreError> {
        self.conn
            .query_row(
                "SELECT NOT EXISTS (SELECT 1 FROM logs) AND NOT EXISTS (SELECT 1 FROM objects)
                     AND NOT EXISTS (SELECT 1 FROM quarantine)",
                [],
                |row| row.get(0),
            )
            .map_err(cache)
    }

    /// Whether this state has read a log.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub(crate) fn has_logs(&self) -> Result<bool, StoreError> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM logs)", [], |row| row.get(0))
            .map_err(cache)
    }

    /// The id of the library this state belongs to, `None` while `library.json` is
    /// missing or broken.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub(crate) fn library(&self) -> Result<Option<String>, StoreError> {
        Ok(self.meta("library")?.filter(|library| !library.is_empty()))
    }

    fn meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")
            .and_then(|mut stmt| stmt.query_row([key], |row| row.get(0)).optional())
            .map_err(cache)
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn
            .prepare_cached(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            )
            .and_then(|mut stmt| stmt.execute([key, value]))
            .map_err(cache)?;
        Ok(())
    }

    /// SHA-256 over what this state has read: path, position and latest time of every log
    /// and the keys of the lines that wait for their time or a newer app.
    fn mark(&self) -> Result<String, StoreError> {
        mark_of(&self.conn)
    }

    /// Whether a compacted state is due on `today` (`yyyy-mm-dd`): a log has been read,
    /// none was written or taken over today yet, and something was read since the last
    /// one. `Some` with the mark to pass to [`Self::snapshot_written`] once the file is written.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub(crate) fn snapshot_due(&self, today: &str) -> Result<Option<String>, StoreError> {
        let read: bool = self
            .conn
            .query_row("SELECT EXISTS (SELECT 1 FROM logs)", [], |row| row.get(0))
            .map_err(cache)?;
        if !read || self.meta(SNAPSHOT_DAY)?.as_deref() == Some(today) {
            return Ok(None);
        }
        let mark = self.mark()?;
        if self.meta(SNAPSHOT_MARK)?.as_deref() == Some(mark.as_str()) {
            return Ok(None);
        }
        Ok(Some(mark))
    }

    /// Notes that the compacted state with `mark` is written on `today`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub(crate) fn snapshot_written(&self, today: &str, mark: &str) -> Result<(), StoreError> {
        self.set_meta(SNAPSHOT_DAY, today)?;
        self.set_meta(SNAPSHOT_MARK, mark)
    }

    /// The compacted state of this state, written by `device` at `written` (ms), in one
    /// read transaction: every object, the position in every log (without waiting, which
    /// each device does on its own) and the lines that wait for their time or a newer app.
    /// [`SnapshotWriter::finish`] compresses it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`]; also if `library.json` was missing when the state was opened.
    pub(crate) fn export_snapshot(
        &mut self,
        device: DeviceId,
        written: u64,
    ) -> Result<SnapshotWriter, StoreError> {
        let library = self
            .library()?
            .ok_or_else(|| cache("compacted state of a library without id"))?;
        let tx = self.conn.transaction().map_err(cache)?;
        type LogRow = (
            String,
            i64,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
        );
        let logs: Vec<LogRow> = tx
            .prepare_cached(
                "SELECT path, offset, seq, seq_end, first_seq, latest FROM logs ORDER BY path",
            )
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(cache)?;
        let header = Header {
            v: SNAPSHOT_FORMAT,
            library,
            device,
            schema: STATE_SCHEMA,
            written,
            logs: logs
                .into_iter()
                .map(
                    |(path, offset, seq, seq_end, first_seq, latest)| SnapshotLog {
                        path,
                        offset: number(Some(offset)).unwrap_or(0),
                        seq: number(seq),
                        seq_end: number(seq_end),
                        first_seq: number(first_seq),
                        latest: number(latest),
                    },
                )
                .collect(),
        };
        let mut writer = SnapshotWriter::new(&header)?;
        {
            let mut stmt = tx
                .prepare("SELECT t, id, parent, state FROM objects ORDER BY t, id")
                .map_err(cache)?;
            let mut rows = stmt.query([]).map_err(cache)?;
            while let Some(row) = rows.next().map_err(cache)? {
                let t: String = row.get(0).map_err(cache)?;
                let id: String = row.get(1).map_err(cache)?;
                let parent: Option<String> = row.get(2).map_err(cache)?;
                let state: Option<String> = row.get(3).map_err(cache)?;
                writer.object(&t, &id, parent.as_deref(), state.as_deref())?;
            }
        }
        let deferred: Vec<(String, i64, String, i64, String)> = tx
            .prepare(
                "SELECT path, offset, reason, since, line FROM quarantine
                 WHERE reason IN ('future', 'newer') AND line IS NOT NULL ORDER BY key",
            )
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(cache)?;
        for (path, offset, reason, since, line) in deferred {
            writer.deferred(&Deferred {
                deferred: reason,
                path,
                offset: number(Some(offset)).unwrap_or(0),
                since: number(Some(since)).unwrap_or(0),
                line,
            })?;
        }
        tx.commit().map_err(cache)?;
        Ok(writer)
    }

    /// Takes over the compacted state `bytes` of `device` (named by its file) into this
    /// empty state, in one transaction: the objects, the lines that wait for their time
    /// or a newer app, the positions, and `today` with the mark of what is read as the
    /// last compacted state, so this device writes its own only after it has read more.
    /// `horizon` is the wall clock plus 24 hours: a state with a later time is not taken
    /// over, as its line would wait in quarantine (data concept 6.2).
    ///
    /// # Errors
    ///
    /// [`SnapshotError::Unusable`] if this state is not empty, the library has no id, or
    /// the file breaks a rule ([`read_snapshot`]), has another format version or
    /// [`STATE_SCHEMA`], belongs to another library or device, names no position or a
    /// position in no log, holds a time after `horizon` or a deferred line that would not
    /// wait in quarantine; nothing is taken over then. [`SnapshotError::Store`] if SQLite fails.
    pub(crate) fn import_snapshot(
        &mut self,
        bytes: &[u8],
        device: DeviceId,
        today: &str,
        horizon: u64,
    ) -> Result<Imported, SnapshotError> {
        let library = self
            .library()?
            .ok_or_else(|| unusable("library without id"))?;
        if !self.is_empty()? {
            return Err(unusable("the local state is not empty"));
        }
        let tx = self.conn.transaction().map_err(cache)?;
        let mut imported = Imported::default();
        let check = |header: &Header| {
            if header.v != SNAPSHOT_FORMAT {
                return Err(unusable(format!("format version {}", header.v)));
            }
            if header.schema != STATE_SCHEMA {
                return Err(unusable(format!("schema {}", header.schema)));
            }
            if header.library != library {
                return Err(unusable("another library"));
            }
            if header.device != device {
                return Err(unusable("another device than its name"));
            }
            if header.logs.is_empty() {
                return Err(unusable("no log read"));
            }
            Ok(())
        };
        let header = read_snapshot(bytes, check, |item| {
            match item {
                Item::Object(object) => {
                    imported.objects += 1;
                    let parsed = object.id.parse::<ObjectId>().map_err(unusable)?;
                    if parsed.to_string() != object.id {
                        return Err(unusable(format!("id {}", object.id)));
                    }
                    if let Some(parent) = &object.parent {
                        parent.parse::<ObjectId>().map_err(unusable)?;
                    }
                    match &object.state {
                        Some(state) => {
                            for (device, hlc) in state.latest_times() {
                                if hlc.millis > horizon {
                                    return Err(unusable(format!(
                                        "{} {} more than 24 hours ahead",
                                        object.t, object.id
                                    )));
                                }
                                imported
                                    .times
                                    .entry(device)
                                    .and_modify(|at| *at = (*at).max(hlc))
                                    .or_insert(hlc);
                            }
                            store_state(&tx, &object.id, object.parent.as_deref(), state)?;
                        }
                        None => upsert(
                            &tx,
                            &object.t,
                            &object.id,
                            None,
                            PURGED,
                            None,
                            object.parent.as_deref(),
                            None,
                            None,
                        )?,
                    }
                }
                Item::Deferred(deferred) => {
                    let reason = check_deferred(&deferred)?;
                    put_in_quarantine(
                        &tx,
                        &line_key(deferred.line.as_bytes()),
                        &deferred.path,
                        deferred.offset,
                        reason,
                        deferred.since,
                        Some(&deferred.line),
                    )?;
                }
            }
            Ok(())
        })?;
        // An anchor deleted with its annotation comes without state: its annotation must be
        // deleted for good in the same compacted state, or the anchor would swallow every
        // later line of it.
        let orphans: i64 = tx
            .query_row(
                "SELECT count(*) FROM objects a WHERE a.t = 'anchor' AND a.state IS NULL
                     AND NOT EXISTS (SELECT 1 FROM objects p WHERE p.t = 'annotation'
                         AND p.id = a.parent AND p.status = 'purged')",
                [],
                |row| row.get(0),
            )
            .map_err(cache)?;
        if orphans > 0 {
            return Err(unusable(
                "anchor without state whose annotation is not purged",
            ));
        }
        for log in &header.logs {
            if log_file(&log.path).is_none() {
                return Err(unusable(format!("position in {}", log.path)));
            }
            if log.latest.is_some_and(|latest| latest > horizon) {
                return Err(unusable(format!("latest time of {} ahead", log.path)));
            }
            set_position(
                &tx,
                &log.path,
                LogPosition {
                    offset: log.offset,
                    seq: log.seq,
                    seq_end: log.seq_end,
                    waiting_since: None,
                    first_seq: log.first_seq,
                    latest: log.latest,
                },
            )?;
        }
        let mark = mark_of(&tx)?;
        for (key, value) in [(SNAPSHOT_DAY, today), (SNAPSHOT_MARK, mark.as_str())] {
            tx.prepare_cached(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            )
            .and_then(|mut stmt| stmt.execute(params![key, value]))
            .map_err(cache)?;
        }
        tx.commit().map_err(cache)?;
        Ok(imported)
    }
}

#[cfg(test)]
mod tests;
