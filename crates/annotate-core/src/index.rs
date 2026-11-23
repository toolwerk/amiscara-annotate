//! Full-text index of a library: reads the text of every PDF on the device in the
//! background and answers searches over all of them.
//!
//! [`LibraryIndex`] keeps a [`TextIndex`] in a cache folder of the device up to date. Its
//! thread `annotate-index` compares the files of the library with what the index holds,
//! reads new and changed PDFs through the file access of the shell, takes their text from
//! a [`RenderWorker`] at [`Priority::Background`] and stores it. A search runs in the
//! calling thread and never waits for indexing.
//!
//! - **PDF:** a path ending in `.pdf` (case ignored) outside [`DATA_FOLDER`].
//! - **Changed:** size or time of change differ from what the index holds.
//! - **Not downloaded:** counted, never asked for. Its old text, if any, stays searchable.
//! - **Not found, read error:** skipped, the next [`LibraryIndex::update`] tries again.
//! - **Password, broken PDF, larger than [`MAX_FILE_BYTES`]:** noted as failed and tried
//!   again only when the file changes.
//!
//! See `docs/index.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use annotate_engine::{JobError, Priority, RenderWorker};
pub use annotate_index::{CharRange, DocumentHits, IndexError, IndexedFile, PageHit, TextIndex};

use crate::library::{DATA_FOLDER, FileEntry, FileError, FileState, LibraryFiles};

/// Name of the index thread.
pub const THREAD_NAME: &str = "annotate-index";

/// Larger files are not indexed: the whole file is read into memory, and on the iPad
/// memory is tight.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// How far the index is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IndexStatus {
    /// PDFs whose current text is in the index.
    pub indexed: u32,
    /// PDFs on the device that still have to be read, including those whose read failed
    /// and is tried again with the next update.
    pub pending: u32,
    /// PDFs whose text cannot be read (password, broken, too large).
    pub failed: u32,
    /// PDFs that are not on the device.
    pub not_downloaded: u32,
    /// `true` while the index thread works.
    pub busy: bool,
}

/// Result of [`LibraryIndex::search`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibrarySearchResult {
    /// Documents with hits, more hit pages first, then by path.
    pub documents: Vec<DocumentHits>,
    /// Number of all documents with a hit, also those beyond the limit.
    pub document_count: u32,
    /// Number of all pages with a hit.
    pub page_count: u32,
    /// PDFs the search could not look into: pending, failed, and not downloaded without an
    /// older text in the index.
    pub not_searched: u32,
}

struct State {
    /// The newest list of files that has not been taken up yet.
    waiting: Option<Vec<FileEntry>>,
    status: IndexStatus,
    /// PDFs a search cannot look into: pending, failed, and not downloaded without an
    /// older text in the index.
    not_searched: u32,
}

struct Shared {
    text: TextIndex,
    files: Arc<dyn LibraryFiles>,
    worker: Arc<RenderWorker>,
    state: Mutex<State>,
    changed: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// `true` if a newer list waits.
    fn outdated(&self) -> bool {
        self.state().waiting.is_some()
    }

    fn set_status(&self, (status, not_searched): (IndexStatus, u32)) {
        let mut state = self.state();
        state.not_searched = not_searched;
        state.status = IndexStatus {
            busy: state.status.busy,
            ..status
        };
        drop(state);
        self.changed.notify_all();
    }
}

