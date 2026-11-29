//! Merging the changes of all devices into the state of one object (data concept, 6.3).
//!
//! [`ObjectState`] holds what the lines of one object (type and id) leave behind, so
//! that every device comes to the same state, whatever order the lines arrive in, with
//! gaps and with lines read twice:
//!
//! - Every field is a register with the time (HLC) of the line that set it; the later
//!   time wins (last writer wins per field). Same time, other value: the larger compact
//!   JSON text wins, a removed field counts as smaller than any value. `null` in a
//!   `patch` removes the field.
//! - A `put` sets the object as a whole: fields with an earlier time than the latest
//!   `put` count as removed.
//! - `aa:tags` of an annotation is a set of elements, each with the time of the line
//!   that added it (OR-Set): the `add` line, or the `put` or `patch` that set the tags
//!   as a whole. `add` adds one, `remove` removes the elements of a tag the device has
//!   seen (`data.adds`), so the same tag set at the same time on another
//!   device stays. `aa:tags` in a `put` or `patch` sets the set as a whole: elements
//!   with an earlier time drop out.
//! - The known versions of a document (`versions`) are a set in the same way, with the
//!   SHA-256 of a version as element.
//! - `alias` of a document keeps the smallest document id any line named, whatever its
//!   time: a later `put`, a `patch` with `null` or a larger id do not change it, so every
//!   device ends with the same id that counts (data concept, section 4).
//! - `del` and `restore` are one register: the later time decides. A `patch` after
//!   `del` changes the fields in the trash.
//! - `purge` leaves a lasting tombstone with the earliest `purge` time; the contents
//!   are emptied and every other line of the object is ignored from then on.
//! - Every line that sets `body` of an annotation is a version of the note. Replaced
//!   are the versions named in `base` of a later line and earlier versions of the same
//!   device. The other versions not replaced are offered as "Andere Fassung" until the
//!   user drops them, with a `patch` that names them in `base`. Every change of the note
//!   names at least [`ObjectState::base`]: the valid version and the hidden ones with the
//!   same text, which would come back as other versions after the change otherwise.
//!
//! Merging two states ([`ObjectState::join`]) is commutative, associative and
//! idempotent, and applying a line ([`ObjectState::apply`]) is the same as joining the
//! state of that one line (`tests/merge_properties.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::annotation::Annotation;
use crate::document::{ALIAS, VERSIONS};
use crate::hlc::Hlc;
use crate::id::{DeviceId, ObjectId};
use crate::line::{LogLine, ObjectType, Op, set_element};

/// Field of the tags of an annotation.
const TAGS: &str = "aa:tags";
/// Field of the note text of an annotation.
const BODY: &str = "body";

/// Why a line or a state cannot be merged; the state stays unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeError {
    /// The line or the other state belongs to another object.
    WrongObject {
        /// Type of the line or of the other state.
        t: ObjectType,
        /// Id of the line or of the other state.
        id: ObjectId,
    },
    /// The line lacks content the merge needs (`data`, tags, the element of `add` or
    /// `remove`).
    Invalid(String),
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongObject { t, id } => {
                write!(f, "{} {id} belongs to another object", t.as_str())
            }
            Self::Invalid(detail) => write!(f, "cannot merge line: {detail}"),
        }
    }
}

impl std::error::Error for MergeError {}

fn invalid(text: impl Into<String>) -> MergeError {
    MergeError::Invalid(text.into())
}

/// Status of an object after merging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectStatus {
    /// Created by a `put` and not in the trash.
    Live,
    /// Only `patch`, `add` or `remove` so far; the `put` is still to come.
    Incomplete,
    /// In the trash since the `del` at this time.
    Deleted {
        /// Time of the `del` that decides.
        since: Hlc,
    },
    /// Deleted for good; only the tombstone is left.
    Purged {
        /// Earliest time of a `purge`.
        at: Hlc,
    },
}

