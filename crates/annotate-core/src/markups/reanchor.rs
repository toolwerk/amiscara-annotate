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
//!
//! [`LibraryMarkups::keep_orphan_as_note`] keeps an orphaned markup on text as a pop-up
//! note on the page where it lay, with its quote and note as text (#221; data concept 5.2).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError};

use annotate_anchor::{
    Located, PageSource, Resolution, anchor_at, locate, mark, page_selector, resolve,
};
use annotate_engine::{PDFIUM_VERSION, PageFrame, PageText};
use annotate_model::{
    Anchor, AnchorSource, Annotation, Geometry, Motivation, ObjectId, ObjectType, Op, Selector,
    Style, StyleKind, TextQuoteSelector,
};
use annotate_store::{Change, DocumentFacts, StoreError};
use serde_json::{Map, Value};

use super::shapes::{ShapeGeometry, annotation_page, narrow, text_body};
use super::{
    DEFAULT_COLOR, DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError, Selection, Written,
    display_quads, opacity_of, to_map,
};
use crate::session::Document;

/// Pages whose text one run keeps; beyond, it starts over.
const KEPT_PAGES: usize = 256;

/// Distance in points of the displayed page between the end of the old place of a markup
/// kept as a note and the middle of the note symbol (#221).
const NOTE_GAP: f32 = 9.0;

