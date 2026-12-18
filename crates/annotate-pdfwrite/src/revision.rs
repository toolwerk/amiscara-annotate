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
    save, start_update, written_text,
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
    /// field `/FT /Sig` has a value (both inherited from a parent field as well). In doubt
    /// it counts as signed: an entry of these that cannot be read, or a form with more
    /// fields than can be looked through. A field that is missing from the file counts as
    /// null, as the PDF standard reads it.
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
/// - out of `/Annots` go the annotations of `update.remove` (the caller names the
///   annotations of the app embedded before as well), each with the pop-ups that belong
///   to it;
/// - then the other `update.items` are appended as [`crate::append_annotations`] does;
/// - the trailer names a new info dictionary, a copy of the one before, with
///   `/AmiscaraDocID`, `/AmiscaraPrev` (`<sha256>:<length>` of `pdf`) and `/AmiscaraBase`
///   (SHA-256 of `pdf`, or the base `pdf` names if it ends with an update of the app).
///
/// With nothing to remove and nothing to append `pdf` comes back as it is.
///
/// # Errors
///
/// As [`crate::append_annotations`], also [`WriteError::Damaged`] for a PDF whose
/// cross-reference lopdf had to rebuild or with bytes before its header,
/// [`WriteError::PageMissing`] for a removal on a
/// page the PDF does not have, and [`WriteError::Mismatch`] if the entry a removal names
/// has another `/NM` or `/Subtype`. Nothing is written then.
pub fn embed_update(pdf: &[u8], update: &EmbedUpdate) -> Result<Updated, WriteError> {
    write(pdf, &update.items, &update.remove, &update.doc_id, None)
}

/// `pdf` without the annotations of the app, in one more update: each whose `/NM` starts
/// with `aa-` and that `own` takes as one of the document, only if `/AmiscaraDocID` of the
/// file is `doc_id`. Annotations of the app from another library, whose id the file took
/// over, stay. The update keeps the id but carries no mark, so it is no update that
/// [`cut_last`] could take back. Without such an annotation `pdf` comes back as it is.
///
/// # Errors
///
/// As [`embed_update`].
pub fn remove_own(
    pdf: &[u8],
    doc_id: &str,
    own: &dyn Fn(&str) -> bool,
) -> Result<Updated, WriteError> {
    write(pdf, &[], &[], doc_id, Some(own))
}

