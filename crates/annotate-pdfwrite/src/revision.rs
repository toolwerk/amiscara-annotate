//! Ids, replacement and taking back of embedding (#47, data concept 4 and 5.4,
//! `docs/einbetten.md`).
//!
//! Every update of [`embed_update`] gets a new info dictionary, a copy of the one before,
//! with the id of the document and a mark of the file it was appended to: SHA-256 and
//! length. [`inspect`] reads that mark back; it holds only while the file ends with that
//! very update, so [`cut_last`] can give back the file before it, byte for byte.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, text_string};
use sha2::{Digest, Sha256};

use crate::{
    EmbedAnnotation, EmbedUpdate, HASH_KEY, Removal, WriteError, append, item_hash, load, place,
    save, start_update,
};

/// Key of the document id in the info dictionary, `urn:uuid:<uuid>` (data concept 4).
pub const DOC_ID_KEY: &str = "AmiscaraDocID";

/// Key of the mark of an update in the info dictionary: `<sha256>:<length>` of the file
/// the update was appended to.
pub const PREV_KEY: &str = "AmiscaraPrev";

/// Key of the SHA-256 of the file without the updates of the app at its end.
pub const BASE_KEY: &str = "AmiscaraBase";

/// `/NM` of an annotation of the app starts with this.
const OWN_PREFIX: &str = "aa-";

/// Most fields of a form [`inspect`] looks at for a signature.
const MAX_FIELDS: usize = 10_000;

/// What [`inspect`] found in a PDF.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inspection {
    /// The PDF is signed: the catalog has `/Perms`, `/AcroForm /SigFlags` has bit 1, or a
    /// field `/FT /Sig` has a value.
    pub signed: bool,
    /// The PDF is encrypted, also with an empty password. Then nothing else is read if
    /// it cannot be opened without a password.
    pub encrypted: bool,
    /// `/AmiscaraDocID` of the info dictionary, if there is one.
    pub doc_id: Option<String>,
    /// Length of the file before its last update, if that update is one of the app and
    /// nothing was appended after it: the mark of the info dictionary names this length,
    /// the SHA-256 of the bytes up to it fits, and only one section follows.
    pub last_own: Option<usize>,
}

/// What `pdf` tells about signatures, encryption and updates of the app.
///
/// # Errors
///
/// [`WriteError::Parse`] for a PDF lopdf cannot read.
pub fn inspect(pdf: &[u8]) -> Result<Inspection, WriteError> {
    match Document::load_mem(pdf) {
        Ok(doc) => Ok(inspect_doc(&doc, pdf)),
        Err(lopdf::Error::Decryption(_) | lopdf::Error::InvalidPassword) => Ok(Inspection {
            encrypted: true,
            ..Inspection::default()
        }),
        Err(err) => Err(WriteError::Parse(err.to_string())),
    }
}

/// `pdf` without its last update, if that is one of the app with nothing after it
/// ([`Inspection::last_own`]); the bytes before it unchanged.
#[must_use]
pub fn cut_last(pdf: &[u8]) -> Option<Vec<u8>> {
    let len = inspect(pdf).ok()?.last_own?;
    pdf.get(..len).map(<[u8]>::to_vec)
}

/// What [`embed_update`] and [`remove_own`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updated {
    /// The new file; `pdf` as it was if nothing changed.
    pub pdf: Vec<u8>,
    /// Annotations appended.
    pub written: usize,
    /// Annotations taken out of `/Annots`, pop-ups included.
    pub removed: usize,
}

