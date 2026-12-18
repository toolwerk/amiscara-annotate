//! Recognizing documents (data concept, section 4): which document a file is, documents
//! that moved, copies, missing documents and two ids for one file.
//!
//! The search goes in the order of the data concept: embedded id, path with a fitting
//! hash, hash at another path, PDF id, text fingerprint, and last the path alone (a new
//! version). A hit by embedded id or hash is
//! sure: at the path of the document it is known, with the document gone from all its
//! paths it moved, with the document still in place it is a copy. A hit by PDF id or
//! fingerprint has an unknown hash: it is a new version, or a copy if the document still
//! lies at its path. Of several documents found by PDF id or fingerprint, the one at the
//! path of the file counts if exactly one lies there (#164). A hit by embedded id counts as
//! known also when the file is a known version with only embedded annotations appended
//! ([`DocumentFacts::content_base`], #48). Every answer names the id that counts
//! ([`LibraryStore::canonical`]).

use std::collections::{BTreeMap, HashSet};

use annotate_model::{Anchor, Document, ObjectId, ObjectType, Op};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::LibraryStore;
use crate::documents::{
    DocumentFacts, MissingDocument, Recognition, is_local, is_pdf, normalize_path,
};
use crate::files::FileEntry;
use crate::log::{Change, StoreError};
use crate::state::{DocumentRow, LocalState};

/// Matching documents by the root of their group ([`LocalState::root`]), each with its
/// matching rows.
type Groups<'a> = BTreeMap<ObjectId, Vec<&'a DocumentRow>>;

fn groups<'a>(state: &LocalState, rows: &'a [DocumentRow]) -> Result<Groups<'a>, StoreError> {
    let mut groups: Groups<'a> = BTreeMap::new();
    for row in rows {
        groups.entry(state.root(row.id)?).or_default().push(row);
    }
    Ok(groups)
}

/// The ids that count of several groups, ordered and each once.
fn candidates(state: &LocalState, found: Groups<'_>) -> Result<Recognition, StoreError> {
    let mut candidates = Vec::new();
    for root in found.into_keys() {
        candidates.push(state.canonical(root)?);
    }
    candidates.sort();
    candidates.dedup();
    Ok(Recognition::Ambiguous { candidates })
}

fn new_id() -> ObjectId {
    ObjectId::from_uuid(Uuid::now_v7())
}

fn object(value: Value) -> Result<Map<String, Value>, StoreError> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(StoreError::Cache(
            "fields of an object are no JSON object".into(),
        )),
    }
}

const fn patch(id: ObjectId, data: Map<String, Value>) -> Change {
    Change {
        op: Op::Patch,
        t: ObjectType::Document,
        id,
        doc: None,
        base: None,
        data: Some(data),
    }
}

/// The paths of a listing in normalization form C.
fn listed(listing: &[FileEntry]) -> HashSet<String> {
    listing
        .iter()
        .map(|entry| normalize_path(&entry.path))
        .collect()
}

impl LibraryStore {
    /// Which document the file of `facts` is (data concept, section 4). `listing` is the
    /// current listing of the library: it tells whether a document still lies at its path.
    ///
    /// A document that moved gets its new path in the log ([`Recognition::Moved`]); nothing
    /// else is written.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`]; for a move also the errors of [`Self::write`].
    pub fn recognize(
        &self,
        facts: &DocumentFacts,
        listing: &[FileEntry],
    ) -> Result<Recognition, StoreError> {
        self.recognize_with(facts, listing, true)
    }

    /// Which document a file outside every library is (data concept, sections 4 and 10;
    /// #164): its path is only its name, and there is no listing, so a file never is a copy,
    /// and a renamed one moved. The name alone recognizes no file: two unrelated files of
    /// the same name (`scan.pdf` in Downloads) would take the markups of each other; for the
    /// same reason the name does not decide among several documents either. Nor does the
    /// PDF id alone, which sheets from one template share: it counts only together with a
    /// fitting fingerprint on exactly one document; else the fingerprint alone decides as
    /// without a PDF id (one document: its new version, several: ambiguous), and without a
    /// hit there the file is unknown.
    ///
    /// # Errors
    ///
    /// As [`Self::recognize`].
    pub fn recognize_single(&self, facts: &DocumentFacts) -> Result<Recognition, StoreError> {
        self.recognize_with(facts, &[], false)
    }

