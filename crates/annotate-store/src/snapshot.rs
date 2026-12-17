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
use annotate_model::{
    Anchor, Annotation, DeviceId, Document, LibrarySettings, ObjectState, ObjectType, ReadPos,
    is_sha256,
};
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

/// Largest window a compacted state may ask the decoder for. The writer uses 128 KiB; a
/// larger one would only let a hostile file claim memory at once.
const MAX_WINDOW: u64 = 8 * 1024 * 1024;

/// Bytes a compacted state may unpack to: a fixed part plus a multiple of its compressed
/// size, so a small file cannot unpack to gigabytes while the store holds its lock.
const UNPACK_BASE: u64 = 64 * 1024 * 1024;
const UNPACK_RATIO: u64 = 200;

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
    visit: impl FnMut(Item) -> Result<(), SnapshotError>,
) -> Result<Header, SnapshotError> {
    read_limited(bytes, unpack_limit(bytes.len()), check, visit)
}

/// The most bytes a file of `len` packed bytes may unpack to.
pub(crate) fn unpack_limit(len: usize) -> u64 {
    UNPACK_BASE.saturating_add((len as u64).saturating_mul(UNPACK_RATIO))
}

/// The unpacked lines of a zstd file, at most `limit` bytes, for [`next_line`].
pub(crate) type Unpacked<'a> =
    BufReader<std::io::Take<StreamingDecoder<&'a [u8], ruzstd::decoding::FrameDecoder>>>;

/// Opens the zstd file `bytes` for [`next_line`] with a window of at most [`MAX_WINDOW`],
/// unpacking to at most `limit` bytes.
pub(crate) fn unpacked(bytes: &[u8], limit: u64) -> Result<Unpacked<'_>, SnapshotError> {
    let decoder = StreamingDecoder::new_with_max_window_size(bytes, MAX_WINDOW)
        .map_err(|err| unusable(format!("zstd: {err}")))?;
    Ok(BufReader::new(decoder.take(limit)))
}

/// The header of a compacted state or a backup, without reading further; `None` if the
/// file does not start with a readable header.
pub(crate) fn header_of(bytes: &[u8]) -> Option<Header> {
    let mut found = None;
    let _ = read_snapshot(
        bytes,
        |header| {
            found = Some(header.clone());
            // Stop here: only the header is wanted.
            Err(unusable("header read"))
        },
        |_| Ok(()),
    );
    found
}

/// Reads a backup (#39), which has the form of a compacted state: every object with its
/// state checked as for taking over a compacted state, handed to `visit` in the order of
/// the file and not kept (#255), so a large file costs no more memory than its longest
/// line. The header must have this format version and [`crate::STATE_SCHEMA`]; library,
/// device and positions do not count, the lines that wait in quarantine are passed over.
///
/// `visit` sees the objects before the end line is checked: a caller that acts on them
/// reads the file once with a `visit` that does nothing first.
///
/// # Errors
///
/// [`SnapshotError::Unusable`] as for [`read_snapshot`], or for another format version or
/// schema; the error of `visit`.
pub(crate) fn read_backup(
    bytes: &[u8],
    mut visit: impl FnMut(SnapshotObject) -> Result<(), SnapshotError>,
) -> Result<Header, SnapshotError> {
    read_snapshot(
        bytes,
        |header| {
            if header.v != SNAPSHOT_FORMAT {
                return Err(unusable(format!("format version {}", header.v)));
            }
            if header.schema != crate::state::STATE_SCHEMA {
                return Err(unusable(format!("schema {}", header.schema)));
            }
            Ok(())
        },
        |item| match item {
            Item::Object(object) => visit(*object),
            Item::Deferred(_) => Ok(()),
        },
    )
}

