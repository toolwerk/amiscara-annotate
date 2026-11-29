//! The compacted state of a library: one file per device in `state/`, so that a new
//! device starts from it and reads only the lines after it (data concept, section 7,
//! `docs/store.md`, "Verdichteter Stand", #38).
//!
//! The file is JSON Lines compressed with zstd, `state/<device>.jsonl.zst`:
//!
//! - a header with the format version, the library, the device that wrote it, the version
//!   of the local state ([`crate::STATE_SCHEMA`]), the time it was written and the position
//!   read in every log,
//! - one line per object with its merged state ([`ObjectState`]), sorted by type and id,
//! - one line per line that waits for its time or for a newer version of the app,
//! - an end line with the number of lines between header and end and the SHA-256 of every
//!   byte before it.
//!
//! Every line is compact JSON with its fields in this order, so the reader tells the kind
//! of a line by its start. A file that breaks any rule is not usable as a whole: the
//! device reads the logs instead, which always gives the same state.

use std::io::{BufRead, BufReader, Read};

use annotate_model::document::hex;
use annotate_model::{DeviceId, ObjectState, ObjectType};
use ruzstd::decoding::StreamingDecoder;
use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::log::StoreError;

/// Folder of the compacted states inside a library, one file per device.
pub const STATE_FOLDER: &str = "Amiscara Annotate/state/";

/// Format version of the compacted state, `v` in its header.
pub const SNAPSHOT_FORMAT: u64 = 1;

/// End of the name of a compacted state.
const SUFFIX: &str = ".jsonl.zst";

/// Longest line of a compacted state, in bytes without the line end. A longer line makes
/// the file unusable, so a broken or hostile file cannot fill the memory.
pub(crate) const MAX_STATE_LINE: u64 = 16 * 1024 * 1024;

const OBJECT_START: &str = "{\"t\":";
const DEFERRED_START: &str = "{\"deferred\":";
const END_START: &str = "{\"end\":";

/// Path of the compacted state of `device`, relative to the root of the library.
#[must_use]
pub fn state_path(device: DeviceId) -> String {
    format!("{STATE_FOLDER}{device}{SUFFIX}")
}

/// The device of a compacted state `state/<device>.jsonl.zst`, with the id written as the
/// store writes it; `None` for any other name (conflict copies, temporary files).
pub(crate) fn state_file(path: &str) -> Option<DeviceId> {
    let stem = path.strip_prefix(STATE_FOLDER)?.strip_suffix(SUFFIX)?;
    let id: DeviceId = stem.parse().ok()?;
    (id.to_string() == stem).then_some(id)
}

/// Why a compacted state is not taken over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    /// The file breaks a rule of the format, belongs to another library or version, or
    /// is not complete. Nothing is taken over; the logs are read instead.
    Unusable(String),
    /// The local state failed while taking the file over.
    Store(StoreError),
}

impl From<StoreError> for SnapshotError {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

fn unusable(detail: impl std::fmt::Display) -> SnapshotError {
    SnapshotError::Unusable(detail.to_string())
}

/// The header, the first line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Header {
    pub(crate) v: u64,
    /// Id of the library as in `library.json`.
    pub(crate) library: String,
    pub(crate) device: DeviceId,
    /// [`crate::STATE_SCHEMA`] of the device that wrote it.
    pub(crate) schema: i64,
    /// Wall clock of the writer, milliseconds.
    pub(crate) written: u64,
    pub(crate) logs: Vec<SnapshotLog>,
}

/// The position read in one log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SnapshotLog {
    pub(crate) path: String,
    pub(crate) offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) seq_end: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) first_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) latest: Option<u64>,
}

/// A line that waits in quarantine for its time (`future`) or for a newer version of the
/// app (`newer`), with its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Deferred {
    pub(crate) deferred: String,
    pub(crate) path: String,
    pub(crate) offset: u64,
    pub(crate) since: u64,
    pub(crate) line: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct End {
    end: u64,
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct ObjectLine {
    t: String,
    id: String,
    #[serde(default)]
    parent: Option<String>,
    state: Option<ObjectState>,
}

/// One object of a compacted state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SnapshotObject {
    pub(crate) t: String,
    pub(crate) id: String,
    /// The annotation of an anchor.
    pub(crate) parent: Option<String>,
    /// `None` only for an anchor deleted for good with its annotation.
    pub(crate) state: Option<ObjectState>,
}

/// A line of a compacted state after the header.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    Object(Box<SnapshotObject>),
    Deferred(Deferred),
}

/// Writes the lines of a compacted state, uncompressed.
pub(crate) struct SnapshotWriter {
    bytes: Vec<u8>,
    lines: u64,
}

impl SnapshotWriter {
    pub(crate) fn new(header: &Header) -> Result<Self, StoreError> {
        let mut writer = Self {
            bytes: Vec::new(),
            lines: 0,
        };
        writer.push(&json(header)?);
        writer.lines = 0;
        Ok(writer)
    }

    fn push(&mut self, line: &str) {
        self.bytes.extend_from_slice(line.as_bytes());
        self.bytes.push(b'\n');
        self.lines += 1;
    }

