//! Undoing a change: every write of the markups that the user can take back returns an
//! [`UndoStep`], and [`LibraryMarkups::apply`] writes it as a new change into the own log
//! (`docs/app.md`, section „Werkzeugleiste, Palette und Rückgängig“). So an undo reaches
//! the other devices like any other change, and the log keeps its format: an undo is a
//! `del`, a `restore` or a `patch` with the values from before.
//!
//! The history itself is the shell's: the core only computes the step and its counterpart.
//! A step whose field another device has changed since is not applied
//! ([`Applied::Outdated`]): overwriting it would undo the work of that device. The check
//! is strict: an own undo can write back a value of another device, so who wrote a field
//! last does not tell whose work it holds; `here` in [`Applied::Outdated`] only tells the
//! shell how to word the message.

use annotate_model::{ObjectId, ObjectStatus, ObjectType};
use serde_json::{Map, Value};

use super::{LibraryMarkups, MarkupError, Written};

/// What one revert does to one annotation.
#[derive(Debug, Clone, PartialEq)]
enum Action {
    /// Moves a live annotation to the trash: undoes creating it.
    Delete,
    /// Takes the annotation back from the trash: undoes deleting it.
    Restore,
    /// Sets `fields` again, provided every field still holds its value from `expect`
    /// (`Null` for a missing field). `modified` is never part of either.
    Patch {
        fields: Map<String, Value>,
        expect: Map<String, Value>,
    },
}

/// One revert of one annotation.
#[derive(Debug, Clone, PartialEq)]
struct Revert {
    id: ObjectId,
    doc: ObjectId,
    action: Action,
}

/// What undoes one change of the user: one or more reverts, written together.
#[derive(Debug, Clone, PartialEq)]
pub struct UndoStep {
    reverts: Vec<Revert>,
}

/// What applying an [`UndoStep`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Applied {
    /// Written; [`Written::undo`] is the step that takes it back again (redo).
    Done(Written),
    /// The annotation has changed since, or is deleted: nothing was written.
    Outdated {
        /// Every field that stops the step was written last by this device (another window,
        /// a text box growing with its text); else another device changed it.
        here: bool,
    },
}

impl UndoStep {
    /// A step that moves `id` to the trash again: undoes creating it.
    pub(super) fn delete(id: ObjectId, doc: ObjectId) -> Self {
        Self {
            reverts: vec![Revert {
                id,
                doc,
                action: Action::Delete,
            }],
        }
    }

    /// A step that takes the annotations `ids` back from the trash: undoes deleting them.
    pub(super) fn restore(ids: Vec<(ObjectId, ObjectId)>) -> Option<Self> {
        (!ids.is_empty()).then(|| Self {
            reverts: ids
                .into_iter()
                .map(|(id, doc)| Revert {
                    id,
                    doc,
                    action: Action::Restore,
                })
                .collect(),
        })
    }

    /// A step that sets the fields of `id` named in `written` back to their values in
    /// `before`, the fields as read before writing; `after` are the fields as they stand
    /// after writing, to tell whether another device changed them since.
    pub(super) fn patch(
        id: ObjectId,
        doc: ObjectId,
        written: &Map<String, Value>,
        before: &Map<String, Value>,
        after: Option<&Map<String, Value>>,
    ) -> Self {
        let mut fields = Map::new();
        let mut expect = Map::new();
        for (key, value) in written {
            if key == "modified" {
                continue;
            }
            fields.insert(key.clone(), before.get(key).cloned().unwrap_or(Value::Null));
            let now = after.map_or_else(|| value.clone(), |after| field(after, key));
            expect.insert(key.clone(), now);
        }
        Self {
            reverts: vec![Revert {
                id,
                doc,
                action: Action::Patch { fields, expect },
            }],
        }
    }

    /// The step that takes this one back once it is written.
    fn inverse(&self) -> Self {
        Self {
            reverts: self
                .reverts
                .iter()
                .rev()
                .map(|revert| Revert {
                    id: revert.id,
                    doc: revert.doc,
                    action: match &revert.action {
                        Action::Delete => Action::Restore,
                        Action::Restore => Action::Delete,
                        Action::Patch { fields, expect } => Action::Patch {
                            fields: expect.clone(),
                            expect: fields.clone(),
                        },
                    },
                })
                .collect(),
        }
    }

