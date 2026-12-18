//! Embedding (data concept 5.4, `docs/einbetten.md`): annotations of the app as PDF
//! annotations with an appearance of their own, appended to a PDF as an incremental update,
//! so other programs show them as the app does.
//!
//! [`append_annotations`] and [`embed_update`] keep the bytes of the PDF as they are and
//! append the new objects, the changed pages, a cross-reference section and a trailer.
//! [`embed_update`] also removes the annotations the caller names (among them those of the
//! app embedded before, which the caller looks up), leaves those that stand in the file as it
//! would write them and marks the update in the info dictionary, so it can be taken back ([`inspect`], [`cut_last`], [`remove_own`]). The crate knows no engine,
//! model or store: the caller passes every annotation in PDF page space (points of the
//! unrotated page, origin bottom left, y growing upwards), as [`EmbedAnnotation`].

use std::fmt;

use lopdf::{Dictionary, IncrementalDocument, Object, ObjectId, Stream, dictionary};

mod appearance;
mod ink;
mod revision;
mod text;

pub use revision::{
    BASE_KEY, DOC_ID_KEY, Inspection, PREV_KEY, Updated, cut_last, embed_update, inspect, own_base,
    remove_own,
};

/// Key of the hash of everything an annotation of the app was written from, in its
/// dictionary: an embedding finds there whether it stands in the file as it would write it.
pub const HASH_KEY: &str = "AmiscaraHash";

/// Version of the appearance streams; a change of them that should reach annotations
/// embedded before raises it, so [`item_hash`] no longer fits.
const APPEARANCE_VERSION: u32 = 1;

/// The hash of `item` for [`HASH_KEY`] on a page turned by `rotation`: the first 32 hex
/// digits of the SHA-256 of all its fields, the rotation and [`APPEARANCE_VERSION`].
///
/// The fields go in as their `Debug` text: renaming or adding a field of
/// [`EmbedAnnotation`] or one of its inner types changes every hash, so the next embedding
/// writes every annotation anew once. That is harmless (nothing doubles), but such a change
/// should be made knowingly, as a raise of [`APPEARANCE_VERSION`].
pub(crate) fn item_hash(item: &EmbedAnnotation, rotation: u16) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("{APPEARANCE_VERSION}|{rotation}|{item:?}").as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
use text::{markdown_plain, markdown_rich};

/// One annotation of the PDF to take out of `/Annots`, as the engine lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    /// Page index from 0.
    pub page: u32,
    /// Index in `/Annots` of the page, as the engine counts it.
    pub index: u32,
    /// `/NM` as the engine read it; `None` or empty for an annotation without one. The
    /// entry at `index` must carry the same, else nothing is written
    /// ([`WriteError::Mismatch`]).
    pub nm: Option<String>,
    /// `/Subtype` as the engine read it, such as `Square`; checked as `nm`.
    pub subtype: String,
}

/// What [`embed_update`] writes in one incremental update.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EmbedUpdate {
    /// Annotations to append.
    pub items: Vec<EmbedAnnotation>,
    /// Annotations to take out of `/Annots`, those of the app embedded before included:
    /// [`embed_update`] removes nothing the caller does not name here.
    pub remove: Vec<Removal>,
    /// Id of the document, `urn:uuid:<uuid>`, for `/AmiscaraDocID`.
    pub doc_id: String,
}

/// One annotation to embed. Its fields, and those of its inner types, make up
/// [`item_hash`]: a change of them writes embedded annotations anew.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbedAnnotation {
    /// Page index from 0.
    pub page: u32,
    /// `/NM`, the name of the annotation.
    pub nm: String,
    /// `/T`, the name of the author.
    pub author: Option<String>,
    /// Time of the last change as written in the data (`yyyy-mm-ddThh:mm:ssZ`), `/M`; a
    /// time in another form is left out.
    pub modified: Option<String>,
    /// Color `/C`, red, green and blue from 0 to 1.
    pub color: [f64; 3],
    /// Opacity from 0 to 1, `/CA`.
    pub opacity: f64,
    /// The note in Markdown, `/Contents` as plain text and `/RC` as rich text; for a text
    /// box its text as plain text, `/Contents` only.
    pub contents: Option<String>,
    /// `/Subj`, such as the mark of an annotation from an accepted suggestion.
    pub subject: Option<String>,
    /// Kind and place.
    pub shape: EmbedShape,
}

