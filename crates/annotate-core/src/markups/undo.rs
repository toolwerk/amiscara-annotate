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
//! move, or a resize that left the edge where it grows alone, edge by edge, and keeps the
//! size it has now (#180, [`grown_back`]).

use annotate_model::annotation::{Geometry, StyleKind};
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
    /// It fits, and this is the action to write: the revert's own, but for a patch the
    /// fields to write and, as `expect`, their values before writing.
    Yes(Action),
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
        /// Every field that stops the step was written last by this device (another window,
        /// or a text box that grew with its text where undo cannot keep the growth apart);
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

    /// Fields and expected values of each patch of the step, in its order.
    #[cfg(test)]
    #[allow(
        clippy::type_complexity,
        reason = "a pair of field maps, for tests only"
    )]
    pub(super) fn patches(&self) -> Vec<(&Map<String, Value>, &Map<String, Value>)> {
        self.reverts
            .iter()
            .filter_map(|revert| match &revert.action {
                Action::Patch { fields, expect } => Some((fields, expect)),
                _ => None,
            })
            .collect()
    }

    /// Ids of the annotations the step changes, in its order.
    #[must_use]
    pub fn ids(&self) -> Vec<ObjectId> {
        self.reverts.iter().map(|revert| revert.id).collect()
    }
}

/// Key of the geometry of a note, text box or shape.
const GEOMETRY: &str = "aa:geometry";

/// Edges at most this far from the origin, in PDF points, count as a rectangle for
/// [`grown_back`]; a page is far smaller, and the edges stay exact in hundredths.
const MAX_EDGE: f64 = 1_000_000.0;

/// The rectangle of `geometry` (`aa:geometry`) in hundredths of a point, the precision
/// every geometry is written in (`shapes::round`), and the other fields of the geometry;
/// `None` without a valid rectangle.
fn rect_of(geometry: &Value) -> Option<([i64; 4], Map<String, Value>)> {
    let geometry: Geometry = serde_json::from_value(geometry.clone()).ok()?;
    geometry.validate().ok()?;
    let rect = geometry.rect?;
    let mut edges = [0; 4];
    for (edge, value) in edges.iter_mut().zip(rect) {
        if value.abs() > MAX_EDGE {
            return None;
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "at most MAX_EDGE, rounded to whole hundredths"
        )]
        {
            *edge = (value * 100.0).round() as i64;
        }
    }
    let mut rest = serde_json::to_value(&geometry).ok()?.as_object()?.clone();
    rest.remove("rect");
    Some((edges, rest))
}