/// [`read_snapshot`] with `limit` as the most bytes the file may unpack to.
fn read_limited(
    bytes: &[u8],
    limit: u64,
    check: impl FnOnce(&Header) -> Result<(), SnapshotError>,
    mut visit: impl FnMut(Item) -> Result<(), SnapshotError>,
) -> Result<Header, SnapshotError> {
    let mut reader = unpacked(bytes, limit)?;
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
    if object.parent.is_some() && object.t != ObjectType::Anchor.as_str() {
        return Err(unusable(format!("{} {} with parent", object.t, object.id)));
    }
    match &object.state {
        Some(state) => {
            if state.object_type().as_str() != object.t || state.id().to_string() != object.id {
                return Err(unusable(format!(
                    "state of another object at {} {}",
                    object.t, object.id
                )));
            }
            check_state(state, object.parent.as_deref())
                .map_err(|err| unusable(format!("{} {}: {err}", object.t, object.id)))?;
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

/// Checks the fields of a state by the rules of the lines that set them (data concept,
/// sections 14 and 16): a log line passes these rules before it is applied, a compacted
/// state comes from another device and is checked here. An annotation or a document with
/// a `put` must be valid as a whole, with the id and document of its `put`, the fields of
/// one without a `put` as a `patch`; every version of a note as a `body`; an anchor with
/// a `put` has the anchor id of its annotation and file version, and that annotation as
/// `parent`; the known versions of a document are SHA-256; the settings of the library
/// as a `patch`; a reading position names its document and, with a `put`, is valid as a
/// whole (#40). A state that breaks a rule makes the whole file unusable.
fn check_state(state: &ObjectState, parent: Option<&str>) -> Result<(), String> {
    let Some(fields) = state.fields() else {
        // Deleted for good: only the tombstone is left.
        return Ok(());
    };
    match state.object_type() {
        ObjectType::Annotation => {
            let doc = state.doc().ok_or("annotation without doc")?;
            if state.put_time().is_some() {
                let annotation = state.annotation().ok_or("invalid annotation")?;
                if annotation.id != state.id() || annotation.target.source != doc {
                    return Err("id or document differ from the fields".into());
                }
            } else {
                Annotation::validate_patch(&fields, doc).map_err(|err| err.to_string())?;
            }
            // Every version of the note, not only the valid one, as a line would set it.
            for (_, body) in state.note_versions() {
                if let Some(body) = body {
                    let note = serde_json::Map::from_iter([("body".to_owned(), body)]);
                    Annotation::validate_patch(&note, doc).map_err(|err| err.to_string())?;
                }
            }
        }
        ObjectType::Anchor => {
            // The id and the annotation of an anchor come from its `put`: the anchor id of
            // annotation and file version, and the annotation as its `parent`. Its other
            // fields a `patch` may change without a check, as in a log.
            if state.put_time().is_some() {
                let text = |key: &str| fields.get(key).and_then(serde_json::Value::as_str);
                let annotation = text("annotation")
                    .and_then(|text| text.parse().ok())
                    .ok_or("anchor without annotation")?;
                let sha256 = text("sha256").ok_or("anchor without sha256")?;
                if Anchor::id_for(annotation, sha256) != state.id()
                    || parent != Some(annotation.to_string().as_str())
                {
                    return Err("id or annotation differ from the fields".into());
                }
            }
        }
        ObjectType::Document => {
            if state.put_time().is_some() {
                let document: Document = serde_json::from_value(serde_json::Value::Object(fields))
                    .map_err(|err| err.to_string())?;
                document
                    .validate(state.id())
                    .map_err(|err| err.to_string())?;
            } else {
                Document::validate_patch(&fields, state.id()).map_err(|err| err.to_string())?;
            }
            if !state.tags().iter().all(|version| is_sha256(version)) {
                return Err("version of a document is no SHA-256".into());
            }
        }
        ObjectType::Library => {
            LibrarySettings::validate_patch(&fields).map_err(|err| err.to_string())?;
        }
        ObjectType::Readpos => {
            state.doc().ok_or("reading position without doc")?;
            if state.put_time().is_some() {
                ReadPos::of(state).ok_or("invalid reading position")?;
            } else {
                ReadPos::validate_patch(&fields).map_err(|err| err.to_string())?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The next line without its line end, in `buf` with it; `None` at the end of the file.
pub(crate) fn next_line<'a, R: Read>(
    reader: &mut BufReader<std::io::Take<R>>,
    buf: &'a mut Vec<u8>,
) -> Result<Option<&'a [u8]>, SnapshotError> {
    buf.clear();
    let read = reader
        .by_ref()
        .take(MAX_STATE_LINE + 1)
        .read_until(b'\n', buf)
        .map_err(|err| unusable(format!("zstd: {err}")))?;
    if read == 0 {
        if reader.get_ref().limit() == 0 {
            return Err(unusable("unpacks to too many bytes"));
        }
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
