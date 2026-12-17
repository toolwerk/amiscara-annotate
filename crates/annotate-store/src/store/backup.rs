//! The daily backup of the merged state and playing it back (#39, data concept, section
//! 10, `docs/store.md`, "Sicherung").
//!
//! The backup protects against the worst real damage: a device deletes the companion
//! folder, and the sync service deletes it on every device. It lies in the data folder of
//! the app ([`crate::backup`]) in the form of the compacted state.
//!
//! Playing it back writes every object the library does not know any more as a new change
//! of this device into its own log, never the file into the library: only the logs are the
//! source, and a state that stood only in compacted states would be gone once a device
//! builds its cache again from the logs. What the library still knows, in the trash or
//! deleted for good as well, stays as it is, so no newer change is overwritten.

use annotate_model::library::COLORS;
use annotate_model::{ObjectId, ObjectState, ObjectStatus, ObjectType, Op};
use serde_json::Value;

use super::LibraryStore;
use crate::backup::{MAX_BACKUP_BYTES, backup_path, is_library_id, prune, write_file};
use crate::clock::date_of;
use crate::library::read_library_id;
use crate::log::{Change, StoreError};
use crate::snapshot::{SnapshotError, header_of, read_backup};
use crate::state::STATE_SCHEMA;

/// Detail of [`StoreError::Backup`] when `library.json` is missing or names another id
/// than at opening (#255): the caller opens the library again and tries once more.
pub const LIBRARY_CHANGED: &str =
    "library.json is missing or changed since opening: open the library again";

/// What playing back a backup did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Restored {
    /// Objects written back into the own log.
    pub written: usize,
    /// Objects of the backup passed over: known to the library (also in the trash or as
    /// a tombstone), deleted for good in the backup, or of a type that is not played back.
    pub skipped: usize,
    /// Logs that were evicted, unreadable or waited at a line in transfer. Then nothing
    /// was written: an object in such a log would count as missing and be overwritten.
    pub waiting: Vec<String>,
    /// The colors of the library in the backup, for the caller to take over if the open
    /// library has only the standard colors; the store does not write them.
    pub colors: Option<Value>,
}

/// Ranks of the objects that are written back, in this order ([`rank`]).
const RANKS: std::ops::RangeInclusive<u8> = 0..=3;

/// Order in which the objects are written back: documents before their annotations, an
/// annotation before its anchors; other types (4) are passed over.
fn rank(t: &ObjectType) -> u8 {
    match t {
        ObjectType::Library => 0,
        ObjectType::Document => 1,
        ObjectType::Annotation => 2,
        ObjectType::Anchor => 3,
        _ => 4,
    }
}

impl LibraryStore {
    /// The id of the library for a backup (#39, #58): `None` without an id, or with `logs`
    /// before a log was read; [`StoreError::Backup`] for an id that is no UUID. The id
    /// comes from `library.json`, which any device can write: only a UUID names a file, so
    /// the backup stays in its folder and is found again. The text of the id stays out of
    /// the error, which the view "Sync" and the error log show (#255).
    pub(super) fn backup_library(&self, logs: bool) -> Result<Option<String>, StoreError> {
        let state = self.lock()?;
        let Some(library) = state.library()? else {
            return Ok(None);
        };
        if logs && !state.has_logs()? {
            return Ok(None);
        }
        if !is_library_id(&library) {
            return Err(StoreError::Backup(
                "the library id in library.json is no UUID: no backup".into(),
            ));
        }
        Ok(Some(library))
    }

