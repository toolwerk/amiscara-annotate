//! Undoing a change: every write of the markups that the user can take back returns an
//! [`UndoStep`], and [`LibraryMarkups::apply`] writes it as a new change into the own log
//! (`docs/app.md`, section „Werkzeugleiste, Palette und Rückgängig“). So an undo reaches
//! the other devices like any other change, and the log keeps its format: an undo is a
//! `del`, a `restore`, a `patch` with the values from before, or an `add` or `remove` of
//! one tag. The counterpart of a step is computed after writing it, because taking back
//! an `add` names the time of the line just written.
//!
//! The history itself is the shell's: the core only computes the step and its counterpart.
//! A step whose field another device has changed since is not applied
//! ([`Applied::Outdated`]): overwriting it would undo the work of that device. The check
//! is strict: an own undo can write back a value of another device, so who wrote a field
//! last does not tell whose work it holds; `here` in [`Applied::Outdated`] only tells the
//! shell how to word the message. One exception: a text box that only grew or shrank on
//! this device since (typing lets it grow, without a step of its own) still takes back a
//! move or a resize, edge by edge, and keeps the size it has now (#180).

use annotate_model::annotation::StyleKind;
use annotate_model::{Hlc, ObjectId, ObjectState, ObjectStatus, ObjectType};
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
    /// Adds `tag` again: undoes removing it.
    AddTag { tag: String },
    /// Removes the additions `adds` of `tag` and the later additions of this device, provided
    /// one of them is still live: undoes adding it. The later own additions are a redo of
    /// this step or of a step after it: undoing a removal adds the tag again under a new
    /// time, which a step further back in the history cannot know.
    RemoveTag { tag: String, adds: Vec<Hlc> },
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

/// Whether a revert still fits the current state of its annotation.
#[derive(Debug, Clone, PartialEq)]
enum Fit {
    /// It fits. For a patch, `write` are the fields to write and `now` their values before
    /// writing, the counterpart of the step; both `None` for the other actions.
    Yes {
        write: Option<Map<String, Value>>,
        now: Option<Map<String, Value>>,
    },
    /// It no longer fits; `here` as in [`Applied::Outdated`].
    No { here: bool },
}

/// What applying an [`UndoStep`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Applied {
    /// Written; [`Written::undo`] is the step that takes it back again (redo).
    Done(Written),
    /// The annotation has changed since, or is deleted: nothing was written.
    Outdated {
        /// Every field that stops the step was written last by this device (another window);
        /// else another device changed it.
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

    /// A step that adds `tag` to `id` again: undoes removing it.
    pub(super) fn add_tag(id: ObjectId, doc: ObjectId, tag: &str) -> Self {
        Self {
            reverts: vec![Revert {
                id,
                doc,
                action: Action::AddTag {
                    tag: tag.to_owned(),
                },
            }],
        }
    }

    /// A step that removes the additions `adds` of `tag` from `id`: undoes adding it.
    pub(super) fn remove_tag(id: ObjectId, doc: ObjectId, tag: &str, adds: Vec<Hlc>) -> Self {
        Self {
            reverts: vec![Revert {
                id,
                doc,
                action: Action::RemoveTag {
                    tag: tag.to_owned(),
                    adds,
                },
            }],
        }
    }

    /// Ids of the annotations the step changes, in its order.
    #[must_use]
    pub fn ids(&self) -> Vec<ObjectId> {
        self.reverts.iter().map(|revert| revert.id).collect()
    }
}

/// Key of the geometry of a note, text box or shape.
const GEOMETRY: &str = "aa:geometry";

/// The rectangle of `geometry` (`aa:geometry`), if it has one.
fn rect_of(geometry: &Value) -> Option<[f64; 4]> {
    let rect = geometry.get("rect")?.as_array()?;
    let mut edges = [0.0; 4];
    if rect.len() != 4 {
        return None;
    }
    for (edge, value) in edges.iter_mut().zip(rect) {
        *edge = value.as_f64().filter(|value| value.is_finite())?;
    }
    Some(edges)
}