/// Markup on text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMarkup {
    Highlight,
    Underline,
    StrikeOut,
    Squiggly,
}

/// Kind of pencil of ink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InkPen {
    /// Round tip.
    Pen,
    /// Flat tip, turned with the pencil.
    Marker,
    /// Tip turned with the pencil.
    Fountain,
}

/// One point of a stroke.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmbedPoint {
    pub x: f64,
    pub y: f64,
    /// Share of the width of the stroke at this point, from 0 to 1.
    pub pressure: f64,
    /// Direction of the pencil in radians, counter-clockwise from the x axis of the page;
    /// 0 without a tilt.
    pub azimuth: f64,
}

/// One stroke of ink.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbedStroke {
    pub points: Vec<EmbedPoint>,
    /// Largest visible width of the line in points (data concept 5.3).
    pub width: f64,
    /// Largest height of a flat tip in points; the width for a round tip.
    pub height: f64,
}

/// Kind and place of an annotation in PDF page space.
#[derive(Debug, Clone, PartialEq)]
pub enum EmbedShape {
    /// Markup on text: quadrilaterals `[x1, y1, ..., x4, y4]`, corners top left, top right,
    /// bottom left and bottom right as the text runs (as `/QuadPoints`).
    Markup {
        kind: TextMarkup,
        quads: Vec<[f64; 8]>,
    },
    /// Pop-up note: the middle of its symbol.
    Note { x: f64, y: f64 },
    /// Text box `[x1, y1, x2, y2]` with its font size; the text is
    /// [`EmbedAnnotation::contents`].
    TextBox { rect: [f64; 4], font_size: f64 },
    /// Rectangle or ellipse in `rect` `[x1, y1, x2, y2]`, line width `width`.
    Rect {
        rect: [f64; 4],
        width: f64,
        ellipse: bool,
    },
    /// Line or arrow from `[x1, y1]` to `[x2, y2]` (the head of an arrow).
    Line {
        line: [f64; 4],
        width: f64,
        arrow: bool,
    },
    /// Ink.
    Ink {
        strokes: Vec<EmbedStroke>,
        pen: InkPen,
    },
}

/// Why the PDF could not get the annotations. Nothing is returned in part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// The PDF cannot be read.
    Parse(String),
    /// The PDF is encrypted, also with an empty password (only restrictions of use).
    Encrypted,
    /// The PDF has no page with this index from 0.
    PageMissing(u32),
    /// The update could not be written.
    Save(String),
    /// The cross-reference of the PDF is broken, or bytes stand before its header: an
    /// update appended to it would not be found by other readers.
    Damaged,
    /// The entry at this index in `/Annots` of the page (from 0) is not the annotation to
    /// remove ([`Removal`]): another `/NM` or `/Subtype`, or no entry.
    Mismatch { page: u32, index: u32 },
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(detail) => write!(f, "the PDF cannot be read: {detail}"),
            Self::Encrypted => f.write_str("the PDF is encrypted"),
            Self::PageMissing(page) => write!(f, "the PDF has no page {page}"),
            Self::Save(detail) => write!(f, "the update cannot be written: {detail}"),
            Self::Damaged => f.write_str("the PDF is damaged"),
            Self::Mismatch { page, index } => write!(
                f,
                "annotation {index} on page {page} is not the one to remove"
            ),
        }
    }
}

impl std::error::Error for WriteError {}

/// `pdf` with `items` appended as an incremental update: the bytes of `pdf` unchanged,
/// then the annotations with their appearance and the pages that list them. An empty list
/// returns `pdf` as it is. Nothing is replaced or marked; [`embed_update`] does that.
///
/// # Errors
///
/// [`WriteError::Parse`] for a PDF lopdf cannot read, [`WriteError::Encrypted`] for an
/// encrypted one, [`WriteError::PageMissing`] for an annotation on a page the PDF does not
/// have (checked before anything is built), [`WriteError::Save`] if writing fails.
pub fn append_annotations(pdf: &[u8], items: &[EmbedAnnotation]) -> Result<Vec<u8>, WriteError> {
    if items.is_empty() {
        return Ok(pdf.to_vec());
    }
    let mut doc = load(pdf)?;
    let placed = place(&doc, items)?;
    start_update(&mut doc);
    append(&mut doc, placed)?;
    save(&mut doc, pdf.len())
}