/// Place of a note kept from a markup without an old place on its page, in points of the
/// displayed page: near the top left corner (#221).
const NOTE_CORNER: f32 = 32.0;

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
    /// Orphaned; `version` is the version the document pointed to then, whose anchor
    /// gave its page (#221).
    Orphan {
        orphan: Orphan,
        stamp: String,
        version: Option<String>,
    },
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
pub(super) fn text_quote(annotation: &Annotation) -> Option<&TextQuoteSelector> {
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

/// The page a markup on text lay on before: of the anchor of the version the document
/// pointed to (`current`), else as its page selector names it (where it was created or
/// last placed), else of any anchor. Sorts `previous`, the anchors of the markup, with the
/// anchor of `current` first.
fn page_before(annotation: &Annotation, previous: &mut [Anchor], current: Option<&String>) -> u32 {
    previous.sort_by_key(|anchor| Some(&anchor.sha256) != current);
    previous
        .first()
        .filter(|anchor| Some(&anchor.sha256) == current)
        .map(|anchor| anchor.page)
        .or_else(|| annotation_page(annotation))
        .or_else(|| previous.first().map(|anchor| anchor.page))
        .unwrap_or(0)
}

/// `aa:geometry` of a note kept from a markup on a page with `frame` (#221): [`NOTE_GAP`]
/// points of the displayed page right of the displayed top right corner of `last`, the last
/// quadrilateral of its old place, so it stands right of the text also on a turned page;
/// without one [`NOTE_CORNER`] points from the displayed top left corner. Kept on the page.
fn note_point(last: Option<&[f64; 8]>, frame: &PageFrame) -> Geometry {
    last.map_or(
        ShapeGeometry::Point {
            x: NOTE_CORNER,
            y: NOTE_CORNER,
        },
        |quad| {
            // x2, y2: the displayed top right corner.
            let (x, y) = frame.to_display(narrow(quad[2]), narrow(quad[3]));
            ShapeGeometry::Point { x: x + NOTE_GAP, y }
        },
    )
    .to_pdf(frame)
}

/// The text of a note kept from a markup with the quote `exact` and the note `note`: the
/// quote as a Markdown block quote, then, after an empty line, the note (#221). Every line
/// break of the quote, also a lone `\r`, starts a line of the block quote.
fn quoted(exact: &str, note: Option<&str>) -> String {
    let quote = exact
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    match note.filter(|note| !note.trim().is_empty()) {
        Some(note) => format!("{quote}\n\n{note}"),
        None => quote,
    }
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

/// The version the document of `handle` pointed to, `stored` as its row names it: before
/// a choice for this file, the one it pointed to then (#164).
fn current_version(handle: &DocumentHandle, stored: Option<String>) -> Option<String> {
    handle
        .chosen
        .get()
        .and_then(|chosen| chosen.sha256.clone())
        .or(stored)
}

impl LibraryMarkups {
    /// The anchors of the document `doc` in all versions.
    fn anchors_of(&self, doc: ObjectId) -> Result<Vec<Anchor>, MarkupError> {
        Ok(self
            .store
            .anchors(doc)?
            .into_iter()
            .filter_map(|state| {
                let fields = state.fields()?;
                serde_json::from_value::<Anchor>(Value::Object(fields)).ok()
            })
            .collect())
    }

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
    /// without a markup on text never takes a new version, except one this device embedded
    /// and could not note then (#329).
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
        // Anchors of the version embedded into hold in this file (#48).
        let sha256 = handle.anchor_sha().to_owned();
        let row = self.store.document(doc)?;
        let current = current_version(handle, row.as_ref().map(|row| row.sha256.clone()));
        let anchors = self.anchors_of(doc)?;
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
                // No markup on text (any more, #221): nothing found for it counts.
                kept.remove(&id);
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
            // The page it lay on; the anchor of the version the document pointed to first.
            let start = page_before(&annotation, &mut previous, current.as_ref());
            let orphan = |suggestion| Placed::Orphan {
                orphan: orphan_of(&annotation, start, OrphanReason::NotFound, suggestion),
                stamp: stamp.clone(),
                version: current.clone(),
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
                Placed::Orphan {
                    orphan,
                    stamp,
                    version,
                } => {
                    result.orphans.push(orphan.clone());
                    kept.insert(
                        id,
                        Placed::Orphan {
                            orphan,
                            stamp,
                            version,
                        },
                    );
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
        } else if !read_only
            && handle.anchor_base.is_some()
            && !self.known_version(doc, &handle.facts.sha256)?
            && self.embed_device()?.this_device
        {
            // Embedded here, but the version could not be noted then (#329). Tried again with
            // the next opening if it fails; the markups are in place without it.
            let _ = self.take_version(handle, doc);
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
    /// to the file of `handle` and counts its version as known: `add` of the hash to `doc`,
    /// then `patch` of each with hash, size, pages, the path if it differs (in normalization
    /// form C) and the PDF id and fingerprint if the file has them. A library open
    /// read-only writes nothing. Also for a document the user chose for the file
    /// ([`LibraryMarkups::choose`], #164).
    pub(super) fn take_version(
        &self,
        handle: &DocumentHandle,
        doc: ObjectId,
    ) -> Result<(), MarkupError> {
        self.take_version_of(&handle.facts, doc)
    }

    /// [`Self::take_version`] with the facts of a version the app wrote itself, such as
    /// the file after embedding (#47).
    pub(super) fn take_version_of(
        &self,
        facts: &DocumentFacts,
        doc: ObjectId,
    ) -> Result<(), MarkupError> {
        let here = annotate_store::normalize_path(&facts.path);
        // Every live document of the group gets the facts, as a move in `recognize` gives
        // each the new path: no member keeps an old path or hash to be taken for a file later.
        // The version goes first: if a later line fails, the file is still known, and the
        // other facts stay those of the version before until the next one is taken.
        let mut added = Map::new();
        added.insert("value".into(), Value::from(facts.sha256.clone()));
        let mut changes = vec![(Op::Add, doc, added)];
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
        let sha256 = handle.anchor_sha();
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
        self.forget_orphan(sha256, id);
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: None,
        })
    }

    /// Drops what earlier runs found for `id` in the file version `sha256`.
    fn forget_orphan(&self, sha256: &str, id: ObjectId) {
        if let Some(kept) = self
            .reanchored
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(sha256)
        {
            kept.remove(&id);
        }
    }

    /// Keeps the orphaned markup on text `id` as a pop-up note (#221; data concept 5.2):
    /// one `patch` of the annotation in `document`, the open file of `handle`. Its kind
    /// becomes `note` (motivation `commenting`, the opacity of a note, without line width,
    /// font size and pencil; color and unknown style fields stay), its quote leaves the
    /// target and its page selector names the page it lay on ([`Orphan::page`], the last
    /// page of this version if this version has fewer pages). The note symbol stands
    /// [`NOTE_GAP`] points right of the top right corner of the last quadrilateral of its
    /// anchor on that page, else [`NOTE_CORNER`] points from the top left corner, kept on
    /// the page. Its note is the quote as a Markdown block quote, then the note it had; the
    /// first body with a text takes it, other bodies stay. Id, tags, author, creation time,
    /// `aa:pdf` and the anchors stay: the change holds in every version of the file. Taken
    /// back by [`Written::undo`], after which it is orphaned again.
    ///
    /// # Errors
    ///
    /// As [`LibraryMarkups::place_orphan`]; [`MarkupError::Invalid`] if the note would be
    /// too long, nothing written then.
    pub fn keep_orphan_as_note(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        id: ObjectId,
    ) -> Result<Written, MarkupError> {
        let DocumentStatus::Document(here) = handle.status() else {
            return Err(MarkupError::NotMarkable);
        };
        let (annotation, doc, fields) = self.annotation(id)?;
        let Some(quote) = text_quote(&annotation) else {
            return Err(MarkupError::UnknownMarkup);
        };
        if self.store.canonical(doc)? != here {
            return Err(MarkupError::UnknownMarkup);
        }
        // The page and version the list of orphans names: found before `reanchor` let the
        // document take this version, so the version it pointed to then counts, and its
        // anchor gives the place.
        let (listed, version) = match self.reanchored_in(handle.anchor_sha()).remove(&id) {
            Some(Placed::Orphan {
                orphan, version, ..
            }) => (Some(orphan.page), version),
            _ => (None, None),
        };
        let current = match version {
            Some(version) => Some(version),
            None => current_version(handle, self.store.document(here)?.map(|row| row.sha256)),
        };
        let mut previous: Vec<Anchor> = self
            .anchors_of(here)?
            .into_iter()
            .filter(|anchor| anchor.annotation == id)
            .collect();
        let before = page_before(&annotation, &mut previous, current.as_ref());
        let page = listed
            .unwrap_or(before)
            .min(document.page_count().saturating_sub(1));
        let frame = document.page_text(page)?.frame;
        let last = previous
            .iter()
            .find(|anchor| anchor.page == page)
            .and_then(|anchor| anchor.quads.last());

        let mut kept = annotation.clone();
        kept.motivation = Motivation::Commenting;
        kept.style = Style {
            kind: StyleKind::Note,
            color: annotation.style.color.clone(),
            opacity: Some(opacity_of(&StyleKind::Note)),
            width: None,
            font_size: None,
            tool: None,
            extra: annotation.style.extra.clone(),
        };
        kept.geometry = Some(note_point(last, &frame));
        let mut fragment = Some(Selector::Fragment(page_selector(page)));
        let mut selectors: Vec<Selector> = annotation
            .target
            .selector
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|selector| match selector {
                Selector::Fragment(_) => fragment.take(),
                Selector::TextQuote(_) => None,
                other => Some(other),
            })
            .collect();
        selectors.extend(fragment);
        kept.target.selector = Some(selectors);
        let mut bodies = annotation.body.clone().unwrap_or_default();
        match bodies.iter_mut().find(|body| body.value.is_some()) {
            Some(body) => body.value = Some(quoted(&quote.exact, body.value.as_deref())),
            None => bodies.push(text_body("text/markdown", &quoted(&quote.exact, None))),
        }
        kept.body = Some(bodies);
        kept.validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;

        let value = |value: Result<Value, serde_json::Error>| {
            value.map_err(|err| MarkupError::Invalid(err.to_string()))
        };
        let mut data = Map::new();
        data.insert(
            "motivation".into(),
            value(serde_json::to_value(&kept.motivation))?,
        );
        data.insert("aa:style".into(), Value::Object(to_map(&kept.style)?));
        data.insert(
            "aa:geometry".into(),
            value(serde_json::to_value(&kept.geometry))?,
        );
        data.insert("target".into(), value(serde_json::to_value(&kept.target))?);
        data.insert("body".into(), value(serde_json::to_value(&kept.body))?);
        let written = self.patch(id, doc, data, None, Some(&fields))?;
        self.forget_orphan(handle.anchor_sha(), id);
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use annotate_anchor::quads;
    use annotate_engine::{PageFrame, PageText, Rect, TextChar};
    use annotate_model::Geometry;

    use super::{NOTE_CORNER, NOTE_GAP, note_point, quoted};

    fn frame(rotation: u16) -> PageFrame {
        PageFrame {
            origin_x: 10.0,
            origin_y: 20.0,
            width: 600.0,
            height: 800.0,
            rotation,
        }
    }

    /// The last quadrilateral of a word from 100 to 200 on the displayed line 300 to 312.
    fn last_quad(frame: PageFrame) -> [f64; 8] {
        let text = PageText {
            chars: vec![TextChar {
                ch: 'x',
                bounds: Some(Rect {
                    left: 100.0,
                    top: 300.0,
                    right: 200.0,
                    bottom: 312.0,
                }),
                generated: false,
            }],
            frame,
        };
        quads(&text, 0, 1)[0]
    }

    #[test]
    fn a_kept_note_stands_right_of_its_text_on_every_rotation() {
        for rotation in [0, 90, 180, 270] {
            let frame = frame(rotation);
            let quad = last_quad(frame);
            let (x, y) = frame.to_pdf(200.0 + NOTE_GAP, 300.0);
            assert_eq!(
                note_point(Some(&quad), &frame),
                Geometry::point(f64::from(x), f64::from(y)),
                "rotation {rotation}"
            );
        }
        // Turned by 90 degrees, right on the displayed page is up in PDF space: not the
        // PDF x of the corner plus the gap.
        let turned = frame(90);
        let quad = last_quad(turned);
        assert_eq!(
            note_point(Some(&quad), &turned),
            Geometry::point(310.0, 229.0)
        );
        let (x, y) = frame(270).to_pdf(NOTE_CORNER, NOTE_CORNER);
        assert_eq!(
            note_point(None, &frame(270)),
            Geometry::point(f64::from(x), f64::from(y))
        );
    }

    #[test]
    fn every_line_break_of_a_quote_stays_in_the_block_quote() {
        assert_eq!(quoted("Ein Satz", None), "> Ein Satz");
        assert_eq!(quoted("Ein Satz", Some("  ")), "> Ein Satz");
        assert_eq!(
            quoted("eins\r\nzwei\rdrei\n\nvier", Some("Notiz")),
            "> eins\n> zwei\n> drei\n>\n> vier\n\nNotiz"
        );
    }
}