/// The geometry that takes back a change of a text box from `before` to `after` while
/// it is at `now`: the step moved or resized it, and since then only one edge moved on this
/// device, as when typing lets the box grow (its width stays, only its lower edge on the
/// displayed page moves). Each edge moves back by what the step moved it, so a move goes
/// back and the size the box grew to stays; a resize goes back on the edges it dragged.
/// `None` if one of them has no rectangle, more than one edge moved since (the box moved,
/// or another device resized it and this device wrote over that), the edge that moved
/// since is one the step dragged alone (a resize at the edge where the box grows), other
/// fields of the geometry changed since, or the result would be no finite, ordered
/// rectangle.
///
/// The result is not kept on the page, which `apply` does not know: a box that grew near
/// the lower edge of its old place can reach a little over the page.
fn grown_back(before: &Value, after: &Value, now: &Value) -> Option<Value> {
    let (b, a, n) = (rect_of(before)?, rect_of(after)?, rect_of(now)?);
    let rest = |geometry: &Value| {
        let mut geometry = geometry.as_object()?.clone();
        geometry.remove("rect");
        Some(geometry)
    };
    if rest(after)? != rest(now)? {
        return None;
    }
    #[allow(clippy::float_cmp, reason = "edges are written rounded to 1/100")]
    let mut moved = (0..4).filter(|edge| a[*edge] != n[*edge]);
    let (Some(edge), None) = (moved.next(), moved.next()) else {
        return None;
    };
    // The step either left that edge alone or moved it together with the opposite edge (a
    // move): then the size it has now stays. Had the step dragged that edge alone, its
    // value now may be another device's work, and the step's distance must not shift it.
    let step = |edge: usize| b[edge] - a[edge];
    #[allow(clippy::float_cmp, reason = "edges are written rounded to 1/100")]
    let kept = step(edge) == 0.0 || step(edge) == step((edge + 2) % 4);
    if !kept {
        return None;
    }
    let mut back = [0.0; 4];
    for (edge, ((b, a), n)) in back.iter_mut().zip(b.iter().zip(a).zip(n)) {
        *edge = ((n + b - a) * 100.0).round() / 100.0;
    }
    if !back.iter().all(|edge| edge.is_finite()) || back[0] > back[2] || back[1] > back[3] {
        return None;
    }
    let mut geometry = before.as_object()?.clone();
    geometry.insert("rect".into(), serde_json::to_value(back).ok()?);
    Some(Value::Object(geometry))
}

/// The value of `key` in `fields`, `Null` if it is missing.
fn field(fields: &Map<String, Value>, key: &str) -> Value {
    fields.get(key).cloned().unwrap_or(Value::Null)
}

impl LibraryMarkups {
    /// Applies `step`: first checks every revert against the current state, then writes
    /// them in order, a `patch` with the time of now as `modified`, a tag without. If one
    /// revert no longer fits (the annotation is not where the step expects it, a field of a
    /// `patch` holds another value than after the change, a tag to remove has no live
    /// addition the step names or this device wrote after them, or a deleted annotation is
    /// purged), nothing is written and the result is [`Applied::Outdated`].
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if reading or writing fails; reverts written before the
    /// failing one stay written.
    pub fn apply(&self, step: &UndoStep) -> Result<Applied, MarkupError> {
        let mut fits = Vec::with_capacity(step.reverts.len());
        for revert in &step.reverts {
            match self.fit(revert)? {
                Fit::No { here } => return Ok(Applied::Outdated { here }),
                Fit::Yes { write, now } => fits.push((write, now)),
            }
        }
        let before = self.identity.id();
        let mut inverse = Vec::with_capacity(step.reverts.len());
        for (revert, (write, now)) in step.reverts.iter().zip(fits) {
            let (id, doc) = (revert.id, revert.doc);
            let action = match &revert.action {
                Action::Delete => {
                    self.store.delete(ObjectType::Annotation, id, Some(doc))?;
                    Action::Restore
                }
                Action::Restore => {
                    self.store.restore(ObjectType::Annotation, id, Some(doc))?;
                    Action::Delete
                }
                Action::Patch { fields, expect } => {
                    // Without an exception `write` is `fields` and `now` is `expect`.
                    let write = write.unwrap_or_else(|| fields.clone());
                    let now = now.unwrap_or_else(|| expect.clone());
                    self.patch(id, doc, write.clone(), None, None)?;
                    Action::Patch {
                        fields: now,
                        expect: write,
                    }
                }
                Action::AddTag { tag } => {
                    let added = self.write_add(id, doc, tag)?;
                    Action::RemoveTag {
                        tag: tag.clone(),
                        adds: vec![added],
                    }
                }
                Action::RemoveTag { tag, adds } => {
                    let targets = self
                        .store
                        .object(&ObjectType::Annotation, id)?
                        .map(|state| self.tag_targets(&state, tag, adds))
                        .filter(|targets| !targets.is_empty())
                        .unwrap_or_else(|| adds.clone());
                    self.write_remove(id, doc, tag, &targets)?;
                    Action::AddTag { tag: tag.clone() }
                }
            };
            inverse.push(Revert { id, doc, action });
        }
        inverse.reverse();
        Ok(Applied::Done(Written {
            device_changed: self.identity.id() != before,
            undo: Some(UndoStep { reverts: inverse }),
        }))
    }