/// `pdf` read for an update; encrypted files are refused.
fn load(pdf: &[u8]) -> Result<IncrementalDocument, WriteError> {
    let doc: IncrementalDocument = pdf.try_into().map_err(|err| match err {
        lopdf::Error::Decryption(_) | lopdf::Error::InvalidPassword => WriteError::Encrypted,
        err => WriteError::Parse(err.to_string()),
    })?;
    let prev = doc.get_prev_documents();
    if prev.is_encrypted() || prev.was_encrypted() {
        return Err(WriteError::Encrypted);
    }
    Ok(doc)
}

/// Each of `items` with its page and the rotation of that page; checked before anything
/// is built.
fn place<'a>(
    doc: &IncrementalDocument,
    items: &'a [EmbedAnnotation],
) -> Result<Vec<(&'a EmbedAnnotation, ObjectId, u16)>, WriteError> {
    let prev = doc.get_prev_documents();
    let pages = prev.get_pages();
    let mut placed = Vec::with_capacity(items.len());
    for item in items {
        let page_id = item
            .page
            .checked_add(1)
            .and_then(|number| pages.get(&number))
            .copied()
            .ok_or(WriteError::PageMissing(item.page))?;
        placed.push((item, page_id, page_rotation(prev, page_id)));
    }
    Ok(placed)
}

fn start_update(doc: &mut IncrementalDocument) {
    doc.new_document.version = doc.get_prev_documents().version.clone();
    // A hybrid file names its cross-reference stream in the trailer; the trailer of the
    // previous section still does, so the update names only its own table.
    doc.new_document.trailer.remove(b"XRefStm");
}

fn append(
    doc: &mut IncrementalDocument,
    placed: Vec<(&EmbedAnnotation, ObjectId, u16)>,
) -> Result<(), WriteError> {
    for (item, page_id, rotation) in placed {
        let annotation = annotation_object(doc, item, page_id, rotation)?;
        let id = doc.new_document.add_object(annotation);
        push_annotation(doc, page_id, id).map_err(|err| WriteError::Save(err.to_string()))?;
    }
    Ok(())
}

fn save(doc: &mut IncrementalDocument, len: usize) -> Result<Vec<u8>, WriteError> {
    let mut out = Vec::with_capacity(len + 4096);
    doc.save_to(&mut out)
        .map_err(|err| WriteError::Save(err.to_string()))?;
    Ok(out)
}

/// Rotation of the page in degrees, 0, 90, 180 or 270: `/Rotate`, also inherited from the
/// page tree; any other value counts as 0.
fn page_rotation(doc: &lopdf::Document, page: ObjectId) -> u16 {
    let mut node = doc.get_dictionary(page).ok();
    // A page tree deeper than this is broken; its pages count as upright.
    for _ in 0..64 {
        let Some(dict) = node else { break };
        if let Ok(value) = dict.get(b"Rotate") {
            let degrees = match doc.dereference(value) {
                Ok((_, Object::Integer(value))) => *value,
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "rounded, and checked against the four values below"
                )]
                Ok((_, Object::Real(value))) if value.is_finite() => value.round() as i64,
                _ => 0,
            };
            return match degrees.rem_euclid(360) {
                90 => 90,
                180 => 180,
                270 => 270,
                _ => 0,
            };
        }
        node = dict
            .get(b"Parent")
            .and_then(Object::as_reference)
            .and_then(|parent| doc.get_dictionary(parent))
            .ok();
    }
    0
}

fn reals(values: &[f64]) -> Object {
    Object::Array(
        values
            .iter()
            .map(|value| Object::Real(round(*value)))
            .collect(),
    )
}

/// Rounded to 1/1000, as PDF numbers need no more.
fn round(value: f64) -> f64 {
    if value.is_finite() {
        (value * 1000.0).round() / 1000.0
    } else {
        0.0
    }
}