/// `pdf` with `update` appended as one incremental update:
///
/// - an item that stands in the file as it would be written stays where it is: one
///   annotation on its page with its `/NM` and the same `/AmiscaraHash`, a hash of
///   everything the item holds; it is neither taken out nor appended again;
/// - out of `/Annots` of each page go the other annotations of the app embedded before
///   (`/NM` starting with `aa-`), if `/AmiscaraDocID` of the file is `update.doc_id`, and
///   those of `update.remove`, each with the pop-ups that belong to it;
/// - then the other `update.items` are appended as [`crate::append_annotations`] does;
/// - the trailer names a new info dictionary, a copy of the one before, with
///   `/AmiscaraDocID`, `/AmiscaraPrev` (`<sha256>:<length>` of `pdf`) and `/AmiscaraBase`
///   (SHA-256 of `pdf`, or the base `pdf` names if it ends with an update of the app).
///
/// With nothing to remove and nothing to append `pdf` comes back as it is.
///
/// # Errors
///
/// As [`crate::append_annotations`], also [`WriteError::PageMissing`] for a removal on a
/// page the PDF does not have, and [`WriteError::Mismatch`] if the entry a removal names
/// has another `/NM`. Nothing is written then.
pub fn embed_update(pdf: &[u8], update: &EmbedUpdate) -> Result<Updated, WriteError> {
    write(pdf, &update.items, &update.remove, &update.doc_id, true)
}

/// `pdf` without the annotations of the app, in one more update; only if
/// `/AmiscaraDocID` of the file is `doc_id`. The update keeps the id but carries no mark,
/// so it is no update that [`cut_last`] could take back. Without an annotation of the app
/// `pdf` comes back as it is.
///
/// # Errors
///
/// As [`embed_update`].
pub fn remove_own(pdf: &[u8], doc_id: &str) -> Result<Updated, WriteError> {
    write(pdf, &[], &[], doc_id, false)
}

fn write(
    pdf: &[u8],
    items: &[EmbedAnnotation],
    remove: &[Removal],
    doc_id: &str,
    mark: bool,
) -> Result<Updated, WriteError> {
    let mut doc = load(pdf)?;
    let mut placed = place(&doc, items)?;
    let prev = doc.get_prev_documents();
    let found = inspect_doc(prev, pdf);
    let own = found.doc_id.as_deref() == Some(doc_id);
    let mut kept = HashSet::new();
    placed.retain(|(item, page_id, _)| match standing(prev, item, *page_id) {
        Some(index) => {
            kept.insert((*page_id, index));
            false
        }
        None => true,
    });
    let drops = dropped(prev, remove, own, &kept)?;
    let removed = drops.values().map(BTreeSet::len).sum();
    let written = placed.len();
    if written == 0 && removed == 0 {
        return Ok(Updated {
            pdf: pdf.to_vec(),
            written,
            removed,
        });
    }
    let base = info_text(prev, BASE_KEY);
    start_update(&mut doc);
    for (page_id, indexes) in &drops {
        take_out(&mut doc, *page_id, indexes).map_err(|err| WriteError::Save(err.to_string()))?;
    }
    append(&mut doc, placed)?;
    let mut info = info_dict(doc.get_prev_documents())
        .cloned()
        .unwrap_or_default();
    info.set(DOC_ID_KEY, text_string(doc_id));
    if mark {
        let sha = sha256_hex(pdf);
        let base = match (found.last_own, base) {
            (Some(_), Some(base)) => base,
            _ => sha.clone(),
        };
        info.set(PREV_KEY, text_string(&format!("{sha}:{}", pdf.len())));
        info.set(BASE_KEY, text_string(&base));
    } else {
        info.remove(PREV_KEY.as_bytes());
        info.remove(BASE_KEY.as_bytes());
    }
    let info = doc.new_document.add_object(info);
    doc.new_document.trailer.set("Info", info);
    Ok(Updated {
        pdf: save(&mut doc, pdf.len())?,
        written,
        removed,
    })
}

/// Index in `/Annots` of the page of `item` as written before: the one annotation there
/// with its `/NM`, carrying the hash of `item`.
fn standing(doc: &Document, item: &EmbedAnnotation, page_id: ObjectId) -> Option<usize> {
    let entries = annots(doc, page_id);
    let mut named = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| nm_of(doc, entry).as_deref() == Some(item.nm.as_str()));
    let (index, entry) = named.next()?;
    if named.next().is_some() {
        return None;
    }
    let hash = text_of(doc, dict(doc, entry)?.get(HASH_KEY.as_bytes()).ok()?)?;
    (hash == item_hash(item)).then_some(index)
}