    /// [`Self::recognize`]; `by_path`: a file of a library. The path counts, as the last rule
    /// and among several documents found by PDF id or fingerprint, and the PDF id of exactly
    /// one document decides on its own. Without it (a single file) neither the path nor the
    /// PDF id alone decides: the PDF id only with a fitting fingerprint on exactly one
    /// document, else the fingerprint alone, else the file is unknown.
    fn recognize_with(
        &self,
        facts: &DocumentFacts,
        listing: &[FileEntry],
        by_path: bool,
    ) -> Result<Recognition, StoreError> {
        let mut state = self.lock()?;
        let here = normalize_path(&facts.path);
        let present = listed(listing);

        let by_hash = state.documents_with_hash(&facts.sha256)?;
        // A file the app embedded into, with nothing but its annotations appended since a
        // known version (#48), counts as that version: no new version, nothing anchored
        // again, also while the companion data of the embedding device are on their way.
        let knows = |row: &DocumentRow| {
            row.knows(&facts.sha256)
                || facts
                    .content_base
                    .as_deref()
                    .is_some_and(|base| row.knows(base))
        };
        if let Some(embedded) = facts.embedded {
            let root = state.root(embedded)?;
            let mut rows = Vec::new();
            for id in state.group(root)? {
                rows.extend(state.document(id)?);
            }
            if !rows.is_empty() {
                let known = rows.iter().any(knows);
                if rows.iter().any(|row| row.path_nfc == here) {
                    return self.sure_hit(&mut state, facts, &here, &present, &rows, known);
                }
                // A document of its own at this path (a copy taken over, or a second
                // registration of the embedded id) is this file, also changed, even with the
                // embedded document gone: else the copy would take its path and join it. Not
                // if only the embedded document knows the hash: then its file replaced the
                // other one at this path.
                // Not for a single file: its name decides nothing (#164).
                let at_here = if by_path {
                    state.documents_at(&here)?
                } else {
                    Vec::new()
                };
                let here_knows = at_here.iter().any(knows);
                if !at_here.is_empty() && (here_knows || !known) {
                    let known = here_knows;
                    return self.sure_hit(&mut state, facts, &here, &present, &at_here, known);
                }
                // The embedded document gone from all its paths moved here.
                if !rows.iter().any(|row| present.contains(&row.path_nfc)) {
                    return self.sure_hit(&mut state, facts, &here, &present, &rows, known);
                }
                // It still lies elsewhere: one of its own with this hash, gone from its
                // paths, moved here (a copy taken over and renamed). Else this file is a copy.
                let own_moved = groups(&state, &by_hash)?
                    .values()
                    .any(|members| members.iter().all(|row| !present.contains(&row.path_nfc)));
                if !own_moved {
                    return self.sure_hit(&mut state, facts, &here, &present, &rows, known);
                }
            }
        }
        let rows = by_hash;
        if !rows.is_empty() {
            return self.sure_hit(&mut state, facts, &here, &present, &rows, true);
        }
        if let Some(pdfid) = &facts.pdfid {
            let rows = state.documents_with_pdfid(pdfid)?;
            let found = groups(&state, &rows)?;
            let fitting: Vec<DocumentRow> = rows
                .iter()
                .filter(|row| facts.fingerprint.is_some() && row.fingerprint == facts.fingerprint)
                .cloned()
                .collect();
            let decided = groups(&state, &fitting)?;
            if by_path {
                if found.len() == 1 {
                    return weak_hit(&state, &found, &here, &present);
                }
                if found.len() > 1 {
                    // A template: the PDF id alone does not count, the fingerprint may decide.
                    if decided.len() == 1 {
                        return weak_hit(&state, &decided, &here, &present);
                    }
                    if let Some(placed) = at_path(&found, &here) {
                        return weak_hit(&state, &placed, &here, &present);
                    }
                    return candidates(&state, found);
                }
            } else if decided.len() == 1 {
                // For a single file the PDF id alone decides nothing, as the name does not
                // (#164): sheets from one template would share their markups or have to
                // choose among each other. Only one document with the PDF id and a fitting
                // fingerprint decides; else the fingerprint alone may still find one below,
                // and without one the file is unknown.
                return weak_hit(&state, &decided, &here, &present);
            }
        }
        if let Some(fingerprint) = &facts.fingerprint {
            let rows = state.documents_with_fingerprint(fingerprint)?;
            let found = groups(&state, &rows)?;
            if found.len() == 1 {
                return weak_hit(&state, &found, &here, &present);
            }
            if let Some(placed) = at_path(&found, &here).filter(|_| by_path) {
                return weak_hit(&state, &placed, &here, &present);
            }
            if found.len() > 1 {
                return candidates(&state, found);
            }
        }
        if !by_path {
            return Ok(Recognition::Unknown);
        }
        // Nothing but the path: another program rewrote the file beyond recognition (a scan
        // with a new `/ID`, no text). It is a new version of the document there, so it gets
        // no second id at the same path; anchoring again in the core (#37) shows what still
        // fits.
        let at_here = state.documents_at(&here)?;
        let found = groups(&state, &at_here)?;
        if found.len() == 1 {
            return weak_hit(&state, &found, &here, &present);
        }
        if found.len() > 1 {
            return candidates(&state, found);
        }
        Ok(Recognition::Unknown)
    }