/// One field: value and time of the line that set it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Register {
    hlc: Hlc,
    /// `None`: removed.
    value: Option<Value>,
}

impl Register {
    /// Whether this register wins against `other`: later time, on the same time the
    /// larger compact JSON text, where a removed field is smaller than any value.
    fn wins_over(&self, other: &Self) -> bool {
        match self.hlc.cmp(&other.hlc) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => text(self.value.as_ref()) > text(other.value.as_ref()),
        }
    }
}

/// Compact JSON text of a value, `None` for a removed one.
fn text(value: Option<&Value>) -> Option<String> {
    // Writing a JSON value as text cannot fail.
    value.map(|value| serde_json::to_string(value).unwrap_or_default())
}

/// `null` counts as removed.
fn present(value: Option<&Value>) -> Option<Value> {
    value.filter(|value| !value.is_null()).cloned()
}

/// Tags of an annotation as OR-Set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Tags {
    /// Tag and time of the line that added it.
    elements: BTreeSet<(String, Hlc)>,
    /// Removed elements, kept so that an `add` arriving later stays removed.
    removed: BTreeSet<(String, Hlc)>,
    /// Time of the latest line that set the tags as a whole.
    whole: Option<Hlc>,
}

impl Tags {
    fn set_whole(&mut self, hlc: Hlc, tags: Vec<String>) {
        self.whole = self.whole.max(Some(hlc));
        self.elements.extend(tags.into_iter().map(|tag| (tag, hlc)));
    }

    fn join(&mut self, other: &Self) {
        self.elements.extend(other.elements.iter().cloned());
        self.removed.extend(other.removed.iter().cloned());
        self.whole = self.whole.max(other.whole);
    }

    fn normalize(&mut self) {
        if let Some(whole) = self.whole {
            self.elements.retain(|(_, hlc)| *hlc >= whole);
            self.removed.retain(|(_, hlc)| *hlc >= whole);
        }
        let removed = &self.removed;
        self.elements.retain(|element| !removed.contains(element));
    }

    /// The tags, ordered by the time they were first added.
    fn list(&self) -> Vec<String> {
        let mut first: BTreeMap<&str, Hlc> = BTreeMap::new();
        for (tag, hlc) in &self.elements {
            first
                .entry(tag.as_str())
                .and_modify(|at| *at = (*at).min(*hlc))
                .or_insert(*hlc);
        }
        let mut list: Vec<(Hlc, &str)> = first.into_iter().map(|(tag, hlc)| (hlc, tag)).collect();
        list.sort_unstable();
        list.into_iter().map(|(_, tag)| tag.to_owned()).collect()
    }
}

/// `del` or `restore` that decides about the trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Trash {
    hlc: Hlc,
    deleted: bool,
}

