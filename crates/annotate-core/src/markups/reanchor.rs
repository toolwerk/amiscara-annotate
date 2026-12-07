//! Anchoring again in a new version of the file (#37; concept 6.7, data concept 4 and 5.2,
//! `docs/anker.md`, section „Neu verankern“).
//!
//! [`LibraryMarkups::reanchor`] looks for every markup on text that has no anchor for the
//! local version of the file ([`annotate_anchor::locate`]) and writes the anchor it finds
//! (`source` `reanchored`). What it does not find is orphaned: listed with a similar place
//! as a suggestion where there is one. Orphaned is no stored state; every device finds it
//! for its own version. Notes, text boxes, shapes, ink and bookmarks on a page the version
//! does not have are listed as orphaned as well. Once a markup is found again, the
//! document points to the new version and counts it as known.
//!
//! [`LibraryMarkups::place_orphan`] places an orphaned markup on a selection of the user:
//! the quote and page of the annotation become the new text, with an anchor for this
//! version; the anchors of other versions stay.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError};

use annotate_anchor::{Located, PageSource, Resolution, anchor_at, locate, mark, resolve};
use annotate_engine::{PDFIUM_VERSION, PageText};
use annotate_model::{
    Anchor, AnchorSource, Annotation, Motivation, ObjectId, ObjectType, Op, Selector, StyleKind,
    TextQuoteSelector,
};
use annotate_store::{Change, StoreError};
use serde_json::{Map, Value};

use super::shapes::annotation_page;
use super::{
    DEFAULT_COLOR, DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError, Selection, Written,
    display_quads, to_map,
};
use crate::session::Document;

/// Pages whose text one run keeps; beyond, it starts over.
const KEPT_PAGES: usize = 256;

/// Why a markup is orphaned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrphanReason {
    /// Its text is not in this version (a similar place may be suggested).
    NotFound,
    /// A note, text box, shape, ink or bookmark on a page this version does not have.
    PageMissing,
}

/// A similar place for an orphaned markup on text, to confirm.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    /// Page index from 0.
    pub page: u32,
    /// Characters of the page text, end exclusive.
    pub chars: [u32; 2],
    /// Quadrilaterals in points of the displayed page, as [`super::Markup::quads`].
    pub quads: Vec<[f32; 8]>,
    /// The text there, normalised.
    pub text: String,
    /// From [`annotate_anchor::SIMILAR_MIN`] to 1.
    pub similarity: f64,
}

/// A markup that has no place in this version of the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Orphan {
    /// Id of the annotation.
    pub id: ObjectId,
    pub kind: StyleKind,
    /// Color as `#RRGGBB`.
    pub color: String,
    /// The marked text; `None` for a markup without text.
    pub quote: Option<String>,
    /// Page index from 0 where it lay before: of the anchor of the version the document
    /// pointed to, else of its page selector, else of any of its anchors.
    pub page: u32,
    /// Whether it has a note.
    pub note: bool,
    pub reason: OrphanReason,
    /// A similar place, for [`OrphanReason::NotFound`] only.
    pub suggestion: Option<Suggestion>,
}

/// What [`LibraryMarkups::reanchor`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Reanchoring {
    /// Live markups on text of the document.
    pub total: u32,
    /// Of them, those with a place in this version: an anchor, stored or computed.
    pub found: u32,
    /// Of them, those anchored in this run.
    pub anchored: u32,
    /// Orphaned markups, by page, then id.
    pub orphans: Vec<Orphan>,
    /// The file was recognized as a new version ([`DocumentHandle::is_new_version`]).
    pub new_version: bool,
    /// Pages of the version the document pointed to, if the document did not know this
    /// version yet.
    pub pages_before: Option<u32>,
    /// Pages of this version.
    pub pages_now: u32,
    pub written: Written,
}

/// What a run found for one annotation and did not store, with the time of the annotation
/// it was found for (`modified`, else `created`): another time means looking again.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Placed {
    /// An anchor that could not be stored (a library open read-only).
    Anchor { anchor: Anchor, stamp: String },
    /// Orphaned.
    Orphan { orphan: Orphan, stamp: String },
}