    /// A hit by embedded id or hash. `known`: the hash is a known version.
    fn sure_hit(
        &self,
        state: &mut LocalState,
        facts: &DocumentFacts,
        here: &str,
        present: &HashSet<String>,
        rows: &[DocumentRow],
        known: bool,
    ) -> Result<Recognition, StoreError> {
        let found = groups(state, rows)?;
        for (root, members) in &found {
            if members.iter().any(|row| row.path_nfc == here) {
                let doc = state.canonical(*root)?;
                return Ok(if known {
                    Recognition::Known { doc }
                } else {
                    Recognition::NewVersion { doc }
                });
            }
        }
        // A document gone from all its paths moved here; one still in place has a copy.
        let moved = found
            .iter()
            .find(|(_, members)| members.iter().all(|row| !present.contains(&row.path_nfc)));
        let Some((root, members)) = moved else {
            let root = found
                .keys()
                .next()
                .copied()
                .ok_or_else(|| StoreError::Cache("a hit without a document".into()))?;
            return Ok(Recognition::Copy {
                original: state.canonical(root)?,
            });
        };
        let doc = state.canonical(*root)?;
        let from = match state.document(doc)? {
            Some(row) => row.path,
            None => members[0].path.clone(),
        };
        // Every live document of the group gets the new path, so no old path of the group
        // stays behind to be taken for this file later. A library open read-only (#158)
        // keeps the old paths: the move is found again on every opening.
        let ids = if self.newer_format().is_some() {
            Vec::new()
        } else {
            state.group(*root)?
        };
        for id in ids {
            let Some(row) = state.document(id)? else {
                continue;
            };
            let mut data = Map::new();
            if row.path_nfc != here {
                data.insert("path".into(), Value::from(facts.path.clone()));
            }
            if known && row.sha256 != facts.sha256 {
                data.insert("sha256".into(), Value::from(facts.sha256.clone()));
                data.insert("size".into(), Value::from(facts.size));
            }
            if data.is_empty() {
                continue;
            }
            let written = self.write_locked(state, patch(row.id, data))?;
            if let Some(err) = written.cache_error {
                return Err(err);
            }
        }
        Ok(Recognition::Moved {
            doc,
            from,
            new_version: !known,
        })
    }

    /// Takes up the file of `facts` as a new document and returns its id: the embedded id
    /// if no object of the library has it yet, else a new UUIDv7. Its known versions start
    /// with its hash. Call it for a file [`Self::recognize`] did not know, once it gets
    /// its first companion data (data concept, section 4).
    ///
    /// # Errors
    ///
    /// As [`Self::write`]; [`StoreError::Line`] if the facts break the format (path not
    /// relative to the library, hash or PDF id not in lower-case hex digits).
    pub fn register(&self, facts: &DocumentFacts) -> Result<ObjectId, StoreError> {
        let mut state = self.lock()?;
        let id = match facts.embedded {
            Some(embedded) if state.object(&ObjectType::Document, embedded)?.is_none() => embedded,
            _ => new_id(),
        };
        self.put_document(&mut state, id, facts)?;
        Ok(id)
    }

    fn put_document(
        &self,
        state: &mut LocalState,
        id: ObjectId,
        facts: &DocumentFacts,
    ) -> Result<(), StoreError> {
        let document = Document {
            path: facts.path.clone(),
            sha256: facts.sha256.clone(),
            size: facts.size,
            pages: facts.pages,
            pdfid: facts.pdfid.clone(),
            fingerprint: facts.fingerprint.clone(),
            versions: vec![facts.sha256.clone()],
            alias: None,
            extra: Map::new(),
        };
        let data = serde_json::to_value(&document)
            .map_err(|err| StoreError::Cache(err.to_string()))
            .and_then(object)?;
        self.write_locked(
            state,
            Change {
                op: Op::Put,
                t: ObjectType::Document,
                id,
                doc: None,
                base: None,
                data: Some(data),
            },
        )?;
        Ok(())
    }