/// Writes a map with keys that are no text (times) as a list of pairs.
mod pairs {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S, K, V>(map: &BTreeMap<K, V>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        K: Serialize,
        V: Serialize,
    {
        serializer.collect_seq(map.iter())
    }

    pub(super) fn deserialize<'de, D, K, V>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
    where
        D: Deserializer<'de>,
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
    {
        Ok(Vec::<(K, V)>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

/// The merged state of one object, from all lines of all devices applied so far.
///
/// Equal sets of lines give equal states (`==`), whatever the order. Serializable, so
/// that the local state (#24) can keep it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectState {
    t: ObjectType,
    id: ObjectId,
    /// Document; the smallest id if lines differ.
    doc: Option<ObjectId>,
    /// For a document: the smallest id `alias` ever named.
    alias: Option<ObjectId>,
    /// Time of the latest `put`.
    put: Option<Hlc>,
    /// Fields except the set ([`Self::set_key`]) and `alias` of a document.
    fields: BTreeMap<String, Register>,
    /// Tags of an annotation, versions of a document.
    tags: Tags,
    /// Latest `del` or `restore`.
    trash: Option<Trash>,
    /// Versions of the note of an annotation that are not replaced, by time.
    #[serde(with = "pairs")]
    versions: BTreeMap<Hlc, Option<Value>>,
    /// Times of the versions named in `base`.
    replaced: BTreeSet<Hlc>,
    /// Time of the latest version of each device, also when that version is replaced,
    /// so that an earlier one of the device arriving later counts as replaced.
    #[serde(with = "pairs")]
    latest: BTreeMap<DeviceId, Hlc>,
    /// Earliest `purge`.
    purged: Option<Hlc>,
}

impl ObjectState {
    /// The state of an object no line has reached yet.
    #[must_use]
    pub const fn new(t: ObjectType, id: ObjectId) -> Self {
        Self {
            t,
            id,
            doc: None,
            alias: None,
            put: None,
            fields: BTreeMap::new(),
            tags: Tags {
                elements: BTreeSet::new(),
                removed: BTreeSet::new(),
                whole: None,
            },
            trash: None,
            versions: BTreeMap::new(),
            replaced: BTreeSet::new(),
            latest: BTreeMap::new(),
            purged: None,
        }
    }

    /// Type of the object.
    #[must_use]
    pub const fn object_type(&self) -> &ObjectType {
        &self.t
    }

    /// Id of the object.
    #[must_use]
    pub const fn id(&self) -> ObjectId {
        self.id
    }

    /// Document of the object, if a line named one; `None` after `purge`.
    #[must_use]
    pub const fn doc(&self) -> Option<ObjectId> {
        self.doc
    }

    /// Applies one line. Lines of an unknown operation or type, and `add` and `remove`
    /// on other types than annotations and documents, are not applied (`Ok(false)`) and stay in the
    /// log.
    ///
    /// Returns whether the state changed.
    ///
    /// # Errors
    ///
    /// [`MergeError::WrongObject`] if the line belongs to another object,
    /// [`MergeError::Invalid`] if it lacks content the merge needs. The state stays
    /// unchanged.
    pub fn apply(&mut self, line: &LogLine) -> Result<bool, MergeError> {
        self.check(&line.t, line.id)?;
        if !self.merges(&line.op) {
            return Ok(false);
        }
        // After `purge` only an earlier `purge` still changes the tombstone; every other
        // line is ignored, whatever its content.
        if self.purged.is_some() && line.op != Op::Purge {
            return Ok(false);
        }
        let mut next = self.clone();
        next.absorb(line)?;
        next.normalize();
        Ok(self.replace_with(next))
    }

    /// Merges another state of the same object into this one.
    ///
    /// Returns whether this state changed.
    ///
    /// # Errors
    ///
    /// [`MergeError::WrongObject`] if the other state belongs to another object. The
    /// state stays unchanged.
    pub fn join(&mut self, other: &Self) -> Result<bool, MergeError> {
        self.check(&other.t, other.id)?;
        let mut next = self.clone();
        next.doc = min_some(next.doc, other.doc);
        next.alias = min_some(next.alias, other.alias);
        next.put = next.put.max(other.put);
        for (key, register) in &other.fields {
            next.merge_field(key, register.clone());
        }
        next.tags.join(&other.tags);
        next.trash = next.trash.max(other.trash);
        for (hlc, value) in &other.versions {
            next.merge_version(*hlc, value.clone());
        }
        next.replaced.extend(other.replaced.iter().copied());
        for hlc in other.latest.values() {
            next.note_latest(*hlc);
        }
        next.purged = min_some(next.purged, other.purged);
        next.normalize();
        Ok(self.replace_with(next))
    }

    /// Status: `purge` before `del` before a missing `put`.
    #[must_use]
    pub fn status(&self) -> ObjectStatus {
        if let Some(at) = self.purged {
            ObjectStatus::Purged { at }
        } else if let Some(Trash { hlc, deleted: true }) = self.trash {
            ObjectStatus::Deleted { since: hlc }
        } else if self.put.is_none() {
            ObjectStatus::Incomplete
        } else {
            ObjectStatus::Live
        }
    }

    /// The fields that are set, ordered by name; for an annotation with `aa:tags` and for a
    /// document with `versions` as a list ordered by the time each element was first
    /// added, missing for none; for a document with `alias` if a line named one. Also for
    /// an object in the trash. `None` after `purge`.
    #[must_use]
    pub fn fields(&self) -> Option<Map<String, Value>> {
        if self.purged.is_some() {
            return None;
        }
        let mut sorted: BTreeMap<&str, Value> = self
            .fields
            .iter()
            .filter_map(|(key, register)| {
                register
                    .value
                    .as_ref()
                    .map(|value| (key.as_str(), value.clone()))
            })
            .collect();
        let tags = self.tags();
        if let Some(key) = self.set_key()
            && !tags.is_empty()
        {
            sorted.insert(key, Value::from(tags));
        }
        if let Some(alias) = self.alias {
            sorted.insert(ALIAS, Value::from(alias.to_string()));
        }
        Some(
            sorted
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    /// Time of the line that set or removed the field `key` last; `None` for a field no
    /// line named (also the set and `alias`) and after `purge`. Tells which device changed
    /// a field last.
    #[must_use]
    pub fn field_time(&self, key: &str) -> Option<Hlc> {
        if self.purged.is_some() {
            return None;
        }
        self.fields.get(key).map(|register| register.hlc)
    }

    /// Tags of an annotation or known versions of a document, ordered by the time each
    /// was first added.
    #[must_use]
    pub fn tags(&self) -> Vec<String> {
        self.tags.list()
    }

    /// The live additions of `tag` (of an annotation; for a document of the version
    /// `tag`): the times of the lines that added it and are not removed, earliest first,
    /// empty without one. A `remove` names them in `adds` (data concept, 6.3).
    #[must_use]
    pub fn tag_adds(&self, tag: &str) -> Vec<Hlc> {
        self.tags
            .elements
            .iter()
            .filter(|(value, _)| value == tag)
            .map(|(_, hlc)| *hlc)
            .collect()
    }

    /// Time of the latest `put`; `None` if no `put` has reached the object, so its fields
    /// come from `patch` lines alone.
    #[must_use]
    pub const fn put_time(&self) -> Option<Hlc> {
        self.put
    }

    /// For a document: the smallest id `alias` named, whatever its time; `None` if no line
    /// named one or after `purge`.
    #[must_use]
    pub const fn alias(&self) -> Option<ObjectId> {
        self.alias
    }

    /// The annotation from the fields; `None` if the object is no annotation, has no
    /// `put` yet, is purged or its fields are no valid annotation.
    #[must_use]
    pub fn annotation(&self) -> Option<Annotation> {
        if self.t != ObjectType::Annotation || self.put.is_none() {
            return None;
        }
        let annotation: Annotation = serde_json::from_value(Value::Object(self.fields()?)).ok()?;
        annotation.validate().ok()?;
        Some(annotation)
    }

    /// Other versions of the note ("Andere Fassung"): versions not replaced besides the
    /// valid one, with another value (`None`: no note), latest first.
    #[must_use]
    pub fn other_versions(&self) -> Vec<(Hlc, Option<Value>)> {
        self.note_versions()
            .into_iter()
            .filter(|(hlc, value)| !self.is_valid_version(*hlc, value.as_ref()))
            .collect()
    }

    /// All versions of the note not replaced, the valid one included, latest first.
    #[must_use]
    pub fn note_versions(&self) -> Vec<(Hlc, Option<Value>)> {
        self.versions
            .iter()
            .rev()
            .map(|(hlc, value)| (*hlc, value.clone()))
            .collect()
    }

    /// What a change of the note names in `base`: the valid version and the versions with
    /// the same text, which are not offered as other versions, latest first. To drop
    /// other versions, the change names them as well.
    #[must_use]
    pub fn base(&self) -> Vec<Hlc> {
        self.versions
            .iter()
            .rev()
            .filter(|(hlc, value)| self.is_valid_version(**hlc, value.as_ref()))
            .map(|(hlc, _)| *hlc)
            .collect()
    }

    /// The latest time this state holds per device, over every time it keeps (`put`,
    /// fields, tags and their removals, trash, note versions, replaced versions, the
    /// latest version per device and `purge`). A device that takes the state over
    /// without its lines lets its clock run past these times, so its next change wins
    /// against them (#38, compacted state).
    #[must_use]
    pub fn latest_times(&self) -> BTreeMap<DeviceId, Hlc> {
        let mut latest: BTreeMap<DeviceId, Hlc> = BTreeMap::new();
        let times = self
            .put
            .iter()
            .chain(self.fields.values().map(|register| &register.hlc))
            .chain(self.tags.elements.iter().map(|(_, hlc)| hlc))
            .chain(self.tags.removed.iter().map(|(_, hlc)| hlc))
            .chain(self.tags.whole.iter())
            .chain(self.trash.iter().map(|trash| &trash.hlc))
            .chain(self.versions.keys())
            .chain(self.replaced.iter())
            .chain(self.latest.values())
            .chain(self.purged.iter());
        for hlc in times {
            latest
                .entry(hlc.device)
                .and_modify(|at| *at = (*at).max(*hlc))
                .or_insert(*hlc);
        }
        latest
    }

    /// Whether a version is the valid one or has its text.
    fn is_valid_version(&self, hlc: Hlc, value: Option<&Value>) -> bool {
        let current = self.fields.get(BODY);
        current.map(|register| register.hlc) == Some(hlc)
            || current.and_then(|register| register.value.as_ref()) == value
    }

    fn check(&self, t: &ObjectType, id: ObjectId) -> Result<(), MergeError> {
        if *t == self.t && id == self.id {
            Ok(())
        } else {
            Err(MergeError::WrongObject { t: t.clone(), id })
        }
    }

    /// Whether lines with this operation change this object.
    fn merges(&self, op: &Op) -> bool {
        match (op, &self.t) {
            (Op::Other(_), _) | (_, ObjectType::Other(_)) => false,
            (Op::Add | Op::Remove, t) => {
                matches!(t, ObjectType::Annotation | ObjectType::Document)
            }
            _ => true,
        }
    }

    fn is_annotation(&self) -> bool {
        self.t == ObjectType::Annotation
    }

    /// Field that is a set (OR-Set): `aa:tags` of an annotation, `versions` of a document.
    fn set_key(&self) -> Option<&'static str> {
        match self.t {
            ObjectType::Annotation => Some(TAGS),
            ObjectType::Document => Some(VERSIONS),
            _ => None,
        }
    }

    /// Takes over the effect of a line, without normalizing.
    fn absorb(&mut self, line: &LogLine) -> Result<(), MergeError> {
        let hlc = line.hlc;
        if let Some(doc) = line.doc {
            self.doc = min_some(self.doc, Some(doc));
        }
        match &line.op {
            Op::Put | Op::Patch => {
                let data = line
                    .data
                    .as_ref()
                    .ok_or_else(|| invalid(format!("{} without data", line.op.as_str())))?;
                let is_put = line.op == Op::Put;
                if is_put {
                    self.put = self.put.max(Some(hlc));
                }
                let set = self.set_key();
                let document = self.t == ObjectType::Document;
                for (key, value) in data {
                    if set == Some(key.as_str()) {
                        continue;
                    }
                    if document && key == ALIAS {
                        self.alias = min_some(self.alias, alias_of(self.id, value)?);
                        continue;
                    }
                    self.merge_field(
                        key,
                        Register {
                            hlc,
                            value: present(Some(value)),
                        },
                    );
                }
                if let Some(key) = set
                    && (is_put || data.contains_key(key))
                {
                    self.tags.set_whole(hlc, tag_list(key, data.get(key))?);
                }
                if self.is_annotation()
                    && let Some(body) = data.get(BODY)
                {
                    self.merge_version(hlc, present(Some(body)));
                    self.replaced.extend(line.base.iter().flatten().copied());
                }
            }
            Op::Del | Op::Restore => {
                let mark = Trash {
                    hlc,
                    deleted: line.op == Op::Del,
                };
                self.trash = self.trash.max(Some(mark));
            }
            Op::Purge => self.purged = min_some(self.purged, Some(hlc)),
            Op::Add | Op::Remove => {
                let data = line
                    .data
                    .as_ref()
                    .ok_or_else(|| invalid(format!("{} without data", line.op.as_str())))?;
                let element = set_element(&line.op, data).map_err(invalid)?;
                if line.op == Op::Add {
                    self.tags.elements.insert((element.value, hlc));
                } else {
                    for add in element.adds {
                        self.tags.removed.insert((element.value.clone(), add));
                    }
                }
            }
            Op::Other(_) => {}
        }
        Ok(())
    }

    fn merge_field(&mut self, key: &str, register: Register) {
        match self.fields.get(key) {
            Some(current) if !register.wins_over(current) => {}
            _ => {
                self.fields.insert(key.to_owned(), register);
            }
        }
    }

    /// A version per time; the same time twice keeps the larger JSON text.
    fn merge_version(&mut self, hlc: Hlc, value: Option<Value>) {
        self.note_latest(hlc);
        match self.versions.get(&hlc) {
            Some(current) if text(current.as_ref()) >= text(value.as_ref()) => {}
            _ => {
                self.versions.insert(hlc, value);
            }
        }
    }

    fn note_latest(&mut self, hlc: Hlc) {
        self.latest
            .entry(hlc.device)
            .and_modify(|at| *at = (*at).max(hlc))
            .or_insert(hlc);
    }

    /// Removes what can no longer count, so that equal sets of lines give equal states:
    /// everything after `purge`; registers, versions and their names below the latest
    /// `put`; replaced versions; tags below the latest whole setting and removed ones.
    fn normalize(&mut self) {
        if let Some(at) = self.purged {
            *self = Self {
                purged: Some(at),
                ..Self::new(self.t.clone(), self.id)
            };
            return;
        }
        if let Some(put) = self.put {
            self.fields.retain(|_, register| register.hlc >= put);
            self.versions.retain(|hlc, _| *hlc >= put);
            self.replaced.retain(|hlc| *hlc >= put);
            self.latest.retain(|_, hlc| *hlc >= put);
        }
        self.tags.normalize();
        let (replaced, latest) = (&self.replaced, &self.latest);
        self.versions
            .retain(|hlc, _| !replaced.contains(hlc) && latest.get(&hlc.device) == Some(hlc));
    }

    fn replace_with(&mut self, next: Self) -> bool {
        let changed = next != *self;
        *self = next;
        changed
    }
}

/// The smaller of two values, where `None` is no value.
fn min_some<T: Ord>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// The set field `key` (`aa:tags`, `versions`) of a `put` or `patch`: missing or `null` is
/// no element, otherwise a list of texts that are not empty.
fn tag_list(key: &str, value: Option<&Value>) -> Result<Vec<String>, MergeError> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(tag) if !tag.is_empty() => Ok(tag.clone()),
                _ => Err(invalid(format!("{key} holds an empty element or no text"))),
            })
            .collect(),
        Some(_) => Err(invalid(format!("{key} is no list"))),
    }
}

/// `alias` of a document `id`: `null` names none, otherwise a smaller document id.
fn alias_of(id: ObjectId, value: &Value) -> Result<Option<ObjectId>, MergeError> {
    if value.is_null() {
        return Ok(None);
    }
    let alias = value
        .as_str()
        .and_then(|text| text.parse::<ObjectId>().ok())
        .ok_or_else(|| invalid("alias is no document id"))?;
    if alias < id {
        Ok(Some(alias))
    } else {
        Err(invalid("alias is not smaller than the document id"))
    }
}