    /// Whether `revert` still fits the current state of its annotation. A patch does not
    /// fit if a field of the step holds another value than after the change; `here` tells
    /// whether this device wrote each such field last. Only the geometry of a text box that
    /// this device has resized since, without moving it, fits all the same
    /// ([`grown_back`]).
    fn fit(&self, revert: &Revert) -> Result<Fit, MarkupError> {
        let yes = Fit::Yes {
            write: None,
            now: None,
        };
        let Some(state) = self.store.object(&ObjectType::Annotation, revert.id)? else {
            return Ok(Fit::No { here: false });
        };
        Ok(match (&revert.action, state.status()) {
            (Action::Delete | Action::AddTag { .. }, ObjectStatus::Live)
            | (Action::Restore, ObjectStatus::Deleted { .. }) => yes,
            (Action::RemoveTag { tag, adds }, ObjectStatus::Live) => {
                if self.tag_targets(&state, tag, adds).is_empty() {
                    Fit::No { here: false }
                } else {
                    yes
                }
            }
            (Action::Patch { fields, expect }, ObjectStatus::Live) => {
                let current = state.fields().unwrap_or_default();
                let own = self.identity.id();
                let text_box = state
                    .annotation()
                    .is_some_and(|annotation| annotation.style.kind == StyleKind::Textbox);
                let mut write = fields.clone();
                let mut now = Map::new();
                let mut changed = Vec::new();
                for (key, value) in expect {
                    let held = field(&current, key);
                    now.insert(key.clone(), held.clone());
                    if held == *value {
                        continue;
                    }
                    let mine = state.field_time(key).is_some_and(|time| time.device == own);
                    let back = (mine && text_box && key == GEOMETRY)
                        .then(|| grown_back(&field(fields, key), value, &held))
                        .flatten();
                    match back {
                        Some(back) => {
                            write.insert(key.clone(), back);
                        }
                        None => changed.push(mine),
                    }
                }
                if changed.is_empty() {
                    Fit::Yes {
                        write: Some(write),
                        now: Some(now),
                    }
                } else {
                    Fit::No {
                        here: changed.iter().all(|mine| *mine),
                    }
                }
            }
            _ => Fit::No { here: false },
        })
    }

    /// The live additions of `tag` that a [`Action::RemoveTag`] with `adds` removes: those it
    /// names and those this device wrote after the earliest of them. An addition of another
    /// device stays, as with [`LibraryMarkups::remove_tag`].
    fn tag_targets(&self, state: &ObjectState, tag: &str, adds: &[Hlc]) -> Vec<Hlc> {
        let own = self.identity.id();
        let since = adds.iter().min();
        state
            .tag_adds(tag)
            .into_iter()
            .filter(|add| {
                adds.contains(add) || (add.device == own && since.is_some_and(|since| add > since))
            })
            .collect()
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