    /// Takes a copy ([`Recognition::Copy`]) over as a document of its own: a new id, a copy
    /// of every annotation of `original` (and its group) that is not in the trash, with a
    /// new id, and of their anchors in the same file version. Returns the new document id.
    ///
    /// # Errors
    ///
    /// As [`Self::write`]. Stopping halfway leaves the document with the annotations
    /// copied so far.
    pub fn adopt_copy(
        &self,
        original: ObjectId,
        facts: &DocumentFacts,
    ) -> Result<ObjectId, StoreError> {
        let mut state = self.lock()?;
        let annotations = state.annotations(original)?;
        let anchors = state.anchors(original)?;
        let id = new_id();
        self.put_document(&mut state, id, facts)?;
        let mut copied: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        for annotation in annotations {
            let Some(mut fields) = annotation.fields() else {
                continue;
            };
            let copy = new_id();
            fields.insert("id".into(), Value::from(copy.to_string()));
            if let Some(target) = fields.get_mut("target").and_then(Value::as_object_mut) {
                target.insert("source".into(), Value::from(id.to_string()));
            }
            self.write_locked(
                &mut state,
                Change {
                    op: Op::Put,
                    t: ObjectType::Annotation,
                    id: copy,
                    doc: Some(id),
                    base: None,
                    data: Some(fields),
                },
            )?;
            copied.insert(annotation.id(), copy);
        }
        for anchor in anchors {
            let Some(mut fields) = anchor.fields() else {
                continue;
            };
            let same_version = fields.get("sha256").and_then(Value::as_str) == Some(&facts.sha256);
            let parent = fields
                .get("annotation")
                .and_then(Value::as_str)
                .and_then(|text| text.parse::<ObjectId>().ok())
                .and_then(|parent| copied.get(&parent).copied());
            let Some(parent) = parent.filter(|_| same_version) else {
                continue;
            };
            fields.insert("annotation".into(), Value::from(parent.to_string()));
            self.write_locked(
                &mut state,
                Change {
                    op: Op::Put,
                    t: ObjectType::Anchor,
                    id: Anchor::id_for(parent, &facts.sha256),
                    doc: Some(id),
                    base: None,
                    data: Some(fields),
                },
            )?;
        }
        Ok(id)
    }

    /// Whether the document `doc` (and its group) still lies at another path than `path`
    /// in `listing`, as recognizing tells a copy from a new version: a file at `path` that
    /// is chosen as this document is then a copy of it (#164).
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn lies_elsewhere(
        &self,
        doc: ObjectId,
        path: &str,
        listing: &[FileEntry],
    ) -> Result<bool, StoreError> {
        let state = self.lock()?;
        let mut rows = Vec::new();
        for id in state.group(state.root(doc)?)? {
            rows.extend(state.document(id)?);
        }
        let members: Vec<&DocumentRow> = rows.iter().collect();
        Ok(lies_elsewhere(
            &members,
            &normalize_path(path),
            &listed(listing),
        ))
    }

    /// The document id that counts for `doc` (see [`LocalState::canonical`]).
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn canonical(&self, doc: ObjectId) -> Result<ObjectId, StoreError> {
        self.lock()?.canonical(doc)
    }