impl Placed {
    fn stamp(&self) -> &str {
        match self {
            Self::Anchor { stamp, .. } | Self::Orphan { stamp, .. } => stamp,
        }
    }
}

/// The pages of the open file, each read once per run.
struct Pages<'a> {
    document: &'a Document,
    kept: std::cell::RefCell<HashMap<u32, Option<Arc<PageText>>>>,
}

impl<'a> Pages<'a> {
    fn new(document: &'a Document) -> Self {
        Self {
            document,
            kept: std::cell::RefCell::new(HashMap::new()),
        }
    }
}

impl PageSource for Pages<'_> {
    fn page_count(&self) -> u32 {
        self.document.page_count()
    }

    fn text(&self, page: u32) -> Option<Arc<PageText>> {
        if let Some(text) = self.kept.borrow().get(&page) {
            return text.clone();
        }
        let text = self.document.page_text(page).ok();
        let mut kept = self.kept.borrow_mut();
        if kept.len() >= KEPT_PAGES {
            kept.clear();
        }
        kept.insert(page, text.clone());
        text
    }
}

/// The quote of a markup on text; `None` for any other annotation.
fn text_quote(annotation: &Annotation) -> Option<&TextQuoteSelector> {
    if annotation.motivation != Motivation::Highlighting {
        return None;
    }
    annotation
        .target
        .selector
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find_map(|selector| match selector {
            Selector::TextQuote(quote) => Some(quote),
            _ => None,
        })
}

pub(super) fn stamp_of(annotation: &Annotation) -> String {
    annotation
        .modified
        .clone()
        .unwrap_or_else(|| annotation.created.clone())
}

/// Whether `annotation` has a note with text: a note of white space only counts as none,
/// here and in the export (#42).
pub(super) fn has_note(annotation: &Annotation) -> bool {
    annotation.body.as_ref().is_some_and(|bodies| {
        bodies.iter().any(|body| {
            body.value
                .as_deref()
                .is_some_and(|text| !text.trim().is_empty())
        })
    })
}

fn orphan_of(
    annotation: &Annotation,
    page: u32,
    reason: OrphanReason,
    suggestion: Option<Suggestion>,
) -> Orphan {
    Orphan {
        id: annotation.id,
        kind: annotation.style.kind.clone(),
        color: annotation
            .style
            .color
            .clone()
            .unwrap_or_else(|| DEFAULT_COLOR.to_owned()),
        quote: text_quote(annotation).map(|quote| quote.exact.clone()),
        page,
        note: has_note(annotation),
        reason,
        suggestion,
    }
}

/// Whether the stored anchor `anchor` of this version still places the markup: always if
/// this engine version computed it, else if it or the quote finds the place on its page.
fn holds(pages: &Pages<'_>, quote: &TextQuoteSelector, anchor: &Anchor) -> bool {
    if anchor.engine == PDFIUM_VERSION {
        return true;
    }
    pages.text(anchor.page).is_some_and(|text| {
        resolve(&text, anchor.page, quote, Some(anchor), PDFIUM_VERSION) != Resolution::NotFound
    })
}

const fn anchor_change(doc: ObjectId, id: ObjectId, data: Map<String, Value>) -> Change {
    Change {
        op: Op::Put,
        t: ObjectType::Anchor,
        id,
        doc: Some(doc),
        base: None,
        data: Some(data),
    }
}

impl LibraryMarkups {
    /// What earlier runs found for the file version `sha256` and did not store.
    pub(super) fn reanchored_in(&self, sha256: &str) -> HashMap<ObjectId, Placed> {
        self.reanchored
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(sha256)
            .cloned()
            .unwrap_or_default()
    }

