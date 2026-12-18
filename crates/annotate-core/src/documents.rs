//! Recognizing documents in the core (data concept, section 4): the core reads what a file
//! tells about itself and lets the store decide which document it is.
//!
//! [`document_facts`] reads a PDF through the file access of the library and a render
//! worker at the lowest priority: hash, size, pages, PDF id, text fingerprint of the first
//! pages and the embedded id. [`reconcile`] goes over the documents of the library after
//! the listing changed: a document gone from its path is looked for among the files of
//! the same size, a moved one gets its new path, the rest stays missing with its companion
//! data. The app calls it once the store is wired to it (#27).

use std::collections::BTreeSet;
use std::fmt;

use annotate_engine::{JobError, Priority, RenderWorker};
use annotate_model::document::hex;
use annotate_model::{EMBEDDED_ID_KEY, MAX_PDF_ID_BYTES, ObjectId};
use annotate_pdfwrite::{BASE_KEY, PREV_KEY, own_base};
use annotate_store::{
    DocumentFacts, FINGERPRINT_PAGES, LibraryStore, Recognition, StoreError, sha256_hex,
    text_fingerprint,
};

use crate::index::MAX_FILE_BYTES;
use crate::library::{FileError, LibraryFiles};
use crate::session::Session;

/// Why the facts of a file or the documents of a library could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentError {
    /// Reading the file or the listing failed; [`FileError::NotDownloaded`] for an
    /// evicted file.
    File(FileError),
    /// The file is larger than [`MAX_FILE_BYTES`].
    TooLarge(u64),
    /// The engine cannot read the PDF (broken, password, stopped).
    Engine(JobError),
    /// The store failed.
    Store(StoreError),
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(err) => err.fmt(f),
            Self::TooLarge(size) => write!(
                f,
                "file has {size} bytes, at most {} MiB are read",
                MAX_FILE_BYTES >> 20
            ),
            Self::Engine(err) => err.fmt(f),
            Self::Store(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for DocumentError {}

impl From<FileError> for DocumentError {
    fn from(err: FileError) -> Self {
        Self::File(err)
    }
}

impl From<JobError> for DocumentError {
    fn from(err: JobError) -> Self {
        Self::Engine(err)
    }
}

impl From<StoreError> for DocumentError {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

/// Reads the facts of the PDF at `path` (relative to the library) through `files`, with
/// the engine of `worker` at [`Priority::Background`].
///
/// The embedded id counts only as `urn:uuid:` with a UUID; any other text in
/// `/AmiscaraDocID` is ignored. The content base (`/AmiscaraBase`) counts only while the
/// file still ends with the last update of the app (`/AmiscaraPrev`, #48); checking that
/// hashes the bytes before that update once more, only for a file with the mark. A PDF id longer than [`MAX_PDF_ID_BYTES`] counts as
/// missing, as the format takes no longer one.
///
/// # Errors
///
/// [`DocumentError::File`] if the file cannot be read, [`DocumentError::TooLarge`] above
/// [`MAX_FILE_BYTES`], [`DocumentError::Engine`] if the engine cannot open or read it.
pub fn document_facts(
    worker: &RenderWorker,
    files: &dyn LibraryFiles,
    path: &str,
) -> Result<DocumentFacts, DocumentError> {
    let bytes = files.read_from(path, 0)?;
    let size = bytes.len() as u64;
    if size > MAX_FILE_BYTES {
        return Err(DocumentError::TooLarge(size));
    }
    let sha256 = sha256_hex(&bytes);
    // Kept for the content base, only if the mark can stand in the file: the update of the
    // app writes its info dictionary uncompressed.
    let kept = bytes
        .windows(PREV_KEY.len())
        .any(|part| part == PREV_KEY.as_bytes())
        .then(|| bytes.clone());
    let doc = worker
        .open_bytes_with(bytes, None, Priority::Background)
        .wait()?;
    let read = (|| -> Result<DocumentFacts, DocumentError> {
        let pages = worker.page_count_with(doc, Priority::Background).wait()?;
        let mut texts = Vec::new();
        for page in 0..pages.min(u32::try_from(FINGERPRINT_PAGES).unwrap_or(u32::MAX)) {
            texts.push(
                worker
                    .page_text(doc, page, Priority::Background)
                    .wait()?
                    .text(),
            );
        }
        let pdfid = worker
            .file_id(doc, Priority::Background)
            .wait()?
            .filter(|bytes| bytes.len() <= MAX_PDF_ID_BYTES)
            .map(|bytes| hex(&bytes));
        let embedded = worker
            .info_text(doc, EMBEDDED_ID_KEY, Priority::Background)
            .wait()?
            .and_then(|text| text.trim().parse::<ObjectId>().ok());
        let content_base = match (&kept, embedded) {
            (Some(kept), Some(_)) => {
                let info = |key| worker.info_text(doc, key, Priority::Background).wait();
                match (info(PREV_KEY)?, info(BASE_KEY)?) {
                    (Some(mark), Some(base)) => own_base(kept, &mark, &base),
                    _ => None,
                }
            }
            _ => None,
        };
        Ok(DocumentFacts {
            path: path.to_owned(),
            sha256,
            size,
            pages,
            pdfid,
            fingerprint: text_fingerprint(&texts),
            embedded,
            content_base,
        })
    })();
    // Closing runs before every waiting request; its result is of no use here.
    drop(worker.close(doc));
    read
}

impl Session {
    /// [`document_facts`] with the render worker of this session at the lowest priority,
    /// so reading never delays a document on screen.
    ///
    /// # Errors
    ///
    /// As [`document_facts`].
    pub fn document_facts(
        &self,
        files: &dyn LibraryFiles,
        path: &str,
    ) -> Result<DocumentFacts, DocumentError> {
        document_facts(&self.index_worker(), files, path)
    }
}

/// Whether the file of a document lies at its path, after [`reconcile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentPresence {
    /// The file lies at `path` (evicted files included).
    Present { doc: ObjectId, path: String },
    /// The file lies at none of its paths, `path` is the last known one. The companion
    /// data stays.
    Missing { doc: ObjectId, path: String },
}

/// Goes over the documents of the library behind `store` and `files`: a document gone
/// from its path is looked for among the files that may be it
/// ([`annotate_store::MissingDocument::candidates`]); found there, the store writes its
/// new path. Returns every document by the id that counts, ordered by id.
///
/// A candidate that cannot be read is passed over.
///
/// # Errors
///
/// [`DocumentError::File`] if the listing fails, [`DocumentError::Store`] if the store
/// does.
pub fn reconcile(
    store: &LibraryStore,
    session: &Session,
    files: &dyn LibraryFiles,
) -> Result<Vec<DocumentPresence>, DocumentError> {
    let listing = files.list()?;
    for missing in store.missing(&listing)? {
        for candidate in &missing.candidates {
            let Ok(facts) = session.document_facts(files, candidate) else {
                continue;
            };
            if let Recognition::Moved { doc, .. } = store.recognize(&facts, &listing)?
                && doc == missing.doc
            {
                break;
            }
        }
    }
    let still = store.missing(&listing)?;
    let mut presence: Vec<DocumentPresence> = Vec::new();
    let mut seen = BTreeSet::new();
    for row in store.documents()? {
        let doc = store.canonical(row.id)?;
        if !seen.insert(doc) {
            continue;
        }
        let entry = match still.iter().find(|missing| missing.doc == doc) {
            Some(missing) => DocumentPresence::Missing {
                doc,
                path: missing.path.clone(),
            },
            None => {
                let path = store.document(doc)?.map_or(row.path, |main| main.path);
                DocumentPresence::Present { doc, path }
            }
        };
        presence.push(entry);
    }
    presence.sort_by_key(|entry| match entry {
        DocumentPresence::Present { doc, .. } | DocumentPresence::Missing { doc, .. } => *doc,
    });
    Ok(presence)
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use annotate_model::{ObjectType, Op};
    use annotate_store::{
        Change, DeviceIdentity, FsFiles, LibraryStore, SystemClock, WallClock, create_library_files,
    };
    use serde_json::json;

    use super::*;
    use crate::testing::{pdfium_library, text_pdf_with};

    type TestResult = Result<(), Box<dyn Error>>;

    const EMBEDDED: &str = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b";

    /// A folder of its own, removed again when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "amiscara-annotate-core-documents-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Three pages with enough text for a fingerprint.
    fn pages() -> Vec<String> {
        (1..=3)
            .map(|n| format!("Kapitel {n}: {}", "Varianz und Mittelwert. ".repeat(10)))
            .collect()
    }

    fn pdf(id: Option<&[u8]>, embedded: Option<&str>) -> Vec<u8> {
        let pages = pages();
        let refs: Vec<&str> = pages.iter().map(String::as_str).collect();
        text_pdf_with(&refs, id, embedded)
    }

    #[test]
    fn facts_of_a_pdf() -> TestResult {
        let dir = TempDir::new();
        let root = dir.0.join("library");
        fs::create_dir_all(&root)?;
        let files = FsFiles::new(&root);
        let session = Session::new(&pdfium_library()?)?;
        let bytes = pdf(Some(&[0xa1, 0x00, 0xff]), Some(EMBEDDED));
        fs::write(root.join("Skript.pdf"), &bytes)?;
        let facts = session.document_facts(&files, "Skript.pdf")?;
        assert_eq!(facts.path, "Skript.pdf");
        assert_eq!(facts.sha256, sha256_hex(&bytes));
        assert_eq!(facts.size, bytes.len() as u64);
        assert_eq!(facts.pages, 3);
        assert_eq!(facts.pdfid.as_deref(), Some("a100ff"));
        assert_eq!(facts.embedded, Some(EMBEDDED.parse()?));
        let texts: Vec<String> = pages();
        assert_eq!(facts.fingerprint, text_fingerprint(&texts));
        assert!(facts.fingerprint.is_some());

        // A PDF id longer than the format takes, an embedded text that is no document id,
        // too little text.
        fs::write(
            root.join("kurz.pdf"),
            text_pdf_with(&["Kurz"], Some(&[1; 300]), Some("irgendwas")),
        )?;
        let facts = session.document_facts(&files, "kurz.pdf")?;
        assert_eq!(
            (facts.pdfid, facts.embedded, facts.fingerprint),
            (None, None, None)
        );

        // Missing and broken files.
        assert_eq!(
            session.document_facts(&files, "fehlt.pdf"),
            Err(DocumentError::File(FileError::NotFound))
        );
        fs::write(root.join("kaputt.pdf"), b"kein PDF")?;
        assert!(matches!(
            session.document_facts(&files, "kaputt.pdf"),
            Err(DocumentError::Engine(_))
        ));
        Ok(())
    }

    #[test]
    fn renaming_and_moving_keep_the_annotations() -> TestResult {
        let dir = TempDir::new();
        let root = dir.0.join("library");
        fs::create_dir_all(&root)?;
        let files = Arc::new(FsFiles::new(&root));
        create_library_files(&*files)?;
        let identity = Arc::new(DeviceIdentity::open(&dir.0.join("data"))?);
        let store = LibraryStore::open(
            Arc::clone(&files) as Arc<dyn LibraryFiles>,
            identity,
            Arc::new(SystemClock) as Arc<dyn WallClock>,
            &dir.0.join("cache"),
        )?;
        let session = Session::new(&pdfium_library()?)?;
        fs::write(root.join("Skript.pdf"), pdf(Some(&[7, 7, 7]), None))?;

        // First companion data: the document gets its id.
        let facts = session.document_facts(&*files, "Skript.pdf")?;
        let listing = files.list()?;
        assert_eq!(store.recognize(&facts, &listing)?, Recognition::Unknown);
        let doc = store.register(&facts)?;
        let annotation: ObjectId = "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f".parse()?;
        let data = json!({
            "@context": ["http://www.w3.org/ns/anno.jsonld", { "aa": "https://staude.net/ns/amiscara-annotate/v1#" }],
            "id": annotation.to_string(),
            "type": "Annotation",
            "motivation": "highlighting",
            "created": "2026-11-20T14:03:11Z",
            "creator": { "type": "Person", "aa:device": "urn:uuid:01937b00-0000-7000-8000-000000000001" },
            "target": { "source": doc.to_string(), "selector": [{ "type": "FragmentSelector", "value": "page=1" }] },
            "aa:style": { "kind": "highlight", "color": "#ffd400" },
        });
        let serde_json::Value::Object(data) = data else {
            return Err("no object".into());
        };
        store.write(Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id: annotation,
            doc: Some(doc),
            base: None,
            data: Some(data),
        })?;
        assert_eq!(
            reconcile(&store, &session, &*files)?,
            [DocumentPresence::Present {
                doc,
                path: "Skript.pdf".into()
            }]
        );

        // Renamed and moved into a folder outside the app.
        fs::create_dir_all(root.join("Kurs"))?;
        fs::rename(root.join("Skript.pdf"), root.join("Kurs/Kapitel 1.pdf"))?;
        assert_eq!(
            reconcile(&store, &session, &*files)?,
            [DocumentPresence::Present {
                doc,
                path: "Kurs/Kapitel 1.pdf".into()
            }]
        );
        let annotations = store.annotations(doc)?;
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].id(), annotation);
        let facts = session.document_facts(&*files, "Kurs/Kapitel 1.pdf")?;
        assert_eq!(
            store.recognize(&facts, &files.list()?)?,
            Recognition::Known { doc }
        );

        // Gone: missing, the companion data stays.
        fs::remove_file(root.join("Kurs/Kapitel 1.pdf"))?;
        assert_eq!(
            reconcile(&store, &session, &*files)?,
            [DocumentPresence::Missing {
                doc,
                path: "Kurs/Kapitel 1.pdf".into()
            }]
        );
        assert_eq!(store.annotations(doc)?.len(), 1);
        Ok(())
    }
}