    /// Writes the backup of today into the folder of the backups, once a day: if the store
    /// has the folder, the library has an id, the local state has read a log, and the
    /// backup of today is missing or holds another [`STATE_SCHEMA`] (after an update of
    /// the app). `snapshot` are the bytes of the compacted state this pass wrote, which are
    /// the backup as well. Then only the latest backups of the library stay
    /// ([`crate::BACKUP_KEEP`]). Returns whether it wrote.
    pub(super) fn write_backup(&self, snapshot: Option<Vec<u8>>) -> Result<bool, StoreError> {
        let Some(dir) = self.backups.as_deref() else {
            return Ok(false);
        };
        let device = self.log.device()?;
        let now = self.clock.now_ms();
        let today = date_of(now);
        let done = |day: &str| {
            if let Ok(mut known) = self.backup_day.lock() {
                *known = Some(day.to_owned());
            }
        };
        if self
            .backup_day
            .lock()
            .is_ok_and(|known| known.as_deref() == Some(today.as_str()))
        {
            return Ok(false);
        }
        let Some(library) = self.backup_library(true)? else {
            return Ok(false);
        };
        let (writer, path) = {
            let mut state = self.lock()?;
            let path = backup_path(dir, &today, &library);
            let current = std::fs::read(&path)
                .ok()
                .and_then(|bytes| header_of(&bytes))
                .is_some_and(|header| header.schema == STATE_SCHEMA);
            if current {
                // Clean up as well, so a failed clean-up is tried again on the next pass.
                prune(dir, &library).map_err(|err| StoreError::Backup(err.to_string()))?;
                done(&today);
                return Ok(false);
            }
            let writer = match snapshot {
                Some(_) => None,
                None => Some(state.export_snapshot(device, now)?),
            };
            (writer, path)
        };
        // Compressed without the lock, as the compacted state.
        let bytes = match (writer, snapshot) {
            (Some(writer), _) => writer.finish()?,
            (None, Some(bytes)) => bytes,
            (None, None) => return Ok(false),
        };
        write_file(&path, &bytes).map_err(|err| StoreError::Backup(err.to_string()))?;
        // The day counts as done only after the clean-up: a failed one is tried again on
        // the next pass, which then finds the backup current.
        prune(dir, &library).map_err(|err| StoreError::Backup(err.to_string()))?;
        done(&today);
        Ok(true)
    }

    /// Plays the backup `bytes` back into this library (#39): reads the logs first, then
    /// writes every document, annotation and anchor of the backup that the local state
    /// does not know at all as a change of this device, a `put` with its fields (a `patch`
    /// for one that never had a `put`), and a `del` after it for one that lay in the
    /// trash. Objects deleted for good in the backup, reading positions and device names
    /// (each device writes only its own) and other types are passed over. The colors of
    /// the library come back in [`Restored::colors`] for the caller.
    ///
    /// Nothing is written while a log is evicted, unreadable or waits at a line in
    /// transfer ([`Restored::waiting`]). A second call passes over what the first wrote.
    ///
    /// The file is read whole once before anything else, without keeping an object, then
    /// once per kind of object in the order above (#255): a file that unpacks to too many
    /// bytes or breaks a rule is refused before anything is written, and memory holds no
    /// more than one line of it at a time. A file larger than [`MAX_BACKUP_BYTES`] is
    /// refused at once.
    ///
    /// # Errors
    ///
    /// [`StoreError::ReadOnly`] for a library open read-only, [`StoreError::Backup`] for a
    /// file larger than [`MAX_BACKUP_BYTES`] or that unpacks to too many bytes, breaks a
    /// rule of the compacted state or holds another format version or
    /// [`STATE_SCHEMA`], and while `library.json` is missing or names another id than the
    /// local state (the folder was lost or created again since opening: the local state
    /// may still know objects no log holds any more; open the library again), before
    /// anything is written; the errors of reading the logs and of writing, which stop at
    /// the first one (what was written stays).
    pub fn restore_backup(&self, bytes: &[u8]) -> Result<Restored, StoreError> {
        if let Some(newer) = self.newer_format() {
            return Err(StoreError::ReadOnly(newer));
        }
        if bytes.len() as u64 > MAX_BACKUP_BYTES {
            return Err(StoreError::Backup(format!(
                "backup of {} bytes, larger than {MAX_BACKUP_BYTES}",
                bytes.len()
            )));
        }
        let unpack = |err| match err {
            SnapshotError::Unusable(detail) => StoreError::Backup(detail),
            SnapshotError::Store(err) => err,
        };
        // The whole file first, keeping nothing: what is passed over anyway is counted.
        let mut passed = 0;
        let header = read_backup(bytes, |object| {
            if object
                .state
                .as_ref()
                .is_none_or(|state| !RANKS.contains(&rank(state.object_type())))
            {
                passed += 1;
            }
            Ok(())
        })
        .map_err(unpack)?;
        let pass = self.refresh()?;
        // What counts as known comes from the local state: it must belong to the
        // `library.json` that lies there now.
        let on_disk = read_library_id(&*self.files)?;
        if on_disk.is_none() || on_disk != self.lock()?.library()? {
            return Err(StoreError::Backup(LIBRARY_CHANGED.into()));
        }
        let settings: Option<ObjectId> = format!("urn:uuid:{}", header.library).parse().ok();
        let mut restored = Restored::default();
        restored.waiting.extend(pass.evicted);
        restored
            .waiting
            .extend(pass.unreadable.into_iter().map(|(path, _)| path));
        restored.waiting.extend(pass.waiting);
        if !restored.waiting.is_empty() {
            return Ok(restored);
        }
        // Anchors deleted for good with their annotation and types that are not played
        // back.
        restored.skipped = passed;
        for wanted in RANKS {
            read_backup(bytes, |object| {
                let Some(state) = object.state else {
                    return Ok(());
                };
                if rank(state.object_type()) != wanted {
                    return Ok(());
                }
                if *state.object_type() == ObjectType::Library {
                    // Only the settings of the library the backup is of: a library created
                    // twice at once leaves those of the other in the logs (data concept 3).
                    if Some(state.id()) == settings {
                        restored.colors = state
                            .fields()
                            .and_then(|mut fields| fields.shift_remove(COLORS));
                    }
                    return Ok(());
                }
                if self.restore_object(&state).map_err(SnapshotError::Store)? {
                    restored.written += 1;
                } else {
                    restored.skipped += 1;
                }
                Ok(())
            })
            .map_err(unpack)?;
        }
        Ok(restored)
    }