/// Full-text index of one library. See the [module docs](self).
///
/// Dropping it stops indexing between two pages and joins the thread.
pub struct LibraryIndex {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for LibraryIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryIndex")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl LibraryIndex {
    /// Opens the index in `dir` and starts its thread. It indexes nothing until the first
    /// [`LibraryIndex::update`].
    pub(crate) fn open(
        worker: Arc<RenderWorker>,
        files: Arc<dyn LibraryFiles>,
        dir: &Path,
    ) -> Result<Self, IndexError> {
        let text = TextIndex::open(dir)?;
        let known = text.files()?;
        let status = IndexStatus {
            indexed: count(known.values().filter(|file| file.failed.is_none())),
            failed: count(known.values().filter(|file| file.failed.is_some())),
            ..IndexStatus::default()
        };
        let shared = Arc::new(Shared {
            text,
            files,
            worker,
            state: Mutex::new(State {
                waiting: None,
                status,
                not_searched: status.failed,
            }),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || run(&thread_shared, known))
            .map_err(|err| IndexError(format!("cannot start {THREAD_NAME}: {err}")))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Hands in the current files of the library, as `Library::refresh` lists them. A list
    /// that has not been taken up yet is replaced. A file being read is finished first,
    /// then the index compares again with the newest list.
    pub fn update(&self, files: Vec<FileEntry>) {
        let mut state = self.shared.state();
        state.waiting = Some(files);
        state.status.busy = true;
        drop(state);
        self.shared.changed.notify_all();
    }

    /// How far the index is.
    pub fn status(&self) -> IndexStatus {
        self.shared.state().status
    }

    /// Searches all indexed pages of the library in the calling thread. Returns up to
    /// `max_documents` documents with their first three hit pages. See
    /// `annotate_index::TextIndex::search` for the rules.
    pub fn search(
        &self,
        query: &str,
        max_documents: u32,
    ) -> Result<LibrarySearchResult, IndexError> {
        let result = self
            .shared
            .text
            .search(query, usize::try_from(max_documents).unwrap_or(usize::MAX))?;
        let not_searched = self.shared.state().not_searched;
        Ok(LibrarySearchResult {
            documents: result.documents,
            document_count: result.document_count,
            page_count: result.page_count,
            not_searched,
        })
    }

    /// All hit pages of the document at `path`, ascending.
    pub fn search_document(&self, query: &str, path: &str) -> Result<Vec<PageHit>, IndexError> {
        self.shared.text.search_document(query, path)
    }

    /// Waits up to `timeout` until the index thread has nothing left to do. `true` if it
    /// is idle.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let state = self.shared.state();
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, timeout, |state| state.status.busy)
            .unwrap_or_else(PoisonError::into_inner);
        !state.status.busy
    }
}

