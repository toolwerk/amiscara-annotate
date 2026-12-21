//! Embedding (#46, #47, `docs/einbetten.md`): the markups of a document as PDF
//! annotations with an appearance of their own, appended to the file or to a copy of it as
//! an incremental update (`annotate-pdfwrite`), so other programs show them.
//!
//! Each update replaces the annotations of the app embedded before and removes the
//! originals of annotations taken over from the PDF that were changed or deleted (data
//! concept 5.4); its info dictionary names the document and the file before it, so the
//! last embedding can be taken back ([`LibraryMarkups::undo_embedding`]). A signed PDF is
//! never written into, and copied only once the user confirmed it.
//!
//! Only the embedding device of the library writes into its files (#48,
//! [`LibraryMarkups::embed_device`]); every other device embeds into a copy.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::Path;

use annotate_anchor::{Resolution, resolve};
use annotate_engine::{PDFIUM_VERSION, PdfAnnotation};
use annotate_model::{
    Anchor, Annotation, DeviceId, InkTool, Motivation, ObjectId, ObjectStatus, ObjectType,
    StyleKind,
};
use annotate_pdfwrite::{
    EmbedAnnotation, EmbedPoint, EmbedShape, EmbedStroke, EmbedUpdate, InkPen, Inspection, Removal,
    TextMarkup, WriteError, embed_update, inspect, remove_own,
};
use annotate_store::{DocumentFacts, StoreError, sha256_hex};
use serde_json::Value;
use uuid::Uuid;

use super::export::generator_name;
use super::import::{PdfImport, fallback_key, keyed};
use super::ink::ink_opacity;
use super::reanchor::Placed;
use super::shapes::annotation_page;
use super::{
    DEFAULT_COLOR, DocumentError, DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError,
    from_pdf, opacity_of, pdf_nm, selector_page,
};
use crate::errorlog::{ErrorEntry, ErrorLevel};
use crate::session::Document;

/// `/Subj` of an annotation from an accepted suggestion (data concept 5.1, „Herkunft“).
const GENERATED_SUBJECT: &str = "KI-erzeugt";

/// What [`LibraryMarkups::embed_copy`] and [`LibraryMarkups::embed_original`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Embedded {
    /// Annotations written into the file.
    pub written: usize,
    /// Live annotations of the document left out: taken over from the PDF and unchanged
    /// (their original stands in the file), orphaned, on a page the file does not have,
    /// and kinds without an image yet (bookmark, link, stamp, polygon, cloud and kinds of
    /// a newer version), and those on a page whose annotations the engine could not list.
    pub skipped: usize,
    /// Annotations of the PDF taken out: those of the app embedded before, and originals
    /// of annotations taken over that were changed or deleted; pop-ups that went with
    /// them included.
    pub removed: usize,
}

/// What [`LibraryMarkups::embed_original`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedOriginal {
    pub embedded: Embedded,
    /// SHA-256 of the file now: the new version if something was written, else the one
    /// it had. The document knows it as one of its versions; open the file again to go on
    /// with it.
    pub sha256: String,
}

/// What [`LibraryMarkups::undo_embedding`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undone {
    /// The last update of the app was cut off: the file is the version before it again,
    /// byte for byte.
    Cut,
    /// The file was changed after embedding, so this many annotations of the app were
    /// taken out in one more update, pop-ups that went with them included. Originals the embedding had replaced or removed do
    /// not come back.
    Removed(usize),
    /// The file holds nothing of the app to take back.
    Nothing,
}

/// What [`LibraryMarkups::auto_embed_original`] did when a document was closed (#49).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoEmbedded {
    /// The library does not embed on close.
    Off,
    /// Another device embeds into the files of the library, or none is known yet.
    Elsewhere,
    /// The file takes no embedding: signed, encrypted, no document of the library, or the
    /// library is open read-only.
    Skipped,
    /// The file holds everything already.
    Nothing,
    /// The file was written anew: this many annotations written or taken out.
    Written(usize),
    /// It failed and nothing was written; the reason stands in the error log.
    Failed,
}

/// Which device embeds into the files of a library ([`LibraryMarkups::embed_device`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbedDevice {
    /// The embedding device; `None` while the library has no settings yet.
    pub device: Option<DeviceId>,
    /// Whether it is this device (under its current id or one it wrote under before).
    pub this_device: bool,
}

/// What an embedding would write, by kind ([`LibraryMarkups::embed_summary`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EmbedSummary {
    /// Markups on text.
    pub markups: usize,
    /// Notes and text boxes.
    pub notes: usize,
    /// Shapes and ink.
    pub drawings: usize,
    /// Live annotations left out, as [`Embedded::skipped`] counts them.
    pub skipped: usize,
}