    /// Anchors the markups of the document of `handle` again in `document`, the open file
    /// (#37): every live markup on text without an anchor for this version is looked for
    /// ([`annotate_anchor::locate`]); a place found gets an anchor with `source`
    /// `reanchored` in the log. Markups not found, and other markups on a page this
    /// version does not have, are orphaned; nothing about them is written. If the document
    /// does not know this version yet and at least one markup on text was found, its path,
    /// hash, size, pages, PDF id and fingerprint become those of the file, and the hash
    /// joins its known versions (data concept, section 4): so another file with the same
    /// PDF id cannot take over a document none of whose markups it holds. A document
    /// without a markup on text never takes a new version.
    ///
    /// An anchor for this version that another engine version computed counts only while
    /// it or the quote still finds the place on its page ([`resolve`]); else the markup is
    /// looked for again, and a place found replaces the anchor (same id).
    ///
    /// Runs on every opening and after reading the library: with nothing missing it costs
    /// one query (and the text of the pages of anchors by another engine version). What it searched and did not store is kept for the next run, for as long
    /// as the annotation does not change. A file that is no document gives an empty
    /// result. A library open read-only writes nothing and keeps the anchors found for
    /// [`Self::markups`].
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if reading the local state or writing fails (other than
    /// [`StoreError::ReadOnly`]); what was written before stays.
    pub fn reanchor(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> Result<Reanchoring, MarkupError> {
        let before = self.identity.id();
        let pages_now = document.page_count();
        let mut result = Reanchoring {
            total: 0,
            found: 0,
            anchored: 0,
            orphans: Vec::new(),
            new_version: handle.is_new_version(),
            pages_before: None,
            pages_now,
            written: Written {
                device_changed: false,
                undo: None,
            },
        };
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok(result);
        };
        let _reanchoring = self
            .reanchoring
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let sha256 = handle.facts.sha256.clone();
        let row = self.store.document(doc)?;
        // The version the document pointed to: before a choice for this file, the one it
        // pointed to then (#164).
        let current = handle
            .chosen
            .get()
            .and_then(|chosen| chosen.sha256.clone())
            .or_else(|| row.as_ref().map(|row| row.sha256.clone()));
        let anchors: Vec<Anchor> = self
            .store
            .anchors(doc)?
            .into_iter()
            .filter_map(|state| {
                let fields = state.fields()?;
                serde_json::from_value::<Anchor>(Value::Object(fields)).ok()
            })
            .collect();
        let mut kept = self.reanchored_in(&sha256);
        let pages = Pages::new(document);
        let mut live = HashSet::new();
        let mut read_only = false;
        for state in self.store.annotations(doc)? {
            let Some(annotation) = state.annotation() else {
                continue;
            };
            let id = annotation.id;
            live.insert(id);
            let Some(quote) = text_quote(&annotation) else {
                if let Some(page) = annotation_page(&annotation)
                    && page >= pages_now
                {
                    result.orphans.push(orphan_of(
                        &annotation,
                        page,
                        OrphanReason::PageMissing,
                        None,
                    ));
                }
                continue;
            };
            result.total += 1;
            let mut previous: Vec<Anchor> = anchors
                .iter()
                .filter(|anchor| anchor.annotation == id)
                .cloned()
                .collect();
            if previous
                .iter()
                .any(|anchor| anchor.sha256 == sha256 && holds(&pages, quote, anchor))
            {
                kept.remove(&id);
                result.found += 1;
                continue;
            }
            let stamp = stamp_of(&annotation);
            if let Some(placed) = kept.get(&id).filter(|placed| placed.stamp() == stamp) {
                match placed {
                    Placed::Anchor { .. } => result.found += 1,
                    Placed::Orphan { orphan, .. } => result.orphans.push(orphan.clone()),
                }
                continue;
            }
            // The anchor of the version the document pointed to first.
            previous.sort_by_key(|anchor| Some(&anchor.sha256) != current.as_ref());
            // The page it lay on: in the version the document pointed to, else as its page
            // selector names it (where it was created or last placed), else of any anchor.
            let start = previous
                .first()
                .filter(|anchor| Some(&anchor.sha256) == current.as_ref())
                .map(|anchor| anchor.page)
                .or_else(|| annotation_page(&annotation))
                .or_else(|| previous.first().map(|anchor| anchor.page))
                .unwrap_or(0);
            let orphan = |suggestion| Placed::Orphan {
                orphan: orphan_of(&annotation, start, OrphanReason::NotFound, suggestion),
                stamp: stamp.clone(),
            };
            let placed = match locate(&pages, quote, start, &previous) {
                Located::Found { page, chars, .. } => pages
                    .text(page)
                    .and_then(|text| {
                        anchor_at(
                            &text,
                            page,
                            chars,
                            id,
                            &sha256,
                            PDFIUM_VERSION,
                            AnchorSource::Reanchored,
                        )
                        .ok()
                    })
                    .map_or_else(
                        || orphan(None),
                        |anchor| Placed::Anchor {
                            anchor,
                            stamp: stamp.clone(),
                        },
                    ),
                Located::Similar {
                    page,
                    chars,
                    quads,
                    similarity,
                    text,
                } => orphan(pages.text(page).map(|page_text| Suggestion {
                    page,
                    chars,
                    quads: display_quads(&page_text, &quads),
                    text,
                    similarity,
                })),
                Located::NotFound => orphan(None),
            };
            match placed {
                Placed::Anchor { anchor, stamp } => {
                    result.found += 1;
                    result.anchored += 1;
                    if !read_only {
                        match self.store.write(anchor_change(
                            doc,
                            anchor.object_id(),
                            to_map(&anchor)?,
                        )) {
                            Ok(_) => {
                                kept.remove(&id);
                                continue;
                            }
                            Err(StoreError::ReadOnly(_)) => read_only = true,
                            Err(err) => {
                                self.keep(&sha256, kept, &live);
                                return Err(err.into());
                            }
                        }
                    }
                    kept.insert(id, Placed::Anchor { anchor, stamp });
                }
                Placed::Orphan { orphan, stamp } => {
                    result.orphans.push(orphan.clone());
                    kept.insert(id, Placed::Orphan { orphan, stamp });
                }
            }
        }
        self.keep(&sha256, kept, &live);
        result
            .orphans
            .sort_by(|a, b| a.page.cmp(&b.page).then(a.id.cmp(&b.id)));
        if let Some(row) = row
            && !row.knows(&sha256)
        {
            result.pages_before = self.pages_of(doc)?;
            if !read_only && result.found > 0 {
                self.take_version(handle, doc)?;
            }
        } else if result.new_version {
            // Chosen for this file: the version is known since the choice (#164).
            result.pages_before = handle.chosen.get().and_then(|chosen| chosen.pages);
        }
        result.written.device_changed = self.identity.id() != before;
        Ok(result)
    }

    /// Keeps what a run did not store, for the annotations still live.
    fn keep(&self, sha256: &str, mut kept: HashMap<ObjectId, Placed>, live: &HashSet<ObjectId>) {
        kept.retain(|id, _| live.contains(id));
        self.reanchored
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(sha256.to_owned(), kept);
    }

    /// Pages of the document as stored.
    pub(super) fn pages_of(&self, doc: ObjectId) -> Result<Option<u32>, MarkupError> {
        Ok(self
            .store
            .object(&ObjectType::Document, doc)?
            .and_then(|state| state.fields())
            .and_then(|fields| fields.get("pages").and_then(Value::as_u64))
            .and_then(|pages| u32::try_from(pages).ok()))
    }

    /// Points the document `doc` (the id that counts) and every live document of its group
    /// to the file of `handle` and counts its version as known: `patch` of each with hash,
    /// size, pages, the path if it differs (in normalization form C) and the PDF id and
    /// fingerprint if the file has them, then `add` of the hash to `doc`. A library open
    /// read-only writes nothing. Also for a document the user chose for the file
    /// ([`LibraryMarkups::choose`], #164).
    pub(super) fn take_version(
        &self,
        handle: &DocumentHandle,
        doc: ObjectId,
    ) -> Result<(), MarkupError> {
        let facts = &handle.facts;
        let here = annotate_store::normalize_path(&facts.path);
        // Every live document of the group gets the facts, as a move in `recognize` gives
        // each the new path: no member keeps an old path or hash to be taken for a file later.
        let mut changes = Vec::new();
        for row in self.store.documents()? {
            if self.store.canonical(row.id)? != doc {
                continue;
            }
            let mut data = Map::new();
            data.insert("sha256".into(), Value::from(facts.sha256.clone()));
            data.insert("size".into(), Value::from(facts.size));
            data.insert("pages".into(), Value::from(facts.pages));
            if row.path_nfc != here {
                data.insert("path".into(), Value::from(facts.path.clone()));
            }
            if let Some(pdfid) = &facts.pdfid {
                data.insert("pdfid".into(), Value::from(pdfid.clone()));
            }
            if let Some(fingerprint) = &facts.fingerprint {
                data.insert("fingerprint".into(), Value::from(fingerprint.clone()));
            }
            changes.push((Op::Patch, row.id, data));
        }
        let mut added = Map::new();
        added.insert("value".into(), Value::from(facts.sha256.clone()));
        changes.push((Op::Add, doc, added));
        for (op, id, data) in changes {
            match self.store.write(Change {
                op,
                t: ObjectType::Document,
                id,
                doc: None,
                base: None,
                data: Some(data),
            }) {
                Ok(_) => {}
                Err(StoreError::ReadOnly(_)) => return Ok(()),
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    /// Places the markup on text `id` on `selection` of `document`, the open file of
    /// `handle` (#37): its page selector and quote become those of the selection (other
    /// selectors stay), and it gets an anchor for this version (`source` `reanchored`).
    /// The anchors of other versions stay: there it keeps its place. Two lines, the
    /// annotation first; no step to take back ([`Written::undo`] is `None`).
    ///
    /// # Errors
    ///
    /// [`MarkupError::NotMarkable`] if the file is no document,
    /// [`MarkupError::UnknownMarkup`] if `id` is no live markup on text of it,
    /// [`MarkupError::Anchor`] for a selection without drawn character,
    /// [`MarkupError::Engine`] if the page cannot be read, [`MarkupError::Store`] if
    /// writing fails ([`StoreError::ReadOnly`] in a library open read-only).
    pub fn place_orphan(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        id: ObjectId,
        selection: Selection,
    ) -> Result<Written, MarkupError> {
        let DocumentStatus::Document(here) = handle.status() else {
            return Err(MarkupError::NotMarkable);
        };
        let (annotation, doc, _) = self.annotation(id)?;
        if text_quote(&annotation).is_none() || self.store.canonical(doc)? != here {
            return Err(MarkupError::UnknownMarkup);
        }
        let Selection { page, start, end } = selection;
        let text = document.page_text(page)?;
        let sha256 = &handle.facts.sha256;
        let mut marked = mark(&text, page, start, end, id, sha256, PDFIUM_VERSION)?;
        marked.anchor.source = AnchorSource::Reanchored;
        let mut target = annotation.target.clone();
        let mut fragment = Some(Selector::Fragment(marked.page_selector.clone()));
        let mut quote = Some(Selector::TextQuote(marked.quote.clone()));
        let mut selectors: Vec<Selector> = target
            .selector
            .take()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|selector| match selector {
                Selector::Fragment(_) => fragment.take(),
                Selector::TextQuote(_) => quote.take(),
                other => Some(other),
            })
            .collect();
        selectors.extend(fragment.into_iter().chain(quote));
        target.selector = Some(selectors);
        let mut placed = annotation.clone();
        placed.target = target.clone();
        placed
            .validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        let before = self.identity.id();
        let mut data = Map::new();
        data.insert(
            "target".into(),
            serde_json::to_value(&target).map_err(|err| MarkupError::Invalid(err.to_string()))?,
        );
        self.patch(id, doc, data, None, None)?;
        self.store.write(anchor_change(
            doc,
            marked.anchor.object_id(),
            to_map(&marked.anchor)?,
        ))?;
        if let Some(kept) = self
            .reanchored
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(sha256)
        {
            kept.remove(&id);
        }
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: None,
        })
    }
}