impl Drop for LibraryIndex {
    fn drop(&mut self) {
        // Set under the lock: the thread checks `stop` under it before it sleeps, so the
        // wakeup cannot fall between its check and its wait.
        let state = self.shared.state();
        self.shared.stop.store(true, Ordering::SeqCst);
        drop(state);
        self.shared.changed.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn count<T>(items: impl Iterator<Item = T>) -> u32 {
    u32::try_from(items.count()).unwrap_or(u32::MAX)
}

/// Whether the index reads this file.
fn is_pdf(path: &str) -> bool {
    !path.starts_with(DATA_FOLDER)
        && path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
}

/// Whether the index holds this version of the file, with text or as failed.
fn is_current(known: &BTreeMap<String, IndexedFile>, entry: &FileEntry) -> bool {
    known
        .get(&entry.path)
        .is_some_and(|file| file.size == entry.size && file.modified == entry.modified)
}

/// Status of the index and the number of PDFs a search cannot look into. A PDF that is
/// not downloaded but has an older text in the index counts as searched.
fn status(known: &BTreeMap<String, IndexedFile>, pdfs: &[FileEntry]) -> (IndexStatus, u32) {
    let mut status = IndexStatus::default();
    let mut away_without_text = 0u32;
    for entry in pdfs {
        if entry.state != FileState::Local
            && !known
                .get(&entry.path)
                .is_some_and(|file| file.failed.is_none())
        {
            away_without_text = away_without_text.saturating_add(1);
        }
        let slot = if entry.state != FileState::Local {
            &mut status.not_downloaded
        } else if !is_current(known, entry) {
            &mut status.pending
        } else if known
            .get(&entry.path)
            .is_some_and(|file| file.failed.is_some())
        {
            &mut status.failed
        } else {
            &mut status.indexed
        };
        *slot = slot.saturating_add(1);
    }
    let not_searched = status
        .pending
        .saturating_add(status.failed)
        .saturating_add(away_without_text);
    (status, not_searched)
}

/// Loop of the index thread.
fn run(shared: &Shared, mut known: BTreeMap<String, IndexedFile>) {
    loop {
        let list = {
            let state = shared.state();
            let mut state = shared
                .changed
                .wait_while(state, |state| {
                    state.waiting.is_none() && !shared.stop.load(Ordering::SeqCst)
                })
                .unwrap_or_else(PoisonError::into_inner);
            if shared.stopping() {
                return;
            }
            state.waiting.take()
        };
        if let Some(list) = list {
            reconcile(shared, &mut known, list);
        }
        if shared.stopping() {
            return;
        }
        let mut state = shared.state();
        if state.waiting.is_none() {
            state.status.busy = false;
        }
        drop(state);
        shared.changed.notify_all();
    }
}

/// Brings the index in line with `list`. Returns early when stopping or when a newer list
/// waits.
fn reconcile(shared: &Shared, known: &mut BTreeMap<String, IndexedFile>, list: Vec<FileEntry>) {
    let pdfs: Vec<FileEntry> = list.into_iter().filter(|e| is_pdf(&e.path)).collect();
    let listed: BTreeSet<&str> = pdfs.iter().map(|e| e.path.as_str()).collect();
    let gone: Vec<String> = known
        .keys()
        .filter(|path| !listed.contains(path.as_str()))
        .cloned()
        .collect();
    for path in gone {
        // A failure leaves the entry, the next update tries again.
        if shared.text.remove(&path).is_ok() {
            known.remove(&path);
        }
    }
    shared.set_status(status(known, &pdfs));

    let todo: Vec<&FileEntry> = pdfs
        .iter()
        .filter(|e| e.state == FileState::Local && !is_current(known, e))
        .collect();
    for entry in todo {
        if shared.stopping() {
            return;
        }
        let stored = match read_text(shared, entry) {
            Outcome::Text(pages) => shared
                .text
                .put(&entry.path, entry.size, entry.modified, &pages)
                .map(|()| None),
            Outcome::Failed(reason) => shared
                .text
                .put_failed(&entry.path, entry.size, entry.modified, &reason)
                .map(|()| Some(reason)),
            Outcome::Skipped => {
                if shared.outdated() {
                    return;
                }
                continue;
            }
            Outcome::Stopped => return,
        };
        let Ok(failed) = stored else {
            // The index cannot store (disk full, writer gone): reading on would read every
            // file for nothing. The next update tries again.
            return;
        };
        known.insert(
            entry.path.clone(),
            IndexedFile {
                size: entry.size,
                modified: entry.modified,
                failed,
            },
        );
        shared.set_status(status(known, &pdfs));
        if shared.outdated() {
            return;
        }
    }
}

enum Outcome {
    /// The text of every page.
    Text(Vec<String>),
    /// The text cannot be read, with the reason.
    Failed(String),
    /// Not readable right now, tried again with the next update.
    Skipped,
    /// The index is stopping.
    Stopped,
}

fn job_outcome(err: JobError) -> Outcome {
    match err {
        JobError::Stopped | JobError::Cancelled => Outcome::Stopped,
        other => Outcome::Failed(other.to_string()),
    }
}

/// Reads the text of every page of one PDF.
fn read_text(shared: &Shared, entry: &FileEntry) -> Outcome {
    if entry.size > MAX_FILE_BYTES {
        return Outcome::Failed(format!("larger than {} MiB", MAX_FILE_BYTES >> 20));
    }
    let bytes = match shared.files.read_from(&entry.path, 0) {
        Ok(bytes) => bytes,
        Err(FileError::NotFound | FileError::NotDownloaded | FileError::Io(_)) => {
            return Outcome::Skipped;
        }
    };
    if shared.stopping() {
        return Outcome::Stopped;
    }
    let worker = &shared.worker;
    let doc = match worker
        .open_bytes_with(bytes, None, Priority::Background)
        .wait()
    {
        Ok(doc) => doc,
        Err(err) => return job_outcome(err),
    };
    let outcome = (|| {
        let pages = match worker.page_count_with(doc, Priority::Background).wait() {
            Ok(pages) => pages,
            Err(err) => return job_outcome(err),
        };
        let mut texts = Vec::new();
        for page in 0..pages {
            if shared.stopping() {
                return Outcome::Stopped;
            }
            match worker.page_text(doc, page, Priority::Background).wait() {
                Ok(text) => texts.push(text.text()),
                Err(err) => return job_outcome(err),
            }
        }
        Outcome::Text(texts)
    })();
    // Closing runs before every waiting request, its result is of no use here.
    drop(worker.close(doc));
    outcome
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::library::LibraryFiles;
    use crate::session::Session;
    use crate::testing::{FakeFiles, pdfium_library, text_pdf};

    type TestResult = Result<(), Box<dyn Error>>;

    const WAIT: Duration = Duration::from_secs(60);

    /// A cache folder of its own, removed again when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "amiscara-annotate-core-index-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Fixture {
        session: Session,
        files: Arc<FakeFiles>,
        dir: TempDir,
    }

    impl Fixture {
        fn new() -> Result<Self, Box<dyn Error>> {
            Ok(Self {
                session: Session::new(&pdfium_library()?)?,
                files: Arc::new(FakeFiles::default()),
                dir: TempDir::new(),
            })
        }

        fn put(&self, path: &str, pages: &[&str]) {
            self.files
                .put_bytes(path, text_pdf(pages), FileState::Local);
        }

        fn open(&self) -> Result<LibraryIndex, Box<dyn Error>> {
            let files = Arc::clone(&self.files) as Arc<dyn LibraryFiles>;
            Ok(self.session.open_index(files, &self.dir.0)?)
        }

        /// Hands the current listing to the index and waits until it is done.
        fn sync(&self, index: &LibraryIndex) -> TestResult {
            index.update(self.files.list()?);
            if index.wait_idle(WAIT) {
                Ok(())
            } else {
                Err("index did not become idle".into())
            }
        }
    }

    fn paths(index: &LibraryIndex, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
        Ok(index
            .search(query, 100)?
            .documents
            .into_iter()
            .map(|d| d.path)
            .collect())
    }

    #[test]
    fn finds_words_in_two_pdfs() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Erste Seite", "Gemeinsames Wort hier"]);
        fx.put("Ordner/b.PDF", &["Gemeinsames Wort dort"]);
        fx.put("notiz.txt", &["Gemeinsames"]);
        fx.put("Amiscara Annotate/x.pdf", &["Gemeinsames"]);
        let index = fx.open()?;
        fx.sync(&index)?;

        let result = index.search("gemeinsam", 10)?;
        let found: Vec<_> = result
            .documents
            .iter()
            .map(|d| (d.path.as_str(), d.pages[0].page))
            .collect();
        assert_eq!(found, [("Ordner/b.PDF", 0), ("a.pdf", 1)]);
        assert_eq!(result.not_searched, 0);
        let hit = &result.documents[1].pages[0];
        assert_eq!((hit.char_start, hit.char_count), (0, 11));
        let status = index.status();
        assert_eq!((status.indexed, status.pending, status.busy), (2, 0, false));
        Ok(())
    }