/// What the file of a document allows for embedding ([`LibraryMarkups::embed_check`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EmbedCheck {
    /// The PDF is signed: never into the original, as a copy only once confirmed.
    pub signed: bool,
    /// The PDF is encrypted: it takes no embedded annotations.
    pub encrypted: bool,
    /// The original may be written: a document of this library, not open read-only, not
    /// signed or encrypted, and this device is the embedding device.
    pub writable: bool,
    /// The file holds an embedding of this document that [`LibraryMarkups::undo_embedding`]
    /// can take back, and the original may be written.
    pub undoable: bool,
}

/// `#RRGGBB` as red, green and blue from 0 to 1; `None` for any other text.
fn rgb(color: &str) -> Option<[f64; 3]> {
    let hex = color.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let channel = |at: usize| {
        hex.get(at..at + 2)
            .and_then(|digits| u8::from_str_radix(digits, 16).ok())
            .map(|value| f64::from(value) / 255.0)
    };
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// Whether `a` and `b` name the same file: equal paths, or the same file after resolving
/// links where both exist.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

fn io(path: &Path, err: &std::io::Error) -> MarkupError {
    MarkupError::Io(format!("{}: {err}", path.display()))
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "used as the function of map_err"
)]
fn embed_error(err: WriteError) -> MarkupError {
    MarkupError::Embed(err.to_string())
}

/// Id of an annotation of the app from its `/NM`: `aa-` and 32 hex digits.
fn own_id(nm: &str) -> Option<ObjectId> {
    let hex = nm.strip_prefix("aa-").filter(|hex| hex.len() == 32)?;
    Uuid::try_parse(hex).ok().map(ObjectId::from_uuid)
}

/// Drops the items on a page in `unread`, whose annotations the engine could not list:
/// one of them could stand there already. Returns how many it dropped.
pub(super) fn keep_read_pages(items: &mut Vec<EmbedAnnotation>, unread: &BTreeSet<u32>) -> usize {
    let before = items.len();
    items.retain(|item| !unread.contains(&item.page));
    before - items.len()
}

/// The facts of `facts` for the bytes `bytes` the app wrote over the file.
fn facts_after(facts: &DocumentFacts, bytes: &[u8]) -> DocumentFacts {
    DocumentFacts {
        sha256: sha256_hex(bytes),
        size: bytes.len() as u64,
        ..facts.clone()
    }
}

/// Writes `bytes` to `target` through a file of its own next to it, so a failure leaves no
/// half copy at `target`. The file is created anew (no link or file of that name is
/// followed) and gets the permissions of `source`, so a private original gives a private
/// copy.
fn write_through_temp(source: &Path, target: &Path, bytes: &[u8]) -> Result<(), MarkupError> {
    let name = target
        .file_name()
        .ok_or_else(|| MarkupError::Invalid(format!("{} names no file", target.display())))?;
    let temp = target.with_file_name(format!(
        ".{}.{}.embedding",
        name.to_string_lossy(),
        std::process::id()
    ));
    // Left behind by an earlier run that broke off, or put there: removed, never followed.
    let _ = fs::remove_file(&temp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| {
            // Private before the first byte is in it, if the original is.
            fs::metadata(source)
                .and_then(|meta| file.set_permissions(meta.permissions()))
                .map_err(|err| {
                    std::io::Error::new(err.kind(), format!("{}: {err}", source.display()))
                })?;
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, target));
    if let Err(err) = written {
        let _ = fs::remove_file(&temp);
        return Err(io(target, &err));
    }
    Ok(())
}

/// What one update of embedding writes, and how many live annotations it leaves out.
struct Prepared {
    update: EmbedUpdate,
    skipped: usize,
}

