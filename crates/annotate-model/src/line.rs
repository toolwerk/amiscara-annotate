//! Log line: one change in `log/<device>/<yyyy-mm>.jsonl` (data concept, 6.2).
//!
//! The checksum is always the last field. It is CRC-32 (as in ZIP) over the text of the
//! line exactly as it stands in the file, only without `,"crc":"…"`, written as eight hex
//! digits in lower case. A line is therefore checked against its own text, never against
//! a line written again, so lines of newer versions with unknown fields stay valid.

use std::fmt;

use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::anchor::Anchor;
use crate::annotation::{Annotation, text_enum};
use crate::document::{Document, is_sha256};
use crate::hlc::Hlc;
use crate::id::ObjectId;
use crate::library::LibrarySettings;
use crate::readpos::ReadPos;
use crate::serde_util::WholeNumber;
use crate::{FORMAT_VERSION, MAX_LINE_BYTES};

text_enum! {
    /// Operation of a line.
    Op {
        /// Create an object or set it as a whole.
        Put => "put",
        /// Set single fields.
        Patch => "patch",
        /// Move to the trash.
        Del => "del",
        /// Take back from the trash.
        Restore => "restore",
        /// Delete for good.
        Purge => "purge",
        /// Add an element to a set.
        Add => "add",
        /// Remove an element from a set.
        Remove => "remove",
    }
}

text_enum! {
    /// Type of the object a line changes.
    ObjectType {
        /// Settings of the library.
        Library => "library",
        /// Display name of a device.
        Device => "device",
        /// Document id and versions.
        Document => "document",
        /// Annotation.
        Annotation => "annotation",
        /// Anchor of an annotation in one file version.
        Anchor => "anchor",
        /// Reading position.
        Readpos => "readpos",
        /// Excerpt.
        Excerpt => "excerpt",
        /// Study project.
        Project => "project",
        /// Element on the canvas.
        Node => "node",
        /// Connection on the canvas.
        Edge => "edge",
        /// Flash card.
        Card => "card",
        /// Review of a flash card.
        Review => "review",
        /// Suggestion of AI or an agent.
        Suggestion => "suggestion",
        /// Embedding request.
        Embed => "embed",
    }
}

/// Field names a line defines itself; `extra` never holds them.
const KNOWN_FIELDS: [&str; 10] = [
    "v", "seq", "op", "t", "id", "doc", "hlc", "base", "data", "crc",
];

/// One change.
#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    /// Format version, [`FORMAT_VERSION`] for lines of this version.
    pub v: u32,
    /// Running number of the device, from 1 to `2^53 - 1`.
    pub seq: u64,
    /// Operation.
    pub op: Op,
    /// Type of the object.
    pub t: ObjectType,
    /// Id of the object.
    pub id: ObjectId,
    /// Id of the document, required for annotations, anchors and reading positions.
    pub doc: Option<ObjectId>,
    /// Time of the change.
    pub hlc: Hlc,
    /// Versions of the note text this change replaces, by the time of their lines
    /// (data concept, 6.3). Only on lines that set `body`; `None` when missing.
    pub base: Option<Vec<Hlc>>,
    /// Content: the object for `put`, the fields for `patch`, the element for `add` and
    /// `remove` (`value`, for `remove` also `adds`); none for `del`, `restore` and `purge`.
    pub data: Option<Map<String, Value>>,
    /// Fields of a newer version, written back after `data` in the same order.
    pub extra: Map<String, Value>,
}

/// Why a line cannot be read or is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineError {
    /// The line is longer than [`MAX_LINE_BYTES`].
    TooLong(usize),
    /// The line does not end with `,"crc":"<8 hex digits>"}`; maybe still in transfer.
    MissingCrc,
    /// The checksum does not match; maybe still in transfer.
    CrcMismatch {
        /// Checksum in the line.
        stated: u32,
        /// Checksum of the text.
        computed: u32,
    },
    /// The text is not a JSON object.
    Json(String),
    /// The line is from a newer format version; the store puts it into quarantine. A
    /// library opens read-only only through the version in `library.json` (#158).
    NewerVersion(u64),
    /// The line breaks a rule of the format.
    Invalid(String),
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong(len) => write!(
                f,
                "log line has {len} bytes, at most {MAX_LINE_BYTES} allowed"
            ),
            Self::MissingCrc => f.write_str("log line does not end with a checksum"),
            Self::CrcMismatch { stated, computed } => write!(
                f,
                "log line checksum {stated:08x} does not match {computed:08x}"
            ),
            Self::Json(detail) => write!(f, "log line is not a JSON object: {detail}"),
            Self::NewerVersion(v) => write!(f, "log line from newer format version {v}"),
            Self::Invalid(detail) => write!(f, "invalid log line: {detail}"),
        }
    }
}