/// The annotation dictionary of `item` on the page `page_id` turned by `rotation`, with
/// its appearance stream added to `doc`.
fn annotation_object(
    doc: &mut IncrementalDocument,
    item: &EmbedAnnotation,
    page_id: ObjectId,
    rotation: u16,
) -> Result<Dictionary, WriteError> {
    let built = appearance::build(item, rotation);
    let mut form = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "BBox" => reals(&built.bbox),
        "Resources" => built.resources,
    };
    if let Some(matrix) = built.matrix {
        form.set("Matrix", reals(&matrix));
    }
    let mut stream = Stream::new(form, built.content.into_bytes());
    stream
        .compress()
        .map_err(|err| WriteError::Save(err.to_string()))?;
    let ap = doc.new_document.add_object(stream);
    let opacity = item.opacity.clamp(0.0, 1.0);
    let mut annotation = dictionary! {
        "Type" => "Annot",
        "Subtype" => built.subtype,
        "Rect" => reals(&built.rect),
        "NM" => text::text_string(&item.nm),
        // Print; a note also no zoom and no rotation, as a viewer treats it anyway.
        "F" => if built.subtype == "Text" { 28 } else { 4 },
        "P" => page_id,
        "C" => reals(&item.color.map(|c| c.clamp(0.0, 1.0))),
        "CA" => Object::Real(round(opacity)),
        "AP" => dictionary! { "N" => ap },
        HASH_KEY => Object::string_literal(item_hash(item, rotation)),
    };
    if let Some(author) = item
        .author
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        annotation.set("T", text::text_string(author));
    }
    let (contents, time) = written_text(item);
    if let Some(time) = time {
        annotation.set("M", Object::string_literal(time));
    }
    if let Some(subject) = item.subject.as_deref().filter(|s| !s.is_empty()) {
        annotation.set("Subj", text::text_string(subject));
    }
    if let Some(contents) = contents {
        annotation.set("Contents", text::text_string(&contents));
        if let (false, Some(markdown)) = (
            matches!(item.shape, EmbedShape::TextBox { .. }),
            item.contents.as_deref(),
        ) {
            annotation.set("RC", text::text_string(&markdown_rich(markdown)));
        }
    }
    for (key, value) in built.fields {
        annotation.set(key, value);
    }
    Ok(annotation)
}

/// `/Contents` and `/M` as [`annotation_object`] writes them for `item`: a text box its
/// text, any other kind its note as plain text; `None` for none.
pub(crate) fn written_text(item: &EmbedAnnotation) -> (Option<String>, Option<String>) {
    let contents = match (&item.shape, item.contents.as_deref()) {
        (EmbedShape::TextBox { .. }, Some(contents)) if !contents.trim().is_empty() => {
            Some(contents.to_owned())
        }
        (EmbedShape::TextBox { .. }, _) | (_, None) => None,
        (_, Some(markdown)) => Some(markdown_plain(markdown)).filter(|plain| !plain.is_empty()),
    };
    (contents, item.modified.as_deref().and_then(text::pdf_date))
}

/// Appends `annotation` to `/Annots` of the page: an array in the page, one it refers to,
/// or a new one.
fn push_annotation(
    doc: &mut IncrementalDocument,
    page_id: ObjectId,
    annotation: ObjectId,
) -> lopdf::Result<()> {
    doc.opt_clone_object_to_new_document(page_id)?;
    let annots = doc
        .new_document
        .get_object(page_id)?
        .as_dict()?
        .get(b"Annots")
        .ok()
        .cloned();
    match annots {
        Some(Object::Reference(array))
            if doc.opt_clone_object_to_new_document(array).is_ok()
                && matches!(doc.new_document.get_object(array), Ok(Object::Array(_))) =>
        {
            doc.new_document
                .get_object_mut(array)?
                .as_array_mut()?
                .push(annotation.into());
        }
        Some(Object::Array(_)) => {
            doc.new_document
                .get_object_mut(page_id)?
                .as_dict_mut()?
                .get_mut(b"Annots")?
                .as_array_mut()?
                .push(annotation.into());
        }
        // None, or a reference to nothing or to no array: the page gets an array of its own.
        _ => {
            doc.new_document
                .get_object_mut(page_id)?
                .as_dict_mut()?
                .set("Annots", vec![Object::from(annotation)]);
        }
    }
    Ok(())
}