/// The geometry that takes back a change of a text box from `before` to `after` while
/// it is at `now`: the step moved or resized it, and since then only one edge moved on this
/// device, as when typing lets the box grow (its width stays, only its lower edge on the
/// displayed page moves). The step either left that edge alone or moved it together with
/// the opposite edge (a move; the opposite edge must have moved too, by the same distance
/// give or take one hundredth). Each edge moves back by what the step moved it, so a move
/// goes back and the size the box has now stays; a resize goes back on the edges it
/// dragged. Edges are compared and computed in whole hundredths of a point; two edges
/// count as moved alike if their distances differ by one hundredth at most.
///
/// `None` if one of them has no rectangle, more than one edge moved since (the box moved,
/// or another device dragged another edge and this device wrote over that), the edge that
/// moved since is one the step dragged alone (a resize at the edge where the box grows:
/// its value now may be another device's, and the step's distance must not shift it),
/// other fields of the geometry changed since, or the result would be no ordered
/// rectangle. After a move, an edge another device dragged since and this device wrote
/// over (typing writes the whole box) moves back with the box, keeping the size.
///
/// The result is not kept on the page, which `apply` does not know: a box that grew near
/// the lower edge of its old place can reach a little over the page.
fn grown_back(before: &Value, after: &Value, now: &Value) -> Option<Value> {
    let ((b, rest), (a, after_rest), (n, now_rest)) =
        (rect_of(before)?, rect_of(after)?, rect_of(now)?);
    if after_rest != now_rest {
        return None;
    }
    let mut moved = (0..4).filter(|edge| a[*edge] != n[*edge]);
    let (Some(edge), None) = (moved.next(), moved.next()) else {
        return None;
    };
    // The shell computes the edges of a move one by one, in f32: two edges moved alike can
    // differ by one hundredth.
    let step = |edge: usize| b[edge] - a[edge];
    let opposite = step((edge + 2) % 4);
    if step(edge) != 0 && (opposite == 0 || (step(edge) - opposite).abs() > 1) {
        return None;
    }
    let back: Vec<i64> = (0..4).map(|edge| n[edge] + step(edge)).collect();
    if back[0] > back[2] || back[1] > back[3] {
        return None;
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "edges within 3 * MAX_EDGE in hundredths are exact in f64"
    )]
    let rect: Vec<f64> = back.iter().map(|edge| *edge as f64 / 100.0).collect();
    let mut geometry = rest;
    geometry.insert("rect".into(), serde_json::to_value(rect).ok()?);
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
        let mut actions = Vec::with_capacity(step.reverts.len());
        for revert in &step.reverts {
            match self.fit(revert)? {
                Fit::No { here } => return Ok(Applied::Outdated { here }),
                Fit::Yes(action) => actions.push(action),
            }
        }
        let before = self.identity.id();
        let mut inverse = Vec::with_capacity(step.reverts.len());
        for (revert, action) in step.reverts.iter().zip(actions) {
            let (id, doc) = (revert.id, revert.doc);
            let action = match &action {
                Action::Delete => {
                    self.store.delete(ObjectType::Annotation, id, Some(doc))?;
                    Action::Restore
                }
                Action::Restore => {
                    self.store.restore(ObjectType::Annotation, id, Some(doc))?;
                    Action::Delete
                }
                Action::Patch { fields, expect } => {
                    self.patch(id, doc, fields.clone(), None, None)?;
                    Action::Patch {
                        fields: expect.clone(),
                        expect: fields.clone(),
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
        let yes = Fit::Yes(revert.action.clone());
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
                    Fit::Yes(Action::Patch {
                        fields: write,
                        expect: now,
                    })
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn rect(edges: [f64; 4]) -> Value {
        json!({ "rect": edges })
    }

    #[test]
    fn a_move_goes_back_in_whole_hundredths() {
        // 70 - 28.63 and 80 - 38.63 differ in f64; the edges still count as moved alike.
        let back = grown_back(
            &rect([80.0, 70.0, 152.0, 80.0]),
            &rect([90.0, 28.63, 162.0, 38.63]),
            &rect([90.0, 8.63, 162.0, 38.63]),
        );
        assert_eq!(back, Some(rect([80.0, 50.0, 152.0, 80.0])));
    }

    #[test]
    fn edges_moved_alike_may_differ_by_one_hundredth() {
        // Moved by 81.37 and 81.38: the shell rounds each edge on its own.
        let back = grown_back(
            &rect([100.0, 32.0, 172.0, 80.0]),
            &rect([28.0, 113.37, 100.0, 161.38]),
            &rect([28.0, 93.37, 100.0, 161.38]),
        );
        assert_eq!(back, Some(rect([100.0, 12.0, 172.0, 80.0])));
        // One hundredth with the opposite edge left alone is a resize.
        assert_eq!(
            grown_back(
                &rect([100.0, 32.0, 172.0, 80.0]),
                &rect([100.0, 32.0, 172.0, 79.99]),
                &rect([100.0, 32.0, 172.0, 70.0]),
            ),
            None
        );
        // The result would be no ordered rectangle across: the step dragged the right edge
        // by 100, and the left edge followed far right since.
        assert_eq!(
            grown_back(
                &rect([0.0, 0.0, 50.0, 50.0]),
                &rect([0.0, 0.0, 150.0, 50.0]),
                &rect([100.0, 0.0, 150.0, 50.0]),
            ),
            None
        );
        // Two hundredths are a resize.
        assert_eq!(
            grown_back(
                &rect([100.0, 32.0, 172.0, 80.0]),
                &rect([28.0, 113.37, 100.0, 161.39]),
                &rect([28.0, 93.37, 100.0, 161.39]),
            ),
            None
        );
    }

    #[test]
    fn a_grown_box_is_not_taken_back_in_these_cases() {
        let before = rect([100.0, 100.0, 172.0, 148.0]);
        let after = rect([100.0, 100.0, 300.0, 148.0]);
        // Two edges moved since.
        assert_eq!(
            grown_back(&before, &after, &rect([100.0, 80.0, 250.0, 148.0])),
            None
        );
        // The one edge that moved since is the one the step dragged alone.
        assert_eq!(
            grown_back(&before, &after, &rect([100.0, 100.0, 250.0, 148.0])),
            None
        );
        // The result would be no ordered rectangle: the step dragged the upper edge up by
        // 100, and the lower edge followed far up since.
        assert_eq!(
            grown_back(
                &rect([0.0, 0.0, 50.0, 50.0]),
                &rect([0.0, 0.0, 50.0, 150.0]),
                &rect([0.0, 100.0, 50.0, 150.0]),
            ),
            None
        );
        // Other fields of the geometry changed since.
        assert_eq!(
            grown_back(
                &before,
                &rect([10.0, 10.0, 82.0, 58.0]),
                &json!({ "rect": [10.0, 0.0, 82.0, 58.0], "z": 1 }),
            ),
            None
        );
        // No rectangle, or edges far off any page.
        assert_eq!(
            grown_back(&json!({ "point": [1.0, 2.0] }), &after, &after),
            None
        );
        assert_eq!(
            grown_back(
                &rect([1e300, 0.0, 2e300, 1.0]),
                &rect([0.0, 0.0, 10.0, 10.0]),
                &rect([0.0, 0.0, 10.0, 20.0]),
            ),
            None
        );
    }
}