impl std::error::Error for LineError {}

fn invalid(text: impl Into<String>) -> LineError {
    LineError::Invalid(text.into())
}

const CRC_HEAD: &str = ",\"crc\":\"";
/// `,"crc":"` + 8 hex digits + `"}`.
const CRC_TAIL_LEN: usize = CRC_HEAD.len() + 8 + 2;

/// Writes the fields of a line in their fixed order, without the checksum.
struct Fields<'a>(&'a LogLine);

impl Serialize for Fields<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let line = self.0;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("v", &line.v)?;
        map.serialize_entry("seq", &line.seq)?;
        map.serialize_entry("op", &line.op)?;
        map.serialize_entry("t", &line.t)?;
        map.serialize_entry("id", &line.id)?;
        if let Some(doc) = &line.doc {
            map.serialize_entry("doc", doc)?;
        }
        map.serialize_entry("hlc", &line.hlc)?;
        if let Some(base) = &line.base {
            map.serialize_entry("base", base)?;
        }
        if let Some(data) = &line.data {
            map.serialize_entry("data", data)?;
        }
        for (key, value) in &line.extra {
            if !KNOWN_FIELDS.contains(&key.as_str()) {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

impl LogLine {
    /// The line as written to the file: compact JSON in the order `v, seq, op, t, id,
    /// doc, hlc, base, data`, then `extra`, then `crc`; without line end. Keys of `extra` that
    /// the line defines itself are left out.
    #[must_use]
    pub fn encode(&self) -> String {
        // Serializing maps with string keys and JSON values cannot fail.
        let body = serde_json::to_string(&Fields(self)).unwrap_or_default();
        let crc = crc32fast::hash(body.as_bytes());
        let open = body.strip_suffix('}').unwrap_or(&body);
        format!("{open}{CRC_HEAD}{crc:08x}\"}}")
    }

    /// Reads one line without its line end and checks length, checksum, version and the
    /// form of the fields. The content of `data` is checked by [`LogLine::validate`].
    ///
    /// # Errors
    ///
    /// In this order: a line break inside ([`LineError::Invalid`]), [`LineError::TooLong`],
    /// [`LineError::MissingCrc`], [`LineError::CrcMismatch`], [`LineError::Json`], `v`
    /// missing or 0 ([`LineError::Invalid`]), [`LineError::NewerVersion`], other fields
    /// ([`LineError::Invalid`]).
    pub fn decode(text: &str) -> Result<Self, LineError> {
        if text.contains('\n') {
            return Err(invalid("line break inside the line"));
        }
        if text.len() > MAX_LINE_BYTES {
            return Err(LineError::TooLong(text.len()));
        }
        let split = text
            .len()
            .checked_sub(CRC_TAIL_LEN)
            .ok_or(LineError::MissingCrc)?;
        let (open, tail) = (
            text.get(..split).ok_or(LineError::MissingCrc)?,
            text.get(split..).ok_or(LineError::MissingCrc)?,
        );
        let hex = tail
            .strip_prefix(CRC_HEAD)
            .and_then(|rest| rest.strip_suffix("\"}"))
            .filter(|hex| {
                hex.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or(LineError::MissingCrc)?;
        let stated = u32::from_str_radix(hex, 16).map_err(|_| LineError::MissingCrc)?;
        let body = format!("{open}}}");
        let computed = crc32fast::hash(body.as_bytes());
        if stated != computed {
            return Err(LineError::CrcMismatch { stated, computed });
        }
        let mut fields: Map<String, Value> =
            serde_json::from_str(&body).map_err(|err| LineError::Json(err.to_string()))?;
        if fields.contains_key("crc") {
            return Err(invalid("crc twice"));
        }

        let v = fields
            .shift_remove("v")
            .and_then(|value| WholeNumber::deserialize(&value).ok())
            .map(|WholeNumber(v)| v)
            .filter(|&v| v > 0)
            .ok_or_else(|| invalid("v missing or not a whole number from 1"))?;
        if v > u64::from(FORMAT_VERSION) {
            return Err(LineError::NewerVersion(v));
        }
        let v = u32::try_from(v).map_err(|_| invalid("v too large"))?;

        let WholeNumber(seq) = take(&mut fields, "seq")?;
        if seq < 1 {
            return Err(invalid("seq below 1"));
        }
        let op = Op::parse(&take::<String>(&mut fields, "op")?);
        let t = ObjectType::parse(&take::<String>(&mut fields, "t")?);
        let id: ObjectId = take(&mut fields, "id")?;
        let doc: Option<ObjectId> = match fields.shift_remove("doc") {
            None => None,
            Some(value) => Some(from_value("doc", value)?),
        };
        let hlc: Hlc = take(&mut fields, "hlc")?;
        let base: Option<Vec<Hlc>> = match fields.shift_remove("base") {
            None => None,
            Some(value) => Some(from_value("base", value)?),
        };
        let data = match fields.shift_remove("data") {
            None => None,
            Some(Value::Object(map)) => Some(map),
            Some(_) => return Err(invalid("data is not an object")),
        };
        Ok(Self {
            v,
            seq,
            op,
            t,
            id,
            doc,
            hlc,
            base,
            data,
            extra: fields,
        })
    }

    /// Checks the content against the rules of operation and type. Unknown operations
    /// and types pass, so lines of a newer version are kept.
    ///
    /// # Errors
    ///
    /// [`LineError::Invalid`] with the first rule that is broken.
    pub fn validate(&self) -> Result<(), LineError> {
        if matches!(self.op, Op::Other(_)) || matches!(self.t, ObjectType::Other(_)) {
            return Ok(());
        }
        let doc = if matches!(
            self.t,
            ObjectType::Annotation | ObjectType::Anchor | ObjectType::Readpos
        ) {
            Some(
                self.doc
                    .ok_or_else(|| invalid(format!("{} without doc", self.t.as_str())))?,
            )
        } else {
            None
        };
        match self.op {
            Op::Del | Op::Restore | Op::Purge => {
                if self.data.is_some() {
                    return Err(invalid(format!("{} with data", self.op.as_str())));
                }
                return Ok(());
            }
            Op::Put | Op::Patch | Op::Add | Op::Remove | Op::Other(_) => {}
        }
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| invalid(format!("{} without data", self.op.as_str())))?;
        match (&self.op, &self.t, doc) {
            (Op::Put, ObjectType::Annotation, Some(doc)) => {
                let annotation: Annotation = from_value("data", Value::Object(data.clone()))?;
                annotation
                    .validate()
                    .map_err(|err| invalid(err.to_string()))?;
                if annotation.id != self.id {
                    return Err(invalid("data.id differs from id"));
                }
                if annotation.target.source != doc {
                    return Err(invalid("data.target.source differs from doc"));
                }
            }
            (Op::Put, ObjectType::Anchor, Some(_)) => {
                let anchor: Anchor = from_value("data", Value::Object(data.clone()))?;
                anchor.validate().map_err(|err| invalid(err.to_string()))?;
                if anchor.object_id() != self.id {
                    return Err(invalid("id is not the anchor id of annotation and sha256"));
                }
            }
            (Op::Patch, ObjectType::Annotation, Some(doc)) => {
                Annotation::validate_patch(data, doc).map_err(|err| invalid(err.to_string()))?;
            }
            (Op::Add | Op::Remove, ObjectType::Annotation, Some(_)) => {
                set_element(&self.op, data).map_err(invalid)?;
            }
            (Op::Put, ObjectType::Document, _) => {
                let document: Document = from_value("data", Value::Object(data.clone()))?;
                document
                    .validate(self.id)
                    .map_err(|err| invalid(err.to_string()))?;
            }
            (Op::Patch, ObjectType::Document, _) => {
                Document::validate_patch(data, self.id).map_err(|err| invalid(err.to_string()))?;
            }
            (Op::Put, ObjectType::Library, _) => {
                let settings: LibrarySettings = from_value("data", Value::Object(data.clone()))?;
                settings
                    .validate()
                    .map_err(|err| invalid(err.to_string()))?;
            }
            (Op::Patch, ObjectType::Library, _) => {
                LibrarySettings::validate_patch(data).map_err(|err| invalid(err.to_string()))?;
            }
            (Op::Put, ObjectType::Readpos, _) => {
                let position: ReadPos = from_value("data", Value::Object(data.clone()))?;
                position
                    .validate()
                    .map_err(|err| invalid(err.to_string()))?;
            }
            (Op::Patch, ObjectType::Readpos, _) => {
                ReadPos::validate_patch(data).map_err(|err| invalid(err.to_string()))?;
            }
            (Op::Add | Op::Remove, ObjectType::Readpos, _) => {
                return Err(invalid(format!(
                    "{} on a reading position, which has no set",
                    self.op.as_str()
                )));
            }
            (Op::Add | Op::Remove, ObjectType::Document, _) => {
                let element = set_element(&self.op, data).map_err(invalid)?;
                if !is_sha256(&element.value) {
                    return Err(invalid(format!(
                        "{} of a document version {:?} that is no SHA-256",
                        self.op.as_str(),
                        element.value
                    )));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Element of an `add` or `remove` line on the tags of an annotation or the versions of a
/// document (data concept, 6.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetElement {
    /// The tag, or the SHA-256 of a document version.
    pub(crate) value: String,
    /// For `remove`: the additions of this tag the device has seen, by the time of the
    /// line that added it (`add`, or `put` or `patch` with `aa:tags`); their elements are
    /// removed, an addition the device did not see stays.
    pub(crate) adds: Vec<Hlc>,
}

/// Reads `data` of an `add` or `remove` line: `value` as a text that is not empty, for
/// `remove` also `adds` as a list of times (may be empty). Other fields pass.
pub(crate) fn set_element(op: &Op, data: &Map<String, Value>) -> Result<SetElement, String> {
    let value = match data.get("value") {
        Some(Value::String(text)) if !text.is_empty() => text.clone(),
        _ => return Err(format!("{} without data.value as a text", op.as_str())),
    };
    let adds = if *op == Op::Remove {
        let list = data
            .get("adds")
            .ok_or_else(|| "remove without data.adds".to_owned())?;
        Vec::<Hlc>::deserialize(list).map_err(|err| format!("data.adds: {err}"))?
    } else {
        Vec::new()
    };
    Ok(SetElement { value, adds })
}

fn from_value<T: serde::de::DeserializeOwned>(key: &str, value: Value) -> Result<T, LineError> {
    serde_json::from_value(value).map_err(|err| invalid(format!("{key}: {err}")))
}

fn take<T: serde::de::DeserializeOwned>(
    fields: &mut Map<String, Value>,
    key: &str,
) -> Result<T, LineError> {
    let value = fields
        .shift_remove(key)
        .ok_or_else(|| invalid(format!("{key} missing")))?;
    from_value(key, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICE: &str = "01937b00-0000-7000-8000-00000000000a";

    fn line() -> LogLine {
        LogLine {
            v: 1,
            seq: 7,
            op: Op::Del,
            t: ObjectType::Annotation,
            id: "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f"
                .parse()
                .expect("id"),
            doc: Some(
                "urn:uuid:01937c1d-0000-7000-8000-000000000001"
                    .parse()
                    .expect("doc"),
            ),
            hlc: Hlc {
                millis: 1_763_647_542_118,
                counter: 0,
                device: DEVICE.parse().expect("device"),
            },
            base: None,
            data: None,
            extra: Map::new(),
        }
    }

    #[test]
    fn encode_puts_the_checksum_last_over_the_rest() {
        let text = line().encode();
        let (open, tail) = text.split_at(text.len() - CRC_TAIL_LEN);
        assert!(tail.starts_with(",\"crc\":\""));
        let crc = crc32fast::hash(format!("{open}}}").as_bytes());
        assert!(tail.contains(&format!("{crc:08x}")));
        assert_eq!(LogLine::decode(&text).expect("decode"), line());
    }

    #[test]
    fn known_keys_in_extra_are_not_written() {
        let mut changed = line();
        changed.extra.insert("crc".into(), Value::from("00000000"));
        changed.extra.insert("seq".into(), Value::from(1));
        changed.extra.insert("aa:new".into(), Value::from(true));
        let back = LogLine::decode(&changed.encode()).expect("decode");
        assert_eq!(back.seq, 7);
        assert_eq!(back.extra.len(), 1);
        assert_eq!(back.extra.get("aa:new"), Some(&Value::from(true)));
    }
}