fn inspect_doc(doc: &Document, pdf: &[u8]) -> Inspection {
    Inspection {
        signed: signed(doc),
        encrypted: doc.is_encrypted() || doc.was_encrypted(),
        doc_id: info_text(doc, DOC_ID_KEY),
        last_own: info_text(doc, PREV_KEY).and_then(|mark| last_own(pdf, &mark)),
    }
}

/// The length `mark` names, if the bytes up to it have its SHA-256 and one section
/// follows: an update appended after the one of the app has a `startxref` of its own.
fn last_own(pdf: &[u8], mark: &str) -> Option<usize> {
    let (sha, len) = mark.trim().rsplit_once(':')?;
    let len: usize = len.parse().ok()?;
    let (before, after) = (pdf.get(..len)?, pdf.get(len..)?);
    (sha256_hex(before) == sha.to_ascii_lowercase() && count(after, b"startxref") == 1)
        .then_some(len)
}

fn count(bytes: &[u8], word: &[u8]) -> usize {
    bytes
        .windows(word.len())
        .filter(|part| *part == word)
        .count()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn info_dict(doc: &Document) -> Option<&Dictionary> {
    let info = doc.trailer.get(b"Info").ok()?;
    doc.dereference(info).ok()?.1.as_dict().ok()
}

/// A text of the info dictionary, trimmed; `None` if missing or empty.
fn info_text(doc: &Document, key: &str) -> Option<String> {
    let value = info_dict(doc)?.get(key.as_bytes()).ok()?;
    text_of(doc, value)
}

fn text_of(doc: &Document, value: &Object) -> Option<String> {
    let (_, value) = doc.dereference(value).ok()?;
    let text = lopdf::decode_text_string(value).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn dict<'a>(doc: &'a Document, value: &'a Object) -> Option<&'a Dictionary> {
    doc.dereference(value).ok()?.1.as_dict().ok()
}

/// Whether the PDF is signed (see [`Inspection::signed`]).
fn signed(doc: &Document) -> bool {
    let Ok(catalog) = doc.catalog() else {
        return false;
    };
    if catalog
        .get(b"Perms")
        .ok()
        .and_then(|perms| dict(doc, perms))
        .is_some_and(|perms| !perms.is_empty())
    {
        return true;
    }
    let Some(form) = catalog
        .get(b"AcroForm")
        .ok()
        .and_then(|form| dict(doc, form))
    else {
        return false;
    };
    let flags = form
        .get(b"SigFlags")
        .ok()
        .and_then(|flags| doc.dereference(flags).ok())
        .and_then(|(_, flags)| flags.as_i64().ok())
        .unwrap_or(0);
    if flags & 1 != 0 {
        return true;
    }
    // Fields and their kids; a kid inherits `/FT`.
    let mut stack: Vec<(&Object, bool)> = form
        .get(b"Fields")
        .ok()
        .and_then(|fields| doc.dereference(fields).ok())
        .and_then(|(_, fields)| fields.as_array().ok())
        .map(|fields| fields.iter().map(|field| (field, false)).collect())
        .unwrap_or_default();
    let mut seen = HashSet::new();
    let mut visits = 0;
    while let Some((value, inherited)) = stack.pop() {
        visits += 1;
        if visits > MAX_FIELDS {
            break;
        }
        if let Object::Reference(id) = value
            && !seen.insert(*id)
        {
            continue;
        }
        let Some(field) = dict(doc, value) else {
            continue;
        };
        let sig = match field.get(b"FT").and_then(Object::as_name) {
            Ok(name) => name == b"Sig",
            Err(_) => inherited,
        };
        if sig
            && field
                .get(b"V")
                .is_ok_and(|v| !matches!(doc.dereference(v), Ok((_, Object::Null)) | Err(_)))
        {
            return true;
        }
        if let Ok(kids) = field
            .get(b"Kids")
            .and_then(|kids| doc.dereference(kids))
            .and_then(|(_, kids)| kids.as_array())
        {
            stack.extend(kids.iter().map(|kid| (kid, sig)));
        }
    }
    false
}

/// The entries of `/Annots` of the page `page_id`.
fn annots(doc: &Document, page_id: ObjectId) -> Vec<Object> {
    doc.get_dictionary(page_id)
        .ok()
        .and_then(|page| page.get(b"Annots").ok())
        .and_then(|annots| doc.dereference(annots).ok())
        .and_then(|(_, annots)| annots.as_array().ok())
        .cloned()
        .unwrap_or_default()
}

fn nm_of(doc: &Document, entry: &Object) -> Option<String> {
    text_of(doc, dict(doc, entry)?.get(b"NM").ok()?)
}

/// Indexes in `/Annots` to take out, by page: the removals, checked against their `/NM`,
/// with `own` every annotation of the app, and the pop-ups of all of them.
fn dropped(
    doc: &Document,
    remove: &[Removal],
    own: bool,
    kept: &HashSet<(ObjectId, usize)>,
) -> Result<BTreeMap<ObjectId, BTreeSet<usize>>, WriteError> {
    let pages = doc.get_pages();
    let mut by_page: BTreeMap<u32, Vec<&Removal>> = BTreeMap::new();
    for removal in remove {
        by_page.entry(removal.page).or_default().push(removal);
    }
    let mut out = BTreeMap::new();
    for (number, page_id) in &pages {
        let page = number.saturating_sub(1);
        let removals = by_page.remove(&page).unwrap_or_default();
        if removals.is_empty() && !own {
            continue;
        }
        let entries = annots(doc, *page_id);
        let mut drop = BTreeSet::new();
        for removal in removals {
            let index = removal.index as usize;
            let entry = entries.get(index).ok_or(WriteError::Mismatch {
                page,
                index: removal.index,
            })?;
            let wanted = removal
                .nm
                .as_deref()
                .map(str::trim)
                .filter(|nm| !nm.is_empty());
            if nm_of(doc, entry).as_deref() != wanted {
                return Err(WriteError::Mismatch {
                    page,
                    index: removal.index,
                });
            }
            drop.insert(index);
        }
        if own {
            for (index, entry) in entries.iter().enumerate() {
                if nm_of(doc, entry).is_some_and(|nm| nm.starts_with(OWN_PREFIX)) {
                    drop.insert(index);
                }
            }
        }
        drop.retain(|index| !kept.contains(&(*page_id, *index)));
        if drop.is_empty() {
            continue;
        }
        let parents: HashSet<ObjectId> = drop
            .iter()
            .filter_map(|index| entries.get(*index)?.as_reference().ok())
            .collect();
        for (index, entry) in entries.iter().enumerate() {
            let is_popup = dict(doc, entry).is_some_and(|annotation| {
                annotation.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Popup")
                    && annotation
                        .get(b"Parent")
                        .and_then(Object::as_reference)
                        .is_ok_and(|parent| parents.contains(&parent))
            });
            if is_popup {
                drop.insert(index);
            }
        }
        out.insert(*page_id, drop);
    }
    if let Some(page) = by_page.into_keys().next() {
        return Err(WriteError::PageMissing(page));
    }
    Ok(out)
}

/// Takes the entries at `indexes` out of `/Annots` of the page, in the page or in the
/// array it refers to.
fn take_out(
    doc: &mut IncrementalDocument,
    page_id: ObjectId,
    indexes: &BTreeSet<usize>,
) -> lopdf::Result<()> {
    let keep = |array: &mut Vec<Object>| {
        let mut index = 0;
        array.retain(|_| {
            let kept = !indexes.contains(&index);
            index += 1;
            kept
        });
    };
    doc.opt_clone_object_to_new_document(page_id)?;
    let annots = doc
        .new_document
        .get_object(page_id)?
        .as_dict()?
        .get(b"Annots")?
        .clone();
    match annots {
        Object::Reference(array) => {
            doc.opt_clone_object_to_new_document(array)?;
            keep(doc.new_document.get_object_mut(array)?.as_array_mut()?);
        }
        _ => keep(
            doc.new_document
                .get_object_mut(page_id)?
                .as_dict_mut()?
                .get_mut(b"Annots")?
                .as_array_mut()?,
        ),
    }
    Ok(())
}