    #[test]
    fn finds_umlauts_without_them() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Der Schätzer ist gut"]);
        let index = fx.open()?;
        fx.sync(&index)?;
        assert_eq!(paths(&index, "Schatzer")?, ["a.pdf"]);
        let hits = index.search_document("schätzer", "a.pdf")?;
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].char_start, hits[0].char_count), (4, 8));
        Ok(())
    }

    #[test]
    fn a_changed_file_is_indexed_again() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["altes Wort"]);
        let index = fx.open()?;
        fx.sync(&index)?;
        assert_eq!(paths(&index, "altes")?, ["a.pdf"]);

        fx.put("a.pdf", &["neues Wort"]);
        fx.sync(&index)?;
        assert_eq!(paths(&index, "neues")?, ["a.pdf"]);
        assert!(paths(&index, "altes")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_deleted_file_has_no_hits() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Wort"]);
        fx.put("b.pdf", &["Wort"]);
        let index = fx.open()?;
        fx.sync(&index)?;
        fx.files.remove("a.pdf");
        fx.sync(&index)?;
        assert_eq!(paths(&index, "wort")?, ["b.pdf"]);
        assert_eq!(index.status().indexed, 1);
        Ok(())
    }

    #[test]
    fn an_evicted_file_is_counted_and_not_fetched() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Wort"]);
        fx.files
            .put_bytes("away.pdf", text_pdf(&["Wort"]), FileState::NotDownloaded);
        let index = fx.open()?;
        fx.sync(&index)?;
        assert_eq!(paths(&index, "wort")?, ["a.pdf"]);
        assert_eq!(index.status().not_downloaded, 1);
        assert_eq!(index.search("wort", 10)?.not_searched, 1);
        assert!(fx.files.downloads().is_empty(), "no download asked for");
        assert_eq!(fx.files.reads(), 1, "only the local file read");
        Ok(())
    }

    #[test]
    fn an_evicted_file_with_older_text_stays_searchable() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Wort"]);
        let index = fx.open()?;
        fx.sync(&index)?;
        fx.files.with(|fake| {
            if let Some(file) = fake.files.get_mut("a.pdf") {
                file.1 = FileState::NotDownloaded;
            }
        });
        fx.sync(&index)?;
        let result = index.search("wort", 10)?;
        assert_eq!(result.document_count, 1);
        assert_eq!(result.not_searched, 0);
        assert_eq!(index.status().not_downloaded, 1);
        Ok(())
    }

    #[test]
    fn a_broken_file_is_failed_and_not_read_again() -> TestResult {
        let fx = Fixture::new()?;
        fx.files.put("broken.pdf", "kein PDF", FileState::Local);
        let index = fx.open()?;
        fx.sync(&index)?;
        let status = index.status();
        assert_eq!((status.failed, status.pending), (1, 0));
        assert_eq!(index.search("x", 10)?.not_searched, 1);
        let reads = fx.files.reads();
        fx.sync(&index)?;
        assert_eq!(fx.files.reads(), reads, "not read again");

        fx.put("broken.pdf", &["jetzt lesbar"]);
        fx.sync(&index)?;
        assert_eq!(paths(&index, "lesbar")?, ["broken.pdf"]);
        assert_eq!(index.status().failed, 0);
        Ok(())
    }

    #[test]
    fn a_read_error_is_tried_again_with_the_next_update() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Wort"]);
        fx.files.with(|fake| {
            fake.read_errors
                .insert("a.pdf".into(), FileError::Io("busy".into()))
        });
        let index = fx.open()?;
        fx.sync(&index)?;
        assert_eq!(index.status().pending, 1);
        fx.files.with(|fake| fake.read_errors.clear());
        fx.sync(&index)?;
        assert_eq!(paths(&index, "wort")?, ["a.pdf"]);
        assert_eq!(index.status().pending, 0);
        Ok(())
    }

    #[test]
    fn reopening_reads_nothing_again() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Wort"]);
        fx.put("b.pdf", &["Wort"]);
        {
            let index = fx.open()?;
            fx.sync(&index)?;
        }
        let reads = fx.files.reads();
        let index = fx.open()?;
        assert_eq!(index.status().indexed, 2);
        fx.sync(&index)?;
        assert_eq!(fx.files.reads(), reads, "nothing read after reopening");
        assert_eq!(paths(&index, "wort")?, ["a.pdf", "b.pdf"]);
        Ok(())
    }

    #[test]
    fn a_broken_schema_version_rebuilds_the_index() -> TestResult {
        let fx = Fixture::new()?;
        fx.put("a.pdf", &["Wort"]);
        {
            let index = fx.open()?;
            fx.sync(&index)?;
        }
        std::fs::write(fx.dir.0.join("schema-version"), "kaputt")?;
        let reads = fx.files.reads();
        let index = fx.open()?;
        assert_eq!(index.status().indexed, 0);
        fx.sync(&index)?;
        assert_eq!(fx.files.reads(), reads + 1, "read again after the rebuild");
        assert_eq!(paths(&index, "wort")?, ["a.pdf"]);
        Ok(())
    }

    #[test]
    fn pdf_paths() {
        assert!(is_pdf("a.pdf"));
        assert!(is_pdf("Ordner/B.PdF"));
        assert!(!is_pdf("a.pdf.txt"));
        assert!(!is_pdf("pdf"));
        assert!(!is_pdf("Amiscara Annotate/cache/a.pdf"));
    }
}