fn write(
    pdf: &[u8],
    items: &[EmbedAnnotation],
    remove: &[Removal],
    doc_id: &str,
    own: Option<&dyn Fn(&str) -> bool>,
) -> Result<Updated, WriteError> {
    let mark = own.is_none();
    let mut doc = load(pdf)?;
    if doc.get_prev_documents().xref_start == 0 || !pdf.starts_with(b"%PDF-") {
        return Err(WriteError::Damaged);
    }
    let mut placed = place(&doc, items)?;
    let prev = doc.get_prev_documents();
    let found = inspect_doc(prev, pdf);
    let own = own.filter(|_| found.doc_id.as_deref() == Some(doc_id));
    let mut kept = HashSet::new();
    placed.retain(
        |(item, page_id, rotation)| match standing(prev, item, *page_id, *rotation) {
            Some(index) => {
                kept.insert((holder(prev, *page_id), index));
                false
            }
            None => true,
        },
    );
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
    for (holder, indexes) in &drops {
        take_out(&mut doc, *holder, indexes).map_err(|err| WriteError::Save(err.to_string()))?;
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
/// with its `/NM`, carrying the hash of `item` on a page turned by `rotation`.
fn standing(
    doc: &Document,
    item: &EmbedAnnotation,
    page_id: ObjectId,
    rotation: u16,
) -> Option<usize> {
    let entries = annots(doc, page_id);
    let mut named = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| nm_of(doc, entry).as_deref() == Some(item.nm.as_str()));
    let (index, entry) = named.next()?;
    if named.next().is_some() {
        return None;
    }
    let annotation = dict(doc, entry)?;
    let hash = text_of(doc, annotation.get(HASH_KEY.as_bytes()).ok()?)?;
    // Changed by another program since, which kept the hash: written anew.
    let text = |key: &[u8]| {
        annotation
            .get(key)
            .ok()
            .and_then(|value| text_of(doc, value))
    };
    let (contents, time) = written_text(item);
    let trimmed = |value: Option<String>| {
        value
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    (hash == item_hash(item, rotation)
        && text(b"Contents") == trimmed(contents)
        && text(b"M") == trimmed(time))
    .then_some(index)
}

fn inspect_doc(doc: &Document, pdf: &[u8]) -> Inspection {
    Inspection {
        signed: signed(doc),
        encrypted: doc.is_encrypted() || doc.was_encrypted(),
        doc_id: info_text(doc, DOC_ID_KEY),
        last_own: info_text(doc, PREV_KEY).and_then(|mark| last_own(doc.xref_start, pdf, &mark)),
    }
}

/// `base`, the value of `/AmiscaraBase`, if `pdf` is that base with nothing but updates of
/// the app appended (#48): the file still ends with the update whose mark `/AmiscaraPrev`
/// is `mark`, checked as for [`Inspection::last_own`], and the bytes up to a length one of
/// the marks of the file names have exactly the SHA-256 `base`. So a file whose marks only
/// claim a known base is no own version of it. Without loading the file with lopdf: the
/// last cross-reference section is the one the last `startxref` names, the marks are read
/// as the literal strings the app writes, and the file is hashed once. `None` if the mark
/// does not hold, no length fits or `base` is no SHA-256 in hex digits.
#[must_use]
pub fn own_base(pdf: &[u8], mark: &str, base: &str) -> Option<String> {
    let base = base.trim().to_ascii_lowercase();
    if base.len() != 64 || !base.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let tail = pdf.get(pdf.len().saturating_sub(1024)..)?;
    let start = number_after(tail, b"startxref", true)?;
    let last = last_own(start, pdf, mark)?;
    // The lengths before each own update; the last one is checked above.
    let mut lengths: Vec<usize> = marked_lengths(pdf)
        .into_iter()
        .filter(|&len| len <= last)
        .collect();
    lengths.push(last);
    lengths.sort_unstable();
    lengths.dedup();
    let mut hasher = Sha256::new();
    let mut hashed = 0;
    for len in lengths {
        hasher.update(pdf.get(hashed..len)?);
        hashed = len;
        if hex_of(&hasher.clone().finalize()) == base {
            return Some(base);
        }
    }
    None
}

/// The lengths the marks `/AmiscaraPrev (<sha256>:<length>)` anywhere in `pdf` name, as the
/// app writes them: literal strings in an uncompressed info dictionary.
fn marked_lengths(pdf: &[u8]) -> Vec<usize> {
    let key = format!("/{PREV_KEY}");
    pdf.windows(key.len())
        .enumerate()
        .filter(|(_, part)| *part == key.as_bytes())
        .filter_map(|(at, _)| {
            let rest = pdf.get(at + key.len()..)?;
            let rest = rest.get(rest.iter().position(|byte| !byte.is_ascii_whitespace())?..)?;
            let rest = rest.strip_prefix(b"(")?;
            let value = rest.get(..rest.iter().take(100).position(|&byte| byte == b')')?)?;
            let (_, len) = std::str::from_utf8(value).ok()?.rsplit_once(':')?;
            len.parse().ok()
        })
        .collect()
}

/// The length `mark` names, if the bytes up to it have its SHA-256 and the last section of
/// the file follows right on them: its cross-reference section lies after that length and
/// names the one of the bytes before as `/Prev`. An update appended after the one of the
/// app names the section of the app instead. Only the section itself is read, never the
/// objects of the update, whose texts could hold any word.
fn last_own(xref_start: usize, pdf: &[u8], mark: &str) -> Option<usize> {
    let (sha, len) = mark.trim().rsplit_once(':')?;
    let len: usize = len.parse().ok()?;
    let before = pdf.get(..len)?;
    if xref_start < len || sha256_hex(before) != sha.to_ascii_lowercase() {
        return None;
    }
    let prev = number_after(
        before.get(before.len().saturating_sub(1024)..)?,
        b"startxref",
        true,
    )?;
    let section = pdf.get(xref_start..)?;
    (number_after(section, b"/Prev", false)? == prev).then_some(len)
}

/// The number after the last (`last`) or first `word` in `bytes`, past white space.
fn number_after(bytes: &[u8], word: &[u8], last: bool) -> Option<usize> {
    let mut found = bytes
        .windows(word.len())
        .enumerate()
        .filter(|(_, part)| *part == word)
        .map(|(at, _)| at);
    let at = if last {
        found.next_back()?
    } else {
        found.next()?
    };
    let digits: String = bytes
        .get(at + word.len()..)?
        .iter()
        .skip_while(|byte| byte.is_ascii_whitespace())
        .take_while(|byte| byte.is_ascii_digit())
        .map(|byte| char::from(*byte))
        .collect();
    digits.parse().ok()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_of(&Sha256::digest(bytes))
}

fn hex_of(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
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

/// Whether the PDF is signed (see [`Inspection::signed`]). In doubt, an entry that names a
/// signature but cannot be read counts as signed: writing would break the signature.
fn signed(doc: &Document) -> bool {
    let Ok(catalog) = doc.catalog() else {
        return false;
    };
    if let Ok(perms) = catalog.get(b"Perms")
        && dict(doc, perms).is_none_or(|perms| !perms.is_empty())
    {
        return true;
    }
    let Ok(form) = catalog.get(b"AcroForm") else {
        return false;
    };
    let Some(form) = dict(doc, form) else {
        return true;
    };
    if let Ok(flags) = form.get(b"SigFlags") {
        let flags = match doc.dereference(flags) {
            Ok((_, Object::Integer(flags))) => *flags,
            // A real such as `3.0`, as some writers put it.
            #[allow(clippy::cast_possible_truncation)]
            Ok((_, Object::Real(flags))) => *flags as i64,
            Ok((_, Object::Null)) => 0,
            _ => 1,
        };
        if flags & 1 != 0 {
            return true;
        }
    }
    // Fields and their kids; a kid inherits `/FT` and `/V`. An entry that cannot be read
    // counts as signed, an absent or null one does not.
    let mut stack: Vec<(&Object, bool, bool)> = Vec::new();
    match list(doc, form, b"Fields") {
        Listed::Absent => {}
        Listed::Unreadable => return true,
        Listed::Items(fields) => stack.extend(fields.iter().map(|field| (field, false, false))),
    }
    let mut seen = HashSet::new();
    let mut visits = 0;
    while let Some((value, inherited, inherited_value)) = stack.pop() {
        visits += 1;
        if visits > MAX_FIELDS {
            // Too many fields to look through: taken as signed, so nothing is written.
            return true;
        }
        // Once per field and what it inherits: a kid of two parents is read for each.
        if let Object::Reference(id) = value
            && !seen.insert((*id, inherited, inherited_value))
        {
            continue;
        }
        let field = match doc.dereference(value) {
            Ok((_, Object::Null)) => continue,
            Ok((_, Object::Dictionary(field))) => field,
            // A field missing from the file is null (PDF standard, 7.3.10).
            Err(err) if absent(doc, &err) => continue,
            _ => return true,
        };
        let sig = match field.get(b"FT") {
            Err(_) => inherited,
            Ok(kind) => match doc.dereference(kind) {
                Ok((_, Object::Name(name))) => name == b"Sig",
                Ok((_, Object::Null)) => inherited,
                _ => return true,
            },
        };
        let valued = match field.get(b"V") {
            // A value that cannot be resolved still counts.
            Ok(v) => !matches!(doc.dereference(v), Ok((_, Object::Null))),
            Err(_) => inherited_value,
        };
        if sig && valued {
            return true;
        }
        match list(doc, field, b"Kids") {
            Listed::Absent => {}
            Listed::Unreadable => return true,
            Listed::Items(kids) => stack.extend(kids.iter().map(|kid| (kid, sig, valued))),
        }
    }
    false
}

/// Whether `err` is about an object the file does not have, which the PDF standard reads
/// as null: no entry in the cross-reference table, or a free one. An object the table
/// lists but lopdf could not read (it skips such objects when loading) is no such case.
fn absent(doc: &Document, err: &lopdf::Error) -> bool {
    let lopdf::Error::ObjectNotFound((number, _)) = err else {
        return false;
    };
    matches!(
        doc.reference_table.get(*number),
        None | Some(lopdf::xref::XrefEntry::Free | lopdf::xref::XrefEntry::UnusableFree)
    )
}

/// An array entry of a dictionary, as [`list`] reads it.
enum Listed<'a> {
    /// Not there, null, or a reference to an object missing from the file.
    Absent,
    /// There, but no array, or a reference that cannot be resolved otherwise.
    Unreadable,
    Items(&'a [Object]),
}

fn list<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Listed<'a> {
    let Ok(value) = dict.get(key) else {
        return Listed::Absent;
    };
    match doc.dereference(value) {
        Ok((_, Object::Null)) => Listed::Absent,
        Err(err) if absent(doc, &err) => Listed::Absent,
        Ok((_, Object::Array(items))) => Listed::Items(items),
        _ => Listed::Unreadable,
    }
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

/// Where the `/Annots` of a page lie: in the page itself or in an array object, which
/// several pages may share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Holder {
    Page(ObjectId),
    Array(ObjectId),
}

fn holder(doc: &Document, page_id: ObjectId) -> Holder {
    match doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|page| page.get(b"Annots").ok())
    {
        Some(Object::Reference(array)) => Holder::Array(*array),
        _ => Holder::Page(page_id),
    }
}

/// Indexes in `/Annots` to take out, by where they lie: the removals, checked against
/// their `/NM` and `/Subtype`, with `own` the annotations of the app it takes as its own,
/// and the pop-ups of all of them; never one of `kept`.
fn dropped(
    doc: &Document,
    remove: &[Removal],
    own: Option<&dyn Fn(&str) -> bool>,
    kept: &HashSet<(Holder, usize)>,
) -> Result<BTreeMap<Holder, BTreeSet<usize>>, WriteError> {
    let pages = doc.get_pages();
    let mut by_page: BTreeMap<u32, Vec<&Removal>> = BTreeMap::new();
    for removal in remove {
        by_page.entry(removal.page).or_default().push(removal);
    }
    let mut out: BTreeMap<Holder, BTreeSet<usize>> = BTreeMap::new();
    for (number, page_id) in &pages {
        let page = number.saturating_sub(1);
        let removals = by_page.remove(&page).unwrap_or_default();
        if removals.is_empty() && own.is_none() {
            continue;
        }
        let at = holder(doc, *page_id);
        let entries = annots(doc, *page_id);
        let mut drop = BTreeSet::new();
        for removal in removals {
            let index = removal.index as usize;
            let mismatch = WriteError::Mismatch {
                page,
                index: removal.index,
            };
            let entry = entries.get(index).ok_or_else(|| mismatch.clone())?;
            let wanted = removal
                .nm
                .as_deref()
                .map(str::trim)
                .filter(|nm| !nm.is_empty());
            let subtype = dict(doc, entry)
                .and_then(|annotation| annotation.get(b"Subtype").ok())
                .and_then(|kind| doc.dereference(kind).ok())
                .and_then(|(_, kind)| kind.as_name().ok());
            if nm_of(doc, entry).as_deref() != wanted || subtype != Some(removal.subtype.as_bytes())
            {
                return Err(mismatch);
            }
            drop.insert(index);
        }
        if let Some(own) = own {
            for (index, entry) in entries.iter().enumerate() {
                if nm_of(doc, entry).is_some_and(|nm| nm.starts_with(OWN_PREFIX) && own(&nm)) {
                    drop.insert(index);
                }
            }
        }
        drop.retain(|index| !kept.contains(&(at, *index)));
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
        // Pages that share one array take out of it once.
        out.entry(at).or_default().extend(drop);
    }
    if let Some(page) = by_page.into_keys().next() {
        return Err(WriteError::PageMissing(page));
    }
    Ok(out)
}

/// Takes the entries at `indexes` out of `/Annots` where they lie.
fn take_out(
    doc: &mut IncrementalDocument,
    holder: Holder,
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
    match holder {
        Holder::Array(array) => {
            doc.opt_clone_object_to_new_document(array)?;
            keep(doc.new_document.get_object_mut(array)?.as_array_mut()?);
        }
        Holder::Page(page_id) => {
            doc.opt_clone_object_to_new_document(page_id)?;
            keep(
                doc.new_document
                    .get_object_mut(page_id)?
                    .as_dict_mut()?
                    .get_mut(b"Annots")?
                    .as_array_mut()?,
            );
        }
    }
    Ok(())
}