impl LibraryMarkups {
    /// Writes a copy of `source`, the file of `handle` open as `document`, to `target` with
    /// the markups of its document as PDF annotations with their own appearance, appended
    /// as an incremental update. `source` stays as it is; nothing is written into the
    /// companion data and the error log.
    ///
    /// Every markup [`Self::markups`] shows is written, in PDF page space; left out are
    /// annotations taken over from the PDF and not changed (their original stands in the
    /// file), bookmarks, links, stamps, polygons, clouds and kinds of a newer version. Each
    /// gets `/NM` = `aa-` and the 32 hex digits of its id, also where `aa:pdf.nm` holds the
    /// short form of versions before #167; one taken over gets its `aa:pdf.nm`
    /// (`docs/einbetten.md`). The update replaces the annotations of the app embedded
    /// before and removes the originals of those taken over that were changed or deleted;
    /// the info dictionary gets `/AmiscaraDocID` and the mark of the update. With nothing
    /// to write, or for a file that is no document yet, no file is written.
    ///
    /// A signed PDF is copied only with `allow_signed`, after the user confirmed that
    /// the copy shows the signature as changed.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] if `target` is `source`, [`MarkupError::FileChanged`] if
    /// `source` is no longer the version of `handle`, [`MarkupError::Signed`] for a signed
    /// PDF without `allow_signed`, [`MarkupError::Io`] if a file cannot be read or written,
    /// [`MarkupError::Embed`] if the PDF cannot take the annotations (encrypted,
    /// unreadable), [`MarkupError::Store`] if the local state fails.
    pub fn embed_copy(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        source: &Path,
        target: &Path,
        allow_signed: bool,
    ) -> Result<Embedded, MarkupError> {
        if same_file(source, target) {
            return Err(MarkupError::Invalid(
                "the copy cannot replace the original".into(),
            ));
        }
        let bytes = fs::read(source).map_err(|err| io(source, &err))?;
        if sha256_hex(&bytes) != handle.facts().sha256 {
            return Err(MarkupError::FileChanged);
        }
        let found = inspect(&bytes).map_err(embed_error)?;
        if found.signed && !allow_signed {
            return Err(MarkupError::Signed);
        }
        let Some(prepared) = self.prepare(handle, document, found.doc_id.as_deref())? else {
            return Ok(Embedded::default());
        };
        let (copy, embedded) = embed(&bytes, &prepared)?;
        if copy != bytes {
            write_through_temp(source, target, &copy)?;
        }
        Ok(embedded)
    }