    /// Ids of the annotations the step changes, in its order.
    #[must_use]
    pub fn ids(&self) -> Vec<ObjectId> {
        self.reverts.iter().map(|revert| revert.id).collect()
    }
}

/// The value of `key` in `fields`, `Null` if it is missing.
fn field(fields: &Map<String, Value>, key: &str) -> Value {
    fields.get(key).cloned().unwrap_or(Value::Null)
}

impl LibraryMarkups {
    /// Applies `step`: first checks every revert against the current state, then writes
    /// them in order, a `patch` with the time of now as `modified`. If one revert no longer
    /// fits (the annotation is not where the step expects it, a field of a `patch` holds
    /// another value than after the change, or a deleted annotation is purged), nothing is
    /// written and the result is [`Applied::Outdated`].
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if reading or writing fails; reverts written before the
    /// failing one stay written.
    pub fn apply(&self, step: &UndoStep) -> Result<Applied, MarkupError> {
        for revert in &step.reverts {
            if let Some(here) = self.misfit(revert)? {
                return Ok(Applied::Outdated { here });
            }
        }
        let before = self.identity.id();
        for revert in &step.reverts {
            match &revert.action {
                Action::Delete => {
                    self.store
                        .delete(ObjectType::Annotation, revert.id, Some(revert.doc))?;
                }
                Action::Restore => {
                    self.store
                        .restore(ObjectType::Annotation, revert.id, Some(revert.doc))?;
                }
                Action::Patch { fields, .. } => {
                    self.patch(revert.id, revert.doc, fields.clone(), None, None)?;
                }
            }
        }
        Ok(Applied::Done(Written {
            device_changed: self.identity.id() != before,
            undo: Some(step.inverse()),
        }))
    }

    /// Why `revert` no longer fits the current state of its annotation: `None` if it fits,
    /// `Some(true)` if only fields this device wrote last stand in the way, `Some(false)`
    /// otherwise.
    fn misfit(&self, revert: &Revert) -> Result<Option<bool>, MarkupError> {
        let Some(state) = self.store.object(&ObjectType::Annotation, revert.id)? else {
            return Ok(Some(false));
        };
        Ok(match (&revert.action, state.status()) {
            (Action::Delete, ObjectStatus::Live)
            | (Action::Restore, ObjectStatus::Deleted { .. }) => None,
            (Action::Patch { expect, .. }, ObjectStatus::Live) => {
                let current = state.fields().unwrap_or_default();
                let own = self.identity.id();
                let changed: Vec<&String> = expect
                    .iter()
                    .filter(|(key, value)| field(&current, key) != **value)
                    .map(|(key, _)| key)
                    .collect();
                (!changed.is_empty()).then(|| {
                    changed
                        .iter()
                        .all(|key| state.field_time(key).is_some_and(|time| time.device == own))
                })
            }
            _ => Some(false),
        })
    }

    /// Moves the live annotations among `ids` to the trash, as one step: an eraser stroke
    /// over several strokes of ink. Ids that are unknown or already in the trash are left
    /// out; without any live one nothing is written and [`Written::undo`] is `None`.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if writing fails; the annotations deleted before stay in the
    /// trash.
    pub fn delete_many(&self, ids: &[ObjectId]) -> Result<Written, MarkupError> {
        let before = self.identity.id();
        let mut deleted = Vec::new();
        for id in ids {
            let doc = match self.annotation(*id) {
                Ok((_, doc, _)) => doc,
                Err(MarkupError::UnknownMarkup) => continue,
                Err(err) => return Err(err),
            };
            if deleted.iter().any(|(known, _)| known == id) {
                continue;
            }
            self.store.delete(ObjectType::Annotation, *id, Some(doc))?;
            deleted.push((*id, doc));
        }
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: UndoStep::restore(deleted),
        })
    }
}