    /// One object; `state` is the JSON of its [`ObjectState`] as the local state keeps it,
    /// `None` for an anchor deleted for good with its annotation.
    pub(crate) fn object(
        &mut self,
        t: &str,
        id: &str,
        parent: Option<&str>,
        state: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut line = format!("{OBJECT_START}{},\"id\":{}", json(t)?, json(id)?);
        if let Some(parent) = parent {
            line.push_str(",\"parent\":");
            line.push_str(&json(parent)?);
        }
        line.push_str(",\"state\":");
        line.push_str(state.unwrap_or("null"));
        line.push('}');
        self.push(&line);
        Ok(())
    }

    pub(crate) fn deferred(&mut self, deferred: &Deferred) -> Result<(), StoreError> {
        let line = json(deferred)?;
        self.push(&line);
        Ok(())
    }

    /// The whole file, end line included, compressed with zstd.
    pub(crate) fn finish(mut self) -> Result<Vec<u8>, StoreError> {
        let end = End {
            end: self.lines,
            sha256: hex(&Sha256::digest(&self.bytes)),
        };
        let line = json(&end)?;
        self.push(&line);
        Ok(compress_to_vec(
            self.bytes.as_slice(),
            CompressionLevel::Fastest,
        ))
    }
}

fn json(value: &(impl Serialize + ?Sized)) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|err| StoreError::Cache(format!("compacted state: {err}")))
}

/// Reads a compacted state: the header goes to `check` first, then every line to
/// `visit`, in the order of the file. Returns the header once the end line is read and
/// matches; the caller takes over what it was given only then.
///
/// # Errors
///
/// [`SnapshotError::Unusable`] for a file that is no zstd, has a line longer than
/// [`MAX_STATE_LINE`], a line of an unknown kind or that does not parse, an object whose
/// state belongs to another object, no end line, a wrong count or checksum, or anything
/// after the end line; the error of `check` or `visit`.
pub(crate) fn read_snapshot(
    bytes: &[u8],
    check: impl FnOnce(&Header) -> Result<(), SnapshotError>,
    mut visit: impl FnMut(Item) -> Result<(), SnapshotError>,
) -> Result<Header, SnapshotError> {
    let decoder = StreamingDecoder::new(bytes).map_err(|err| unusable(format!("zstd: {err}")))?;
    let mut reader = BufReader::new(decoder);
    let mut hash = Sha256::new();
    let mut buf = Vec::new();
    let header: Header = match next_line(&mut reader, &mut buf)? {
        Some(line) => {
            let header: Header =
                serde_json::from_slice(line).map_err(|err| unusable(format!("header: {err}")))?;
            hash.update(&buf);
            header
        }
        None => return Err(unusable("empty")),
    };
    check(&header)?;
    let mut lines = 0_u64;
    loop {
        let Some(line) = next_line(&mut reader, &mut buf)? else {
            return Err(unusable("no end line"));
        };
        if line.starts_with(END_START.as_bytes()) {
            let end: End =
                serde_json::from_slice(line).map_err(|err| unusable(format!("end: {err}")))?;
            let sha256 = hex(&hash.finalize());
            if end.end != lines || end.sha256 != sha256 {
                return Err(unusable("count or checksum does not match"));
            }
            if next_line(&mut reader, &mut buf)?.is_some() {
                return Err(unusable("lines after the end"));
            }
            return Ok(header);
        }
        let item = if line.starts_with(OBJECT_START.as_bytes()) {
            Item::Object(Box::new(object(line)?))
        } else if line.starts_with(DEFERRED_START.as_bytes()) {
            let deferred: Deferred = serde_json::from_slice(line)
                .map_err(|err| unusable(format!("deferred line: {err}")))?;
            if !matches!(deferred.deferred.as_str(), "future" | "newer") {
                return Err(unusable(format!("deferred as {}", deferred.deferred)));
            }
            Item::Deferred(deferred)
        } else {
            return Err(unusable("line of an unknown kind"));
        };
        hash.update(&buf);
        lines += 1;
        visit(item)?;
    }
}

fn object(line: &[u8]) -> Result<SnapshotObject, SnapshotError> {
    let object: ObjectLine =
        serde_json::from_slice(line).map_err(|err| unusable(format!("object: {err}")))?;
    match &object.state {
        Some(state) => {
            if state.object_type().as_str() != object.t || state.id().to_string() != object.id {
                return Err(unusable(format!(
                    "state of another object at {} {}",
                    object.t, object.id
                )));
            }
        }
        None => {
            if object.t != ObjectType::Anchor.as_str() || object.parent.is_none() {
                return Err(unusable(format!(
                    "{} {} without state",
                    object.t, object.id
                )));
            }
        }
    }
    Ok(SnapshotObject {
        t: object.t,
        id: object.id,
        parent: object.parent,
        state: object.state,
    })
}

/// The next line without its line end, in `buf` with it; `None` at the end of the file.
fn next_line<'a, R: Read>(
    reader: &mut BufReader<R>,
    buf: &'a mut Vec<u8>,
) -> Result<Option<&'a [u8]>, SnapshotError> {
    buf.clear();
    let read = reader
        .by_ref()
        .take(MAX_STATE_LINE + 1)
        .read_until(b'\n', buf)
        .map_err(|err| unusable(format!("zstd: {err}")))?;
    if read == 0 {
        return Ok(None);
    }
    match buf.split_last() {
        Some((b'\n', line)) => Ok(Some(line)),
        _ if read as u64 > MAX_STATE_LINE => Err(unusable("line too long")),
        _ => Err(unusable("last line without line end")),
    }
}

#[cfg(test)]
mod tests;
