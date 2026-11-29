//! Choosing the document of a file that may be one of several (#164; data concept,
//! section 4, „Mehrdeutig“): [`LibraryMarkups::candidates`] lists them, and
//! [`LibraryMarkups::choose`] makes the file the document the user chose, a copy of it, or a
//! new document.

use std::collections::HashSet;
use std::sync::PoisonError;

use annotate_model::ObjectId;
use annotate_store::normalize_path;

use super::{DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError};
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
        let present = self.elsewhere(handle)?;
        let rows = self.store.documents()?;
        let mut listed = Vec::new();
        for doc in candidates {
            let mut path = None;
            let mut lies = false;
            for row in &rows {
                if self.store.canonical(row.id)? != doc {
                    continue;
                }
                lies |= present.contains(&row.path_nfc);
                if row.id == doc || path.is_none() {
                    path = Some(row.path.clone());
                }
            }
            let Some(path) = path else {
                continue;
            };
            listed.push(Candidate {
                doc,
                path,
                pages: self.pages_of(doc)?,
                annotations: u32::try_from(self.store.annotations(doc)?.len()).unwrap_or(u32::MAX),
                present: lies,
            });
        }
        Ok(listed)
    }

    /// The paths of the library in normalization form C, without the path of the file of
    /// `handle`: a document lies elsewhere only at another path, as in recognizing a copy.
    fn elsewhere(&self, handle: &DocumentHandle) -> Result<HashSet<String>, MarkupError> {
        let here = normalize_path(&handle.facts.path);
        Ok(self
            .files
            .list()
            .map_err(DocumentError::File)?
            .iter()
            .map(|entry| normalize_path(&entry.path))
            .filter(|path| *path != here)
            .collect())
    }

    /// Makes the ambiguous file of `handle` the document `doc` the user chose, or with
    /// `None` a new document without annotations, and returns its status afterwards:
    ///
    /// - a document whose file still lies at another path: the file is a copy of it
    ///   ([`DocumentStatus::Copy`], to take over with [`Self::adopt_copy`]); nothing is
    ///   written.
    /// - a missing document: the file is its new version. Its path, hash, size, pages,
    ///   PDF id and fingerprint become those of the file and the hash joins its known
    ///   versions (data concept, section 4), so every device knows the file afterwards.
    ///   [`Self::reanchor`] then anchors its markups in the file. A library open
    ///   read-only writes nothing and keeps the choice for `handle` only.
    /// - `None`: the file becomes a document of its own, at once, so it is not asked
    ///   again.
    ///
    /// A file that is no longer ambiguous (chosen through this handle before) keeps its
    /// status, and nothing is written.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] if `doc` is no candidate, [`MarkupError::Document`] if the
    /// listing fails, [`MarkupError::Store`] if writing fails.
    pub fn choose(
        &self,
        handle: &DocumentHandle,
        doc: Option<ObjectId>,
    ) -> Result<DocumentStatus, MarkupError> {
        // Listed before the lock of the handle: the shell reads its status on the main thread.
        let present = self.elsewhere(handle)?;
        let mut status = handle.lock();
        let DocumentStatus::Ambiguous { candidates } = &*status else {
            return Ok(status.clone());
        };
        let _registering = self
            .registering
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(doc) = doc else {
            let doc = match self.registered(&handle.facts)? {
                Some(doc) => doc,
                None => self.store.register(&handle.facts)?,
            };
            *status = DocumentStatus::Document(doc);
            return Ok(status.clone());
        };
        if !candidates.contains(&doc) {
            return Err(MarkupError::Invalid(format!("{doc} is no candidate")));
        }
        let mut lies = false;
        for row in self.store.documents()? {
            if self.store.canonical(row.id)? == doc && present.contains(&row.path_nfc) {
                lies = true;
                break;
            }
        }
        if lies {
            *status = DocumentStatus::Copy { original: doc };
            return Ok(status.clone());
        }
        let pages = self.pages_of(doc)?;
        self.take_version(handle, doc)?;
        if let Some(pages) = pages {
            let _ = handle.chosen_from.set(pages);
        }
        handle
            .new_version
            .store(true, std::sync::atomic::Ordering::Relaxed);
        *status = DocumentStatus::Document(doc);
        Ok(status.clone())
    }
}