    /// An object the local state knows only from a `patch`, `add` or `remove` (its `put`
    /// was lost with the companion folder, and a device wrote to it after the loss): the
    /// state of the backup and the local state are merged (`ObjectState::join`, so a field
    /// set or removed later and tags added or removed later win as in the logs), and the
    /// fields of the result come back as a `put`, so the object shows again and keeps the
    /// newer change. Every other known object is passed over (`false`), as is one whose
    /// states do not merge or whose fields together break a rule of the format.
    fn complete_object(
        &self,
        state: &ObjectState,
        known: &ObjectState,
    ) -> Result<bool, StoreError> {
        if known.status() != ObjectStatus::Incomplete || state.put_time().is_none() {
            return Ok(false);
        }
        let mut joined = state.clone();
        if joined.join(known).is_err() {
            return Ok(false);
        }
        let Some(fields) = joined.fields() else {
            return Ok(false);
        };
        let t = state.object_type().clone();
        let doc = joined.doc();
        match self.write(Change {
            op: Op::Put,
            t: t.clone(),
            id: state.id(),
            doc,
            base: None,
            data: Some(fields),
        }) {
            Ok(_) => {}
            Err(StoreError::Line(_)) => return Ok(false),
            Err(err) => return Err(err),
        }
        if matches!(joined.status(), ObjectStatus::Deleted { .. }) {
            self.delete(t, state.id(), doc)?;
        }
        Ok(true)
    }

    /// Writes one object of a backup back; `false` if it is passed over.
    fn restore_object(&self, state: &ObjectState) -> Result<bool, StoreError> {
        let t = state.object_type().clone();
        if !matches!(
            t,
            ObjectType::Document | ObjectType::Annotation | ObjectType::Anchor
        ) {
            return Ok(false);
        }
        let Some(fields) = state.fields() else {
            // Deleted for good.
            return Ok(false);
        };
        let id = state.id();
        if let Some(known) = self.object(&t, id)? {
            return self.complete_object(state, &known);
        }
        // An anchor of an annotation deleted for good has no state of its own in the local
        // state, but counts as deleted for good with it (data concept 6.3).
        if t == ObjectType::Anchor {
            let annotation = fields
                .get("annotation")
                .and_then(Value::as_str)
                .and_then(|text| text.parse::<ObjectId>().ok());
            let purged = match annotation {
                Some(annotation) => self
                    .object(&ObjectType::Annotation, annotation)?
                    .is_some_and(|known| matches!(known.status(), ObjectStatus::Purged { .. })),
                None => false,
            };
            if purged {
                return Ok(false);
            }
        }
        let op = if state.put_time().is_some() {
            Op::Put
        } else {
            Op::Patch
        };
        let doc = state.doc();
        self.write(Change {
            op,
            t: t.clone(),
            id,
            doc,
            base: None,
            data: Some(fields),
        })?;
        if matches!(state.status(), ObjectStatus::Deleted { .. }) {
            self.delete(t, id, doc)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