    /// Embeds the markups of the document of `handle`, open as `document`, into its file
    /// in the library, as [`Self::embed_copy`] does into a copy. The file is read anew
    /// (never from the document on screen, where originals taken over are hidden) and
    /// replaced as a whole. Then each document of the group points to the new version and
    /// knows it, as after a version recognized by another program (`patch` and `add`, data
    /// concept 6.3). With nothing to change, no file and no line is written.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for a single file outside every library or a file that is
    /// no document, [`MarkupError::FileChanged`] if the file is no longer the version of
    /// `handle`, [`MarkupError::Signed`] for a signed PDF, always, [`MarkupError::Store`]
    /// with [`StoreError::ReadOnly`] in a library open read-only (nothing written),
    /// [`MarkupError::Document`] if the file cannot be read or written,
    /// [`MarkupError::Embed`] if the PDF cannot take the annotations,
    /// [`MarkupError::NotEmbedDevice`] if another device embeds into the files of the library
    /// (nothing written).
    pub fn embed_original(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> Result<EmbeddedOriginal, MarkupError> {
        let doc = self.writable(handle)?;
        let (bytes, found) = self.current_file(handle)?;
        if found.signed {
            return Err(MarkupError::Signed);
        }
        let Some(prepared) = self.prepare(handle, document, found.doc_id.as_deref())? else {
            return Err(MarkupError::Invalid("the file is no document".into()));
        };
        let (written, embedded) = embed(&bytes, &prepared)?;
        if written == bytes {
            return Ok(EmbeddedOriginal {
                embedded,
                sha256: handle.facts().sha256.clone(),
            });
        }
        let sha256 = self.replace_file(handle, doc, &written)?;
        Ok(EmbeddedOriginal { embedded, sha256 })
    }

    /// Embeds as [`Self::embed_original`] when the document of `handle` was closed, if the
    /// library asks for it ([`Self::auto_embed`]) and this device is its embedding device
    /// (data concept 5.4, #49). No one waits for the answer, so there is no error: a file
    /// that takes no embedding is passed over, any other failure (the file changed, it
    /// could not be written) goes into the error log as a hint.
    pub fn auto_embed_original(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> AutoEmbedded {
        match self.try_auto_embed(handle, document) {
            Ok(done) => done,
            Err(MarkupError::NotEmbedDevice) => AutoEmbedded::Elsewhere,
            Err(
                MarkupError::Signed
                | MarkupError::Invalid(_)
                | MarkupError::NotMarkable
                | MarkupError::Store(StoreError::ReadOnly(_)),
            ) => AutoEmbedded::Skipped,
            // As lasting as a signature: a line at each closing would tell nothing new.
            Err(err) if err == embed_error(WriteError::Encrypted) => AutoEmbedded::Skipped,
            Err(err) => {
                self.embed_hint(&handle.facts().path, err.to_string());
                AutoEmbedded::Failed
            }
        }
    }

    /// A hint of kind `embed` on the file `path` in the error log.
    fn embed_hint(&self, path: &str, detail: String) {
        self.error_log.append(&[ErrorEntry {
            time_ms: self.clock.now_ms(),
            library: self.library_key(),
            level: ErrorLevel::Hint,
            kind: "embed",
            path: path.to_owned(),
            detail,
        }]);
    }

    fn try_auto_embed(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> Result<AutoEmbedded, MarkupError> {
        if !self.auto_embed()? {
            return Ok(AutoEmbedded::Off);
        }
        // `embed_original` asks too, after other checks: another device never gets further.
        if !self.embed_device()?.this_device {
            return Ok(AutoEmbedded::Elsewhere);
        }
        let done = self.embed_original(handle, document)?;
        Ok(if done.sha256 == handle.facts().sha256 {
            AutoEmbedded::Nothing
        } else {
            AutoEmbedded::Written(done.embedded.written + done.embedded.removed)
        })
    }

    /// Takes the last embedding into the file of `handle` back (data concept 5.4): if the
    /// file still ends with the last update of the app and the file before it is a known
    /// version of the document, that update is cut off; else the annotations of the app
    /// are taken out in one more update, if the file names a document of this group. The new version
    /// is taken as in [`Self::embed_original`].
    ///
    /// # Errors
    ///
    /// As [`Self::embed_original`], also [`MarkupError::NotEmbedDevice`].
    pub fn undo_embedding(&self, handle: &DocumentHandle) -> Result<Undone, MarkupError> {
        let doc = self.writable(handle)?;
        let (bytes, found) = self.current_file(handle)?;
        if found.signed {
            return Err(MarkupError::Signed);
        }
        // The id in the file counts if it is one of this group, also after the group
        // changed its id that counts.
        let Some(doc_id) = found
            .doc_id
            .as_deref()
            .filter(|id| {
                id.parse::<ObjectId>()
                    .ok()
                    .and_then(|id| self.store.canonical(id).ok())
                    == Some(doc)
            })
            .map(str::to_owned)
        else {
            return Ok(Undone::Nothing);
        };
        let before = found.last_own.and_then(|len| bytes.get(..len));
        let (written, undone) = match before {
            Some(before) if self.known_version(doc, &sha256_hex(before))? => {
                (before.to_vec(), Undone::Cut)
            }
            _ => {
                // Only those the store knows for this document: an annotation of the app from
                // another library or another document, whose id the file took over, stays.
                // The file names this group, so one deleted for good counts as own.
                let own = |nm: &str| self.own_of(nm, doc, true, true).unwrap_or(false);
                let updated = remove_own(&bytes, &doc_id, &own).map_err(embed_error)?;
                if updated.removed == 0 {
                    return Ok(Undone::Nothing);
                }
                (updated.pdf, Undone::Removed(updated.removed))
            }
        };
        self.replace_file(handle, doc, &written)?;
        Ok(undone)
    }

    /// What embedding the markups of the document of `handle`, open as `document`, would
    /// write into its file, by kind; the same for a copy. Nothing is written.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn embed_summary(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> Result<EmbedSummary, MarkupError> {
        let file_doc_id = handle.facts().embedded.map(|id| id.to_string());
        let Some(prepared) = self.prepare(handle, document, file_doc_id.as_deref())? else {
            return Ok(EmbedSummary::default());
        };
        let mut summary = EmbedSummary {
            skipped: prepared.skipped,
            ..EmbedSummary::default()
        };
        for item in &prepared.update.items {
            match item.shape {
                EmbedShape::Markup { .. } => summary.markups += 1,
                EmbedShape::Note { .. } | EmbedShape::TextBox { .. } => summary.notes += 1,
                EmbedShape::Rect { .. } | EmbedShape::Line { .. } | EmbedShape::Ink { .. } => {
                    summary.drawings += 1;
                }
            }
        }
        Ok(summary)
    }

    /// What the file `source` of `handle` allows: signed, encrypted, whether the original may
    /// be written and whether an embedding can be taken back. Reads the file, writes
    /// nothing.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Io`] if `source` cannot be read, [`MarkupError::Embed`] if the PDF
    /// cannot be read, [`MarkupError::Store`] if the local state fails.
    pub fn embed_check(
        &self,
        handle: &DocumentHandle,
        source: &Path,
    ) -> Result<EmbedCheck, MarkupError> {
        let bytes = fs::read(source).map_err(|err| io(source, &err))?;
        let found = inspect(&bytes).map_err(embed_error)?;
        let doc = self
            .writable_or_none(handle)?
            .filter(|_| !found.signed && !found.encrypted);
        let undoable = doc.is_some_and(|doc| {
            self.names_group(
                found
                    .doc_id
                    .as_deref()
                    .and_then(|id| id.parse::<ObjectId>().ok()),
                doc,
            )
        });
        Ok(EmbedCheck {
            signed: found.signed,
            encrypted: found.encrypted,
            writable: doc.is_some(),
            undoable,
        })
    }

    /// Whether [`Self::undo_embedding`] may have something to take back, without reading the
    /// file: this device may write it, and the id embedded in it when it was opened names
    /// this document. For the menu; the call itself checks the file.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn can_undo_embedding(&self, handle: &DocumentHandle) -> Result<bool, MarkupError> {
        Ok(self
            .writable_or_none(handle)?
            .is_some_and(|doc| self.names_group(handle.facts().embedded, doc)))
    }

    /// [`Self::writable`], `None` where it refuses.
    fn writable_or_none(&self, handle: &DocumentHandle) -> Result<Option<ObjectId>, MarkupError> {
        match self.writable(handle) {
            Ok(doc) => Ok(Some(doc)),
            Err(
                MarkupError::Invalid(_)
                | MarkupError::NotEmbedDevice
                | MarkupError::Store(StoreError::ReadOnly(_)),
            ) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Whether the id `embedded` of a file is one of the group of `doc`, also after the
    /// group changed the id that counts.
    fn names_group(&self, embedded: Option<ObjectId>, doc: ObjectId) -> bool {
        embedded.and_then(|id| self.store.canonical(id).ok()) == Some(doc)
    }

    /// The document of `handle` (the id that counts) if its file may be written: a file of
    /// this library, a document, the library not read-only, this device its embedding
    /// device.
    fn writable(&self, handle: &DocumentHandle) -> Result<ObjectId, MarkupError> {
        if handle.single {
            return Err(MarkupError::Invalid(
                "a single file is embedded only into a copy".into(),
            ));
        }
        let DocumentStatus::Document(doc) = handle.status() else {
            return Err(MarkupError::Invalid("the file is no document".into()));
        };
        if let Some(newer) = self.store.newer_format() {
            return Err(StoreError::ReadOnly(newer).into());
        }
        if !self.embed_device()?.this_device {
            return Err(MarkupError::NotEmbedDevice);
        }
        Ok(self.store.canonical(doc)?)
    }

    /// The bytes of the file of `handle` as they are now, and what they tell.
    fn current_file(&self, handle: &DocumentHandle) -> Result<(Vec<u8>, Inspection), MarkupError> {
        let bytes = self
            .files
            .read_from(&handle.facts().path, 0)
            .map_err(DocumentError::File)?;
        if sha256_hex(&bytes) != handle.facts().sha256 {
            return Err(MarkupError::FileChanged);
        }
        let found = inspect(&bytes).map_err(embed_error)?;
        Ok((bytes, found))
    }

    /// Replaces the file of `handle` with `bytes` and takes them as a version of `doc`;
    /// the SHA-256 of the new version. An error means the file is as it was, or that it can
    /// no longer be read to tell: once it is replaced, what fails is a hint in the error
    /// log (#329); [`Self::reanchor`] notes a version embedded when the file is opened again.
    fn replace_file(
        &self,
        handle: &DocumentHandle,
        doc: ObjectId,
        bytes: &[u8],
    ) -> Result<String, MarkupError> {
        let facts = facts_after(handle.facts(), bytes);
        // Read once more right before: a version another program or the sync service put
        // there while the update was built is not overwritten.
        let now = self
            .files
            .read_from(&facts.path, 0)
            .map_err(DocumentError::File)?;
        if sha256_hex(&now) != handle.facts().sha256 {
            return Err(MarkupError::FileChanged);
        }
        if let Err(err) = self.files.replace(&facts.path, bytes) {
            // It may have failed after the new file took its place, while making that last.
            let replaced = self
                .files
                .read_from(&facts.path, 0)
                .is_ok_and(|now| sha256_hex(&now) == facts.sha256);
            if !replaced {
                return Err(DocumentError::File(err).into());
            }
            self.embed_hint(
                &facts.path,
                format!("the file is written, but replacing it reported: {err}"),
            );
        }
        if let Err(err) = self.take_version_of(&facts, doc) {
            self.embed_hint(
                &facts.path,
                format!("the file is written, its version is not noted: {err}"),
            );
        }
        Ok(facts.sha256)
    }

    /// Whether `sha256` is a version some document of the group of `doc` knows.
    pub(super) fn known_version(&self, doc: ObjectId, sha256: &str) -> Result<bool, MarkupError> {
        for row in self.store.documents()? {
            if row.knows(sha256) && self.store.canonical(row.id)? == doc {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `nm` names an annotation of the app that the store knows for the document
    /// group `canonical`; one whose `put` has not arrived yet only with `incomplete`. One of
    /// another document, whose file was copied into this one, is an original here. One
    /// deleted for good no longer names its document: it counts as own with `purged`, which
    /// the caller sets if the file names this group (`/AmiscaraDocID`), and only if the
    /// group did not take its `/NM` over as an original.
    fn own_of(
        &self,
        nm: &str,
        canonical: ObjectId,
        incomplete: bool,
        purged: bool,
    ) -> Result<bool, MarkupError> {
        let Some(id) = own_id(nm) else {
            return Ok(false);
        };
        let Some(state) = self.store.object(&ObjectType::Annotation, id)? else {
            return Ok(false);
        };
        match state.status() {
            ObjectStatus::Incomplete if !incomplete => return Ok(false),
            // Unless the group took the same `/NM` over as an original: then it came with a
            // file of another document and is one here.
            ObjectStatus::Purged { .. } => {
                let original = ObjectId::of_pdf_annotation(canonical, nm);
                return Ok(purged
                    && self
                        .store
                        .object(&ObjectType::Annotation, original)?
                        .is_none());
            }
            _ => {}
        }
        let Some(doc) = state
            .doc()
            .or_else(|| state.annotation().map(|a| a.target.source))
        else {
            return Ok(false);
        };
        Ok(self.store.canonical(doc)? == canonical)
    }

    /// The update of embedding for the document of `handle`; `None` for a file that is no
    /// document.
    /// `file_doc_id` is the `/AmiscaraDocID` of the file.
    fn prepare(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        file_doc_id: Option<&str>,
    ) -> Result<Option<Prepared>, MarkupError> {
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok(None);
        };
        let canonical = self.store.canonical(doc)?;
        // A file of this group: an own annotation deleted for good was embedded here.
        let purged = match file_doc_id.and_then(|id| id.parse::<ObjectId>().ok()) {
            Some(id) => self.store.canonical(id).ok() == Some(canonical),
            None => false,
        };
        let mut all: Vec<(u32, PdfAnnotation)> = Vec::new();
        let mut unread = BTreeSet::new();
        for page in 0..document.page_count() {
            // A page the engine cannot read keeps its annotations as they are, and nothing
            // is written onto it: an annotation there could stand twice.
            match document.pdf_annotations(page) {
                Ok(list) => all.extend(list.into_iter().map(|pdf| (page, pdf))),
                Err(_) => {
                    unread.insert(page);
                }
            }
        }
        let mut drop: BTreeSet<(u32, u32)> = BTreeSet::new();
        let mut present = HashSet::new();
        // Originals of annotations taken over: changed ones are written in the version of
        // the app, deleted ones go; unknown and unchanged ones stay.
        for item in keyed(&all, &mut PdfImport::default()) {
            // Under its key, or under the computed one it had while another original shared
            // its `/NM` (the other one was removed since).
            let mut key = item.key;
            let mut state = self.store.object(
                &ObjectType::Annotation,
                ObjectId::of_pdf_annotation(canonical, &key),
            )?;
            let computed = fallback_key(item.page, item.pdf);
            if state.is_none() && computed != key {
                state = self.store.object(
                    &ObjectType::Annotation,
                    ObjectId::of_pdf_annotation(canonical, &computed),
                )?;
                if state.is_some() {
                    key = computed;
                }
            }
            let gone = match state {
                Some(state) => match state.status() {
                    ObjectStatus::Live => state
                        .annotation()
                        .is_some_and(|annotation| annotation.modified.is_some()),
                    ObjectStatus::Deleted { .. } | ObjectStatus::Purged { .. } => true,
                    ObjectStatus::Incomplete => false,
                },
                None => false,
            };
            if gone {
                drop.insert((item.page, item.pdf.index));
            } else {
                present.insert(key);
            }
        }
        // Annotations of the app embedded before, also without the id of the document in
        // the file (a copy made before #47 laid over the original) and with a doubled `/NM`.
        for (page, pdf) in &all {
            // Not one whose `put` has not arrived yet: it is not written either.
            if let Some(nm) = pdf.nm.as_deref()
                && self.own_of(nm, canonical, false, purged)?
            {
                drop.insert((*page, pdf.index));
            }
        }
        let remove = all
            .iter()
            .filter(|(page, pdf)| drop.contains(&(*page, pdf.index)))
            .map(|(page, pdf)| Removal {
                page: *page,
                index: pdf.index,
                nm: pdf.nm.clone(),
                subtype: pdf.subtype.name().to_owned(),
            })
            .collect();
        let (mut items, mut skipped) = self.embeddable(handle, document, &present)?;
        skipped += keep_read_pages(&mut items, &unread);
        Ok(Some(Prepared {
            update: EmbedUpdate {
                items,
                remove,
                doc_id: canonical.to_string(),
            },
            skipped,
        }))
    }

    /// The annotations of the document of `handle` to embed, in the order of the store,
    /// and how many live ones are left out. `present`: keys of the originals of annotations
    /// taken over that stay in the file.
    fn embeddable(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        present: &HashSet<String>,
    ) -> Result<(Vec<EmbedAnnotation>, usize), MarkupError> {
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok((Vec::new(), 0));
        };
        let sha256 = handle.anchor_sha();
        let anchors: Vec<Anchor> = self
            .store
            .anchors(doc)?
            .into_iter()
            .filter_map(|state| {
                let fields = state.fields()?;
                serde_json::from_value::<Anchor>(Value::Object(fields)).ok()
            })
            .filter(|anchor| anchor.sha256 == sha256)
            .collect();
        let computed = self.reanchored_in(sha256);
        let mut items = Vec::new();
        let mut skipped = 0;
        for state in self.store.annotations(doc)? {
            let Some(annotation) = state.annotation() else {
                continue;
            };
            let anchor = match computed.get(&annotation.id) {
                Some(Placed::Anchor { anchor, .. }) => Some(anchor),
                Some(Placed::Orphan { .. }) => {
                    skipped += 1;
                    continue;
                }
                None => anchors
                    .iter()
                    .find(|anchor| anchor.annotation == annotation.id),
            };
            match embed_one(&annotation, anchor, document, present) {
                Some(item) => items.push(item),
                None => skipped += 1,
            }
        }
        Ok((items, skipped))
    }
}

/// `pdf` with the update of `prepared`, and what it holds. An annotation that stands in
/// the file as it would be written is not written again and counts neither as written nor
/// as removed.
fn embed(pdf: &[u8], prepared: &Prepared) -> Result<(Vec<u8>, Embedded), MarkupError> {
    let updated = embed_update(pdf, &prepared.update).map_err(embed_error)?;
    let embedded = if updated.pdf == pdf {
        Embedded {
            skipped: prepared.skipped,
            ..Embedded::default()
        }
    } else {
        Embedded {
            written: updated.written,
            skipped: prepared.skipped,
            removed: updated.removed,
        }
    };
    Ok((updated.pdf, embedded))
}

/// `annotation` as an annotation to embed; `None` if it is left out. One taken over from
/// the PDF is written only if it was changed or its original is no longer in the file
/// (not in `present`), with its key as `/NM`.
fn embed_one(
    annotation: &Annotation,
    anchor: Option<&Anchor>,
    document: &Document,
    present: &HashSet<String>,
) -> Option<EmbedAnnotation> {
    let nm = match annotation.pdf.as_ref() {
        Some(pdf) if from_pdf(annotation) => {
            if annotation.modified.is_none() && present.contains(&pdf.nm) {
                return None;
            }
            pdf.nm.clone()
        }
        _ => pdf_nm(annotation.id),
    };
    let style = &annotation.style;
    let (page, shape) = match (&annotation.motivation, &style.kind) {
        (
            Motivation::Highlighting,
            StyleKind::Highlight
            | StyleKind::Underline
            | StyleKind::Strikeout
            | StyleKind::Squiggly,
        ) => markup_shape(annotation, anchor, document)?,
        (Motivation::Commenting, StyleKind::Ink) => ink_shape(annotation, document)?,
        (Motivation::Commenting, _) => geometry_shape(annotation, document)?,
        _ => return None,
    };
    let opacity = style.opacity.unwrap_or_else(|| {
        if style.kind == StyleKind::Ink {
            ink_opacity(style.tool.as_ref())
        } else {
            opacity_of(&style.kind)
        }
    });
    let generator = annotation
        .generator
        .as_ref()
        .filter(|generator| !generator.is_null());
    let author = match generator.map(|generator| generator_name(Some(generator))) {
        Some(name) if !name.is_empty() => Some(name),
        _ => annotation.creator.name.clone(),
    };
    Some(EmbedAnnotation {
        page,
        nm,
        author,
        modified: Some(
            annotation
                .modified
                .clone()
                .unwrap_or_else(|| annotation.created.clone()),
        ),
        color: style
            .color
            .as_deref()
            .and_then(rgb)
            .or_else(|| rgb(DEFAULT_COLOR))
            .unwrap_or_default(),
        opacity,
        contents: annotation
            .body
            .as_ref()
            .and_then(|bodies| bodies.iter().find_map(|body| body.value.clone()))
            .filter(|text| !text.trim().is_empty()),
        subject: generator.map(|_| GENERATED_SUBJECT.to_owned()),
        shape,
    })
}

/// Page and quads of a markup on text, as [`LibraryMarkups::markups`] places it, in PDF
/// page space.
fn markup_shape(
    annotation: &Annotation,
    anchor: Option<&Anchor>,
    document: &Document,
) -> Option<(u32, EmbedShape)> {
    let selectors = annotation.target.selector.as_deref().unwrap_or_default();
    let quote = selectors.iter().find_map(|selector| match selector {
        annotate_model::Selector::TextQuote(quote) => Some(quote),
        _ => None,
    })?;
    let page = anchor.map(|anchor| anchor.page).or_else(|| {
        selectors.iter().find_map(|selector| match selector {
            annotate_model::Selector::Fragment(fragment) => selector_page(&fragment.value),
            _ => None,
        })
    })?;
    if page >= document.page_count() {
        return None;
    }
    let text = document.page_text(page).ok()?;
    let quads = match resolve(&text, page, quote, anchor, PDFIUM_VERSION) {
        Resolution::Exact { .. } => anchor?.quads.clone(),
        Resolution::Found { quads, .. } => quads,
        Resolution::NotFound => return None,
    };
    if quads.is_empty() {
        return None;
    }
    let kind = match annotation.style.kind {
        StyleKind::Highlight => TextMarkup::Highlight,
        StyleKind::Underline => TextMarkup::Underline,
        StyleKind::Strikeout => TextMarkup::StrikeOut,
        _ => TextMarkup::Squiggly,
    };
    Some((page, EmbedShape::Markup { kind, quads }))
}

/// Page and place of a note, text box or shape from `aa:geometry`.
fn geometry_shape(annotation: &Annotation, document: &Document) -> Option<(u32, EmbedShape)> {
    let page = annotation_page(annotation).filter(|page| *page < document.page_count())?;
    let geometry = annotation.geometry.as_ref()?;
    let style = &annotation.style;
    let width = style.width.unwrap_or(super::SHAPE_LINE_WIDTH);
    let shape = match style.kind {
        StyleKind::Note => {
            let [x, y] = geometry.point?;
            EmbedShape::Note { x, y }
        }
        StyleKind::Textbox => EmbedShape::TextBox {
            rect: geometry.rect?,
            font_size: style.font_size.unwrap_or(super::TEXTBOX_FONT_SIZE),
        },
        StyleKind::Rect | StyleKind::Ellipse => EmbedShape::Rect {
            rect: geometry.rect?,
            width,
            ellipse: style.kind == StyleKind::Ellipse,
        },
        StyleKind::Line | StyleKind::Arrow => EmbedShape::Line {
            line: geometry.line?,
            width,
            arrow: style.kind == StyleKind::Arrow,
        },
        _ => return None,
    };
    Some((page, shape))
}

#[allow(
    clippy::cast_precision_loss,
    reason = "values of a stroke, within the precision of a page"
)]
const fn float(value: i64) -> f64 {
    value as f64
}

/// Page and strokes of ink from `aa:ink`, in PDF points.
fn ink_shape(annotation: &Annotation, document: &Document) -> Option<(u32, EmbedShape)> {
    let page = annotation_page(annotation).filter(|page| *page < document.page_count())?;
    let strokes = annotation
        .ink
        .as_ref()?
        .strokes
        .iter()
        .map(|stroke| {
            let points = stroke
                .decode()
                .ok()?
                .into_iter()
                .map(|sample| EmbedPoint {
                    x: float(sample.x) / 100.0,
                    y: float(sample.y) / 100.0,
                    pressure: float(sample.pressure) / float(annotate_model::MAX_INK_PRESSURE),
                    azimuth: sample
                        .tilt
                        .map_or(0.0, |(azimuth, _)| float(azimuth) / 1000.0),
                })
                .collect();
            Some(EmbedStroke {
                points,
                width: stroke.width,
                height: stroke.height.unwrap_or(stroke.width),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let pen = match annotation.style.tool {
        Some(InkTool::Marker) => InkPen::Marker,
        Some(InkTool::Fountain) => InkPen::Fountain,
        _ => InkPen::Pen,
    };
    Some((page, EmbedShape::Ink { strokes, pen }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_from_hex() {
        assert_eq!(rgb("#FF0000"), Some([1.0, 0.0, 0.0]));
        assert_eq!(rgb("#ff8000").map(|c| (c[1] * 255.0).round()), Some(128.0));
        assert_eq!(rgb("FF0000"), None);
        assert_eq!(rgb("#FF00"), None);
        assert_eq!(rgb("#GG0000"), None);
        assert_eq!(rgb("#ÄÄÄ"), None);
        assert!(rgb(DEFAULT_COLOR).is_some());
    }
}