    /// See [`LocalState::document`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn document(&self, doc: ObjectId) -> Result<Option<DocumentRow>, StoreError> {
        self.lock()?.document(doc)
    }

    /// See [`LocalState::documents`].
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn documents(&self) -> Result<Vec<DocumentRow>, StoreError> {
        self.lock()?.documents()
    }

    /// Documents whose file lies at none of their paths in `listing`, by the id that
    /// counts, each with the files that may be it ([`MissingDocument::candidates`]). An
    /// evicted file at the path counts as present. The core recognizes the candidates;
    /// what stays missing keeps its companion data.
    ///
    /// # Errors
    ///
    /// [`StoreError::Cache`].
    pub fn missing(&self, listing: &[FileEntry]) -> Result<Vec<MissingDocument>, StoreError> {
        let state = self.lock()?;
        let rows = state.documents()?;
        let present = listed(listing);
        let named: HashSet<&str> = rows.iter().map(|row| row.path_nfc.as_str()).collect();
        let mut missing = Vec::new();
        for (root, members) in groups(&state, &rows)? {
            if members.iter().any(|row| present.contains(&row.path_nfc)) {
                continue;
            }
            let doc = state.canonical(root)?;
            let main = members
                .iter()
                .find(|row| row.id == doc)
                .unwrap_or(&members[0]);
            let mut candidates: Vec<String> = listing
                .iter()
                .filter(|entry| {
                    is_pdf(entry)
                        && is_local(entry)
                        && entry.size == main.size
                        && !named.contains(normalize_path(&entry.path).as_str())
                })
                .map(|entry| entry.path.clone())
                .collect();
            candidates.sort();
            missing.push(MissingDocument {
                doc,
                path: main.path.clone(),
                candidates,
            });
        }
        Ok(missing)
    }

    /// Points live documents with the same hash at the same path to the smallest id among
    /// them (`alias`): two devices took up the same new file offline (data concept,
    /// section 4). Joins the groups by their ids that count, the larger to the smaller, so
    /// every device writes the same change. Returns the number of changes and the error
    /// that stopped it, if any.
    pub(super) fn join_documents(&self) -> (usize, Option<StoreError>) {
        let mut joined = 0;
        loop {
            match self.join_one() {
                Ok(true) => joined += 1,
                Ok(false) => return (joined, None),
                Err(err) => return (joined, Some(err)),
            }
        }
    }

    /// Joins one pair of groups; `false` if none is left.
    fn join_one(&self) -> Result<bool, StoreError> {
        let mut state = self.lock()?;
        for ids in state.same_files()? {
            let mut roots: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
            for id in &ids {
                roots.entry(state.root(*id)?).or_insert(*id);
            }
            let mut sorted = roots.into_iter();
            let (Some((smallest, _)), Some((larger, member))) = (sorted.next(), sorted.next_back())
            else {
                continue;
            };
            // The change goes to the larger group's id that counts if it is live, else to
            // its member here, which points to it and is larger still.
            let target = if state.document(larger)?.is_some() {
                larger
            } else {
                member
            };
            let mut data = Map::new();
            data.insert("alias".into(), Value::from(smallest.to_string()));
            let written = self.write_locked(&mut state, patch(target, data))?;
            if let Some(err) = written.cache_error {
                return Err(err);
            }
            if state.root(target)? != smallest {
                return Err(StoreError::Cache(format!(
                    "document {target} does not point to {smallest}"
                )));
            }
            return Ok(true);
        }
        Ok(false)
    }
}

/// Of several groups, the one with a member at `here`, if exactly one has one: then the
/// place decides, as the path alone does at the end (#164).
fn at_path<'a>(found: &Groups<'a>, here: &str) -> Option<Groups<'a>> {
    if found.len() < 2 {
        return None;
    }
    let mut placed = found
        .iter()
        .filter(|(_, members)| members.iter().any(|row| row.path_nfc == here));
    let (root, members) = placed.next()?;
    if placed.next().is_some() {
        return None;
    }
    Some(BTreeMap::from([(*root, members.clone())]))
}

/// Whether `members` of a group whose file is found at `here` by PDF id or fingerprint
/// still lie at another path: then the file is a copy of it, else a new version. One rule
/// for recognizing (the members that matched) and for the choice among candidates (every
/// live member, [`LibraryStore::lies_elsewhere`], #164). Moving and choosing write the
/// path and PDF id to every member, so both usually see the same; two devices moving one
/// group at once can leave its members at different paths until the next move.
fn lies_elsewhere(members: &[&DocumentRow], here: &str, present: &HashSet<String>) -> bool {
    !members.iter().any(|row| row.path_nfc == here)
        && members.iter().any(|row| present.contains(&row.path_nfc))
}

/// A hit by PDF id or fingerprint, with exactly one group: a new version, or a copy if the
/// document still lies at a path that is not this one.
fn weak_hit(
    state: &LocalState,
    found: &Groups<'_>,
    here: &str,
    present: &HashSet<String>,
) -> Result<Recognition, StoreError> {
    let Some((root, members)) = found.iter().next() else {
        return Ok(Recognition::Unknown);
    };
    let doc = state.canonical(*root)?;
    Ok(if lies_elsewhere(members, here, present) {
        Recognition::Copy { original: doc }
    } else {
        Recognition::NewVersion { doc }
    })
}

#[cfg(test)]
mod tests;
