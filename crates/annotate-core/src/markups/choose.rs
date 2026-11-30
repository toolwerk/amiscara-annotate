//! Choosing the document of a file that may be one of several (#164; data concept,
//! section 4, „Mehrdeutig“): [`LibraryMarkups::candidates`] lists them, and
//! [`LibraryMarkups::choose`] makes the file the document the user chose, a copy of it, or a
//! new document.

use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use annotate_model::ObjectId;
use annotate_store::FileEntry;

use super::{Chosen, DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError};
use crate::documents::DocumentError;

/// A document a file may be, as the choice shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The id that counts.
    pub doc: ObjectId,
    /// Its path in the library.
    pub path: String,
    /// Pages of its version as stored.
    pub pages: Option<u32>,
    /// Its annotations outside the trash, of the whole group.
    pub annotations: u32,
    /// Whether a file of it still lies at one of its paths other than the path of this
    /// file: choosing it makes this file a copy.
    pub present: bool,
}

impl LibraryMarkups {
    /// The documents the file of `handle` may be, ordered by id; empty unless it is
    /// ambiguous. Lists the library once; writes nothing.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Document`] if the listing fails, [`MarkupError::Store`] if the local
    /// state fails.
    pub fn candidates(&self, handle: &DocumentHandle) -> Result<Vec<Candidate>, MarkupError> {
        let DocumentStatus::Ambiguous { candidates } = handle.status() else {
            return Ok(Vec::new());
        };
        let listing = self.listing()?;
        let mut listed = Vec::new();
        for doc in candidates {
            // A candidate gone in the meantime (trash) is left out.
            let Some(row) = self.store.document(doc)? else {
                continue;
            };
            listed.push(Candidate {
                doc,
                path: row.path,
                pages: self.pages_of(doc)?,
                annotations: u32::try_from(self.store.annotations(doc)?.len()).unwrap_or(u32::MAX),
                present: self
                    .store
                    .lies_elsewhere(doc, &handle.facts.path, &listing)?,
            });
        }
        Ok(listed)
    }

    /// The current listing of the library.
    fn listing(&self) -> Result<Vec<FileEntry>, MarkupError> {
        Ok(self.files.list().map_err(DocumentError::File)?)
    }

    /// Makes the ambiguous file of `handle` the document `doc` the user chose, or with
    /// `None` a new document without annotations, and returns its status afterwards:
    ///
    /// - a document that still lies at another path (as recognizing tells a copy,
    ///   [`annotate_store::LibraryStore::lies_elsewhere`]): the file is a copy of it
    ///   ([`DocumentStatus::Copy`], to take over with [`Self::adopt_copy`]); nothing is
    ///   written.
    /// - a missing document: the file is its new version. Its path, hash, size, pages,
    ///   PDF id and fingerprint become those of the file and the hash joins its known
    ///   versions (data concept, section 4), so every device knows the file afterwards.
    ///   [`Self::reanchor`] then anchors its markups in the file, starting from the
    ///   version the document pointed to before. A library open read-only writes nothing
    ///   and keeps the choice for `handle` only.
    /// - `None`: the file becomes a document of its own, at once, so it is not asked
    ///   again.
    ///
    /// If the file became a document through another handle in the meantime (the file in
    /// two halves), that document counts and nothing is written, so one file never gets
    /// two documents. A file that is no longer ambiguous keeps its status.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] if `doc` is no candidate or no longer lives,
    /// [`MarkupError::Document`] if the listing fails, [`MarkupError::Store`] if writing
    /// fails.
    pub fn choose(
        &self,
        handle: &DocumentHandle,
        doc: Option<ObjectId>,
    ) -> Result<DocumentStatus, MarkupError> {
        // Listed before the lock of the handle: the shell reads its status on the main thread.
        let listing = self.listing()?;
        let mut status = handle.lock();
        let DocumentStatus::Ambiguous { candidates } = &*status else {
            return Ok(status.clone());
        };
        let _registering = self
            .registering
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(doc) = self.registered(&handle.facts)? {
            *status = DocumentStatus::Document(doc);
            return Ok(status.clone());
        }
        let Some(doc) = doc else {
            let doc = self.store.register(&handle.facts)?;
            *status = DocumentStatus::Document(doc);
            return Ok(status.clone());
        };
        if !candidates.contains(&doc) {
            return Err(MarkupError::Invalid(format!("{doc} is no candidate")));
        }
        // Since recognizing, another device may have moved it to the trash or joined it with
        // another document: then the one that counts, if it lives.
        let doc = self.store.canonical(doc)?;
        if self.store.document(doc)?.is_none() {
            return Err(MarkupError::Invalid(format!(
                "{doc} is no document any more"
            )));
        }
        if self
            .store
            .lies_elsewhere(doc, &handle.facts.path, &listing)?
        {
            *status = DocumentStatus::Copy { original: doc };
            return Ok(status.clone());
        }
        let before = Chosen {
            pages: self.pages_of(doc)?,
            sha256: self.store.document(doc)?.map(|row| row.sha256),
        };
        self.take_version(handle, doc)?;
        let _ = handle.chosen.set(before);
        handle.new_version.store(true, Ordering::Relaxed);
        *status = DocumentStatus::Document(doc);
        Ok(status.clone())
    }
}
