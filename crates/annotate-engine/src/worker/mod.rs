//! Render worker: one thread owns the [`PdfEngine`] and runs every engine call in turn.
//!
//! PDFium does not allow concurrent calls, while the app asks for tiles, thumbnails and text
//! from many places at once. [`RenderWorker`] takes these requests from any thread, orders
//! them by [`Priority`] (first in, first out within a priority) and returns a [`Ticket`] per
//! request. Closing a document runs before every waiting request.
//!
//! - **Cancel:** [`Ticket::cancel`] or dropping a ticket before its result was taken. A
//!   cancelled request never yields a result. If it is still waiting, the engine is not
//!   called; if it is running, its result is discarded. A tile rendered for a cancelled
//!   request still goes into the cache.
//! - **Tiles:** pages are rendered in tiles of [`TILE_SIZE`] pixels ([`TileGrid`]).
//! - **Cache:** rendered tiles stay in memory up to [`WorkerConfig::cache_bytes`], least
//!   recently used first out. A cached tile is answered in the calling thread without a job.
//! - **Stop:** [`RenderWorker::shutdown`] or dropping the worker ends waiting requests with
//!   [`JobError::Stopped`], lets the running one finish and joins the thread.

mod cache;
mod queue;
mod sizes;
mod tiling;

use std::collections::HashMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub use cache::CacheUsage;
pub use tiling::{TILE_SIZE, TileCoord, TileGrid, TileKey, TileRect};

use crate::PdfEngine;
use crate::error::EngineError;
use crate::types::{self, PageSize, PageText, SearchHit, SearchOptions, Tile};
use cache::TileCache;
use queue::Queue;
use sizes::PageSizes;

/// Name of the worker thread.
pub const THREAD_NAME: &str = "annotate-render";

/// Default size limit of the tile cache: 256 MiB.
pub const DEFAULT_CACHE_BYTES: usize = 256 * 1024 * 1024;

/// Handle of a document opened through a [`RenderWorker`]. The worker never reuses an id.
///
/// Independent of the engine's [`types::DocumentId`]: the mapping lives only in the worker
/// thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorkerDocument(pub u64);

/// Urgency of a request. Higher priorities overtake waiting lower ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Priority {
    /// Tiles on screen, opening documents and page sizes. Highest.
    Visible,
    /// Page thumbnails.
    Thumbnail,
    /// Text for the index and for anchoring, search. Lowest, and the default.
    #[default]
    Background,
}

/// Rank in the queue: closing first, then by priority.
const RANK_CLOSE: u8 = 4;

impl Priority {
    fn rank(self) -> u8 {
        match self {
            Self::Visible => 3,
            Self::Thumbnail => 2,
            Self::Background => 1,
        }
    }
}

/// Settings of a [`RenderWorker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerConfig {
    /// Size limit of the in-memory tile cache in bytes. `0` turns the cache off.
    pub cache_bytes: usize,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            cache_bytes: DEFAULT_CACHE_BYTES,
        }
    }
}

/// Error of a worker request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    /// The request was cancelled.
    Cancelled,
    /// The worker is stopped or stopped before the request ran.
    Stopped,
    /// No open document has this handle.
    UnknownDocument,
    /// The request is invalid (scale, column or row out of range).
    InvalidRequest(String),
    /// The engine reported an error.
    Engine(EngineError),
    /// The engine panicked during the call. The worker keeps running.
    EnginePanicked,
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("request cancelled"),
            Self::Stopped => f.write_str("render worker stopped"),
            Self::UnknownDocument => f.write_str("unknown document"),
            Self::InvalidRequest(detail) => write!(f, "invalid request: {detail}"),
            Self::Engine(err) => write!(f, "{err}"),
            Self::EnginePanicked => f.write_str("PDF engine panicked"),
        }
    }
}

impl std::error::Error for JobError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Engine(err) => Some(err),
            _ => None,
        }
    }
}

impl From<EngineError> for JobError {
    fn from(err: EngineError) -> Self {
        Self::Engine(err)
    }
}

/// Result slot shared by a [`Ticket`] and its job.
struct Slot<T> {
    state: Mutex<SlotState<T>>,
    done: Condvar,
    cancelled: AtomicBool,
    /// Releases a successful result that nobody will take (see [`Slot::set_discard`]).
    discard: Mutex<Option<Discard<T>>>,
}

type Discard<T> = Box<dyn FnOnce(T) + Send>;

enum SlotState<T> {
    Pending,
    Ready(Result<T, JobError>),
    Taken,
}

impl<T> Slot<T> {
    fn new(state: SlotState<T>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(state),
            done: Condvar::new(),
            cancelled: AtomicBool::new(false),
            discard: Mutex::new(None),
        })
    }

    /// Sets what happens with a successful result that is dropped unseen: it arrived after
    /// the cancel, or the cancel replaced it before it was taken.
    fn set_discard(&self, discard: Discard<T>) {
        *self.discard.lock().unwrap_or_else(PoisonError::into_inner) = Some(discard);
    }

    fn discard(&self, result: Result<T, JobError>) {
        if let Ok(value) = result {
            let discard = self
                .discard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(discard) = discard {
                discard(value);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, SlotState<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores the result unless the slot already has one (for example `Cancelled`).
    fn complete(&self, result: Result<T, JobError>) {
        let mut state = self.lock();
        if matches!(*state, SlotState::Pending) {
            *state = SlotState::Ready(result);
            drop(state);
            self.done.notify_all();
        } else {
            drop(state);
            self.discard(result);
        }
    }

    /// Marks the job cancelled and replaces a result not yet taken by `Cancelled`.
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let mut state = self.lock();
        if matches!(*state, SlotState::Taken) {
            return;
        }
        let old = std::mem::replace(&mut *state, SlotState::Ready(Err(JobError::Cancelled)));
        drop(state);
        self.done.notify_all();
        if let SlotState::Ready(result) = old {
            self.discard(result);
        }
    }
}

/// Type-erased access to the slot of a queued job.
trait Control: Send + Sync {
    fn is_cancelled(&self) -> bool;
    fn fail(&self, err: JobError);
    fn cancel(&self);
}

impl<T: Send> Control for Slot<T> {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn fail(&self, err: JobError) {
        self.complete(Err(err));
    }

    fn cancel(&self) {
        Slot::cancel(self);
    }
}

/// Cancels the request of a [`Ticket`] from anywhere, also while another thread waits for
/// its result (see [`Ticket::canceller`]). Cancelling twice or after the result was taken
/// does nothing.
#[derive(Clone)]
pub struct Canceller(Arc<dyn Control>);

impl Canceller {
    /// Cancels the request like [`Ticket::cancel`].
    pub fn cancel(&self) {
        self.0.cancel();
    }
}

impl fmt::Debug for Canceller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Canceller").finish_non_exhaustive()
    }
}

/// Pending result of a worker request.
///
/// Dropping a ticket whose result was not taken cancels the request.
pub struct Ticket<T> {
    slot: Arc<Slot<T>>,
    taken: bool,
}

impl<T> Ticket<T> {
    fn new(slot: Arc<Slot<T>>) -> Self {
        Self { slot, taken: false }
    }

    fn ready(result: Result<T, JobError>) -> Self {
        Self::new(Slot::new(SlotState::Ready(result)))
    }

    fn take(&mut self, state: &mut SlotState<T>) -> Option<Result<T, JobError>> {
        match std::mem::replace(state, SlotState::Taken) {
            SlotState::Ready(result) => {
                self.taken = true;
                Some(result)
            }
            SlotState::Pending => {
                *state = SlotState::Pending;
                None
            }
            SlotState::Taken => None,
        }
    }

    /// Waits for the result.
    pub fn wait(mut self) -> Result<T, JobError> {
        let slot = Arc::clone(&self.slot);
        let mut state = slot
            .done
            .wait_while(slot.lock(), |s| matches!(s, SlotState::Pending))
            .unwrap_or_else(PoisonError::into_inner);
        // The slot is no longer pending, so `take` yields the result. A result taken
        // earlier through `wait_timeout` cannot be taken twice.
        self.take(&mut state).unwrap_or(Err(JobError::Cancelled))
    }

    /// Waits up to `timeout` for the result. `None` if it is not there yet, and after the
    /// result was taken by an earlier call.
    pub fn wait_timeout(&mut self, timeout: Duration) -> Option<Result<T, JobError>> {
        let slot = Arc::clone(&self.slot);
        let (mut state, _) = slot
            .done
            .wait_timeout_while(slot.lock(), timeout, |s| matches!(s, SlotState::Pending))
            .unwrap_or_else(PoisonError::into_inner);
        self.take(&mut state)
    }

    /// Cancels the request. It yields `Cancelled` from now on.
    pub fn cancel(&self) {
        self.slot.cancel();
    }
}

impl<T: Send + 'static> Ticket<T> {
    /// A handle that cancels this request from another thread, for example while
    /// [`Ticket::wait`] blocks.
    pub fn canceller(&self) -> Canceller {
        Canceller(Arc::clone(&self.slot) as Arc<dyn Control>)
    }
}

impl<T> Drop for Ticket<T> {
    fn drop(&mut self) {
        if !self.taken {
            self.slot.cancel();
        }
    }
}

impl<T> fmt::Debug for Ticket<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket")
            .field("taken", &self.taken)
            .finish_non_exhaustive()
    }
}

enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

enum Job {
    Open {
        source: Source,
        password: Option<String>,
        slot: Arc<Slot<WorkerDocument>>,
    },
    Close {
        doc: WorkerDocument,
        slot: Arc<Slot<()>>,
    },
    PageCount {
        doc: WorkerDocument,
        slot: Arc<Slot<u32>>,
    },
    PageSize {
        doc: WorkerDocument,
        page: u32,
        slot: Arc<Slot<PageSize>>,
    },
    RenderTile {
        key: TileKey,
        slot: Arc<Slot<Arc<Tile>>>,
    },
    PageText {
        doc: WorkerDocument,
        page: u32,
        slot: Arc<Slot<PageText>>,
    },
    SearchPage {
        doc: WorkerDocument,
        page: u32,
        query: String,
        options: SearchOptions,
        slot: Arc<Slot<Vec<SearchHit>>>,
    },
    SearchDocument {
        doc: WorkerDocument,
        query: String,
        options: SearchOptions,
        slot: Arc<Slot<Vec<SearchHit>>>,
    },
    FileId {
        doc: WorkerDocument,
        slot: Arc<Slot<Option<Vec<u8>>>>,
    },
    InfoText {
        doc: WorkerDocument,
        key: String,
        slot: Arc<Slot<Option<String>>>,
    },
    /// Any engine call on one document (see [`RenderWorker::call`]); `call` completes the
    /// slot behind `control` itself.
    Call {
        doc: WorkerDocument,
        call: EngineCall,
        control: Arc<dyn Control>,
    },
}

/// Body of a [`Job::Call`], run in the worker thread with the engine and the engine's id
/// of the document.
type EngineCall = Box<dyn FnOnce(&mut dyn PdfEngine, types::DocumentId, &Shared) + Send>;

impl Job {
    fn control(&self) -> &dyn Control {
        match self {
            Self::Open { slot, .. } => slot.as_ref(),
            Self::Close { slot, .. } => slot.as_ref(),
            Self::PageCount { slot, .. } => slot.as_ref(),
            Self::PageSize { slot, .. } => slot.as_ref(),
            Self::RenderTile { slot, .. } => slot.as_ref(),
            Self::PageText { slot, .. } => slot.as_ref(),
            Self::SearchPage { slot, .. } | Self::SearchDocument { slot, .. } => slot.as_ref(),
            Self::FileId { slot, .. } => slot.as_ref(),
            Self::InfoText { slot, .. } => slot.as_ref(),
            Self::Call { control, .. } => control.as_ref(),
        }
    }

    fn control_arc(&self) -> Arc<dyn Control> {
        match self {
            Self::Open { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::Close { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::PageCount { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::PageSize { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::RenderTile { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::PageText { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::SearchPage { slot, .. } | Self::SearchDocument { slot, .. } => {
                Arc::clone(slot) as Arc<dyn Control>
            }
            Self::FileId { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::InfoText { slot, .. } => Arc::clone(slot) as Arc<dyn Control>,
            Self::Call { control, .. } => Arc::clone(control),
        }
    }

    /// Document of a job that `close` cancels. `None` for opening and closing.
    fn document(&self) -> Option<WorkerDocument> {
        match self {
            Self::Open { .. } | Self::Close { .. } => None,
            Self::PageCount { doc, .. }
            | Self::PageSize { doc, .. }
            | Self::PageText { doc, .. }
            | Self::SearchPage { doc, .. }
            | Self::SearchDocument { doc, .. }
            | Self::FileId { doc, .. }
            | Self::InfoText { doc, .. }
            | Self::Call { doc, .. } => Some(*doc),
            Self::RenderTile { key, .. } => Some(key.doc),
        }
    }
}

struct Shared {
    queue: Queue<Job>,
    cache: Mutex<TileCache>,
    /// Highest document id the worker has handed out so far (0: none).
    issued: AtomicU64,
}

impl Shared {
    fn cache(&self) -> MutexGuard<'_, TileCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stops the queue and ends every waiting job with `Stopped`.
    fn stop(&self) {
        for job in self.queue.stop() {
            job.control().fail(JobError::Stopped);
        }
    }
}

/// Fails a job with `Stopped` when dropped while its slot is still pending.
struct FailOnDrop(Arc<dyn Control>);

impl Drop for FailOnDrop {
    fn drop(&mut self) {
        self.0.fail(JobError::Stopped);
    }
}

/// Stops the queue when the worker thread ends, also by a panic outside an engine call.
struct StopOnExit(Arc<Shared>);

impl Drop for StopOnExit {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Serializes all calls to a [`PdfEngine`] on one thread. See the [module docs](self).
///
/// `Send + Sync`: share it with `Arc` to submit from several threads.
pub struct RenderWorker {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl fmt::Debug for RenderWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderWorker")
            .field("stopped", &self.shared.queue.is_stopped())
            .finish_non_exhaustive()
    }
}

impl RenderWorker {
    /// Starts the worker thread and creates the engine there with `factory`, so the engine
    /// never moves between threads. Returns once the engine exists. If the factory fails
    /// or panics, no thread is left.
    pub fn start<E, F>(factory: F, config: WorkerConfig) -> Result<Self, JobError>
    where
        E: PdfEngine + 'static,
        F: FnOnce() -> Result<E, EngineError> + Send + 'static,
    {
        let shared = Arc::new(Shared {
            queue: Queue::new(),
            cache: Mutex::new(TileCache::new(config.cache_bytes)),
            issued: AtomicU64::new(0),
        });
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), JobError>>(1);
        let thread_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let _stop = StopOnExit(Arc::clone(&thread_shared));
                let engine = match catch_unwind(AssertUnwindSafe(factory)) {
                    Ok(Ok(engine)) => engine,
                    Ok(Err(err)) => {
                        let _ = ready_tx.send(Err(JobError::Engine(err)));
                        return;
                    }
                    Err(_) => {
                        let _ = ready_tx.send(Err(JobError::EnginePanicked));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                run(engine, &thread_shared);
            })
            .map_err(|err| {
                JobError::Engine(EngineError::Engine(format!(
                    "cannot start {THREAD_NAME}: {err}"
                )))
            })?;
        let ready = ready_rx.recv().unwrap_or(Err(JobError::EnginePanicked));
        if let Err(err) = ready {
            let _ = handle.join();
            return Err(err);
        }
        Ok(Self {
            shared,
            thread: Mutex::new(Some(handle)),
        })
    }

    fn submit<T>(&self, rank: u8, make: impl FnOnce(Arc<Slot<T>>) -> Job) -> Ticket<T> {
        self.enqueue(Slot::new(SlotState::Pending), rank, make)
    }

    fn enqueue<T>(
        &self,
        slot: Arc<Slot<T>>,
        rank: u8,
        make: impl FnOnce(Arc<Slot<T>>) -> Job,
    ) -> Ticket<T> {
        if let Err(job) = self.shared.queue.push(rank, make(Arc::clone(&slot))) {
            job.control().fail(JobError::Stopped);
        }
        Ticket::new(slot)
    }

    /// Slot of an open request. A document opened for a cancelled request is closed again,
    /// because nobody knows its handle.
    fn open_slot(&self) -> Arc<Slot<WorkerDocument>> {
        let slot = Slot::new(SlotState::Pending);
        let shared = Arc::downgrade(&self.shared);
        slot.set_discard(Box::new(move |doc| {
            if let Some(shared) = shared.upgrade() {
                shared.cache().close_document(doc);
                let close = Job::Close {
                    doc,
                    slot: Slot::new(SlotState::Pending),
                };
                // Stopped: the engine goes away with the worker anyway.
                let _ = shared.queue.push(RANK_CLOSE, close);
            }
        }));
        slot
    }

    /// Opens a PDF file (priority [`Priority::Visible`]).
    pub fn open_file(
        &self,
        path: impl Into<PathBuf>,
        password: Option<String>,
    ) -> Ticket<WorkerDocument> {
        self.open_file_with(path, password, Priority::Visible)
    }

    /// Opens a PDF file at `priority`. The first pages of the library grid open at
    /// [`Priority::Thumbnail`], so they never delay a document on screen.
    pub fn open_file_with(
        &self,
        path: impl Into<PathBuf>,
        password: Option<String>,
        priority: Priority,
    ) -> Ticket<WorkerDocument> {
        let source = Source::File(path.into());
        self.enqueue(self.open_slot(), priority.rank(), |slot| Job::Open {
            source,
            password,
            slot,
        })
    }

    /// Opens a PDF from memory (priority [`Priority::Visible`]).
    pub fn open_bytes(&self, bytes: Vec<u8>, password: Option<String>) -> Ticket<WorkerDocument> {
        self.open_bytes_with(bytes, password, Priority::Visible)
    }

    /// Opens a PDF from memory at `priority`. The index opens its documents at
    /// [`Priority::Background`], so they never delay a document on screen.
    pub fn open_bytes_with(
        &self,
        bytes: Vec<u8>,
        password: Option<String>,
        priority: Priority,
    ) -> Ticket<WorkerDocument> {
        let source = Source::Bytes(bytes);
        self.enqueue(self.open_slot(), priority.rank(), |slot| Job::Open {
            source,
            password,
            slot,
        })
    }

    /// Closes a document before all waiting requests. Its waiting requests end with
    /// [`JobError::Cancelled`] and its tiles leave the cache.
    pub fn close(&self, doc: WorkerDocument) -> Ticket<()> {
        let slot = Slot::new(SlotState::Pending);
        let close = Job::Close {
            doc,
            slot: Arc::clone(&slot),
        };
        let (removed, pushed) = self
            .shared
            .queue
            .push_removing(RANK_CLOSE, close, |job| job.document() == Some(doc));
        for job in removed {
            job.control().fail(JobError::Cancelled);
        }
        if let Err(job) = pushed {
            job.control().fail(JobError::Stopped);
        }
        // Only ids the worker handed out: closing an id not yet issued must not turn off
        // the cache for the document that gets it later.
        if doc.0 != 0 && doc.0 <= self.shared.issued.load(Ordering::SeqCst) {
            self.shared.cache().close_document(doc);
        }
        Ticket::new(slot)
    }

    /// Number of pages (priority [`Priority::Visible`]).
    pub fn page_count(&self, doc: WorkerDocument) -> Ticket<u32> {
        self.page_count_with(doc, Priority::Visible)
    }

    /// Number of pages at `priority`.
    pub fn page_count_with(&self, doc: WorkerDocument, priority: Priority) -> Ticket<u32> {
        self.submit(priority.rank(), |slot| Job::PageCount { doc, slot })
    }

    /// Size of a displayed page in points (priority [`Priority::Visible`]).
    pub fn page_size(&self, doc: WorkerDocument, page: u32) -> Ticket<PageSize> {
        self.page_size_with(doc, page, Priority::Visible)
    }

    /// Size of a displayed page in points at `priority`. The first pages of the library
    /// grid ask at [`Priority::Thumbnail`].
    pub fn page_size_with(
        &self,
        doc: WorkerDocument,
        page: u32,
        priority: Priority,
    ) -> Ticket<PageSize> {
        self.submit(priority.rank(), |slot| Job::PageSize { doc, page, slot })
    }

    /// Renders one tile of the [`TileGrid`]. A cached tile is answered at once without a
    /// job. Invalid scale, column or row end with [`JobError::InvalidRequest`].
    pub fn render_tile(&self, coord: TileCoord, priority: Priority) -> Ticket<Arc<Tile>> {
        if self.shared.queue.is_stopped() {
            return Ticket::ready(Err(JobError::Stopped));
        }
        let key = match coord.key() {
            Ok(key) => key,
            Err(err) => return Ticket::ready(Err(err)),
        };
        if let Some(tile) = self.shared.cache().get(&key) {
            return Ticket::ready(Ok(tile));
        }
        self.submit(priority.rank(), |slot| Job::RenderTile { key, slot })
    }

    /// All characters of a page with their boxes.
    pub fn page_text(
        &self,
        doc: WorkerDocument,
        page: u32,
        priority: Priority,
    ) -> Ticket<PageText> {
        self.submit(priority.rank(), |slot| Job::PageText { doc, page, slot })
    }

    /// Matches of `query` on one page.
    pub fn search_page(
        &self,
        doc: WorkerDocument,
        page: u32,
        query: impl Into<String>,
        options: SearchOptions,
        priority: Priority,
    ) -> Ticket<Vec<SearchHit>> {
        let query = query.into();
        self.submit(priority.rank(), |slot| Job::SearchPage {
            doc,
            page,
            query,
            options,
            slot,
        })
    }

    /// Matches of `query` on all pages, as one request.
    pub fn search_document(
        &self,
        doc: WorkerDocument,
        query: impl Into<String>,
        options: SearchOptions,
        priority: Priority,
    ) -> Ticket<Vec<SearchHit>> {
        let query = query.into();
        self.submit(priority.rank(), |slot| Job::SearchDocument {
            doc,
            query,
            options,
            slot,
        })
    }

    /// The first part of `/ID` of a document, see [`PdfEngine::file_id`].
    pub fn file_id(&self, doc: WorkerDocument, priority: Priority) -> Ticket<Option<Vec<u8>>> {
        self.submit(priority.rank(), |slot| Job::FileId { doc, slot })
    }

    /// A text of the info dictionary of a document, see [`PdfEngine::info_text`].
    pub fn info_text(
        &self,
        doc: WorkerDocument,
        key: impl Into<String>,
        priority: Priority,
    ) -> Ticket<Option<String>> {
        let key = key.into();
        self.submit(priority.rank(), |slot| Job::InfoText { doc, key, slot })
    }

    /// Runs `call` with the engine on `doc` at `priority`, for the engine calls without a
    /// method of their own (outline, links, image boxes, annotations, a page rendered whole).
    /// Like every request: a cancelled waiting call never runs, an unknown document ends
    /// with [`JobError::UnknownDocument`] without a call, a panic with
    /// [`JobError::EnginePanicked`], and `close` cancels a waiting call of the document.
    /// Nothing goes into the tile cache.
    pub fn call<T, F>(&self, doc: WorkerDocument, priority: Priority, call: F) -> Ticket<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut dyn PdfEngine, types::DocumentId) -> Result<T, EngineError> + Send + 'static,
    {
        self.submit(priority.rank(), |slot: Arc<Slot<T>>| Job::Call {
            doc,
            control: Arc::clone(&slot) as Arc<dyn Control>,
            call: Box::new(move |engine, id, _shared| {
                slot.complete(guarded(|| call(engine, id)));
            }),
        })
    }

    /// Hides the annotations at the positions `indexes` of `/Annots` of `page` from
    /// rendering (see [`PdfEngine::hide_annotations`]) and drops the cached tiles of the
    /// page, which still show them. Runs in the worker thread, so no tile rendered before
    /// can enter the cache afterwards.
    pub fn hide_annotations(
        &self,
        doc: WorkerDocument,
        page: u32,
        indexes: Vec<u32>,
        priority: Priority,
    ) -> Ticket<()> {
        self.submit(priority.rank(), |slot: Arc<Slot<()>>| Job::Call {
            doc,
            control: Arc::clone(&slot) as Arc<dyn Control>,
            call: Box::new(move |engine, id, shared| {
                let result = guarded(|| engine.hide_annotations(id, page, &indexes));
                if result.is_ok() {
                    shared.cache().forget_page(doc, page);
                }
                slot.complete(result);
            }),
        })
    }

    /// Current fill of the tile cache.
    pub fn cache_usage(&self) -> CacheUsage {
        self.shared.cache().usage()
    }

    /// Stops the worker: waiting requests end with [`JobError::Stopped`], the running one
    /// finishes, the thread is joined. Later requests yield `Stopped` at once. Dropping the
    /// worker does the same.
    pub fn shutdown(&self) {
        self.shared.stop();
        // Joined under the lock: a concurrent call returns only after the thread ended.
        let mut thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(handle) = thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RenderWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Runs an engine call and turns a panic into [`JobError::EnginePanicked`].
fn guarded<T>(call: impl FnOnce() -> Result<T, EngineError>) -> Result<T, JobError> {
    match catch_unwind(AssertUnwindSafe(call)) {
        Ok(result) => result.map_err(JobError::Engine),
        Err(_) => Err(JobError::EnginePanicked),
    }
}

/// Loop of the worker thread. The engine, the document map and the page sizes never
/// leave it.
fn run<E: PdfEngine>(mut engine: E, shared: &Shared) {
    let mut docs: HashMap<WorkerDocument, types::DocumentId> = HashMap::new();
    let mut sizes = PageSizes::default();
    let mut next_doc = 1u64;
    while let Some(job) = shared.queue.pop() {
        // The slot already holds `Cancelled`: no engine call. Closing always runs, only
        // its result is dropped.
        if job.control().is_cancelled() && !matches!(job, Job::Close { .. }) {
            continue;
        }
        // Ends the job with `Stopped` if the worker panics outside an engine call. After a
        // normal completion the slot is no longer pending and this does nothing.
        let _unfinished = FailOnDrop(job.control_arc());
        match job {
            Job::Open {
                source,
                password,
                slot,
            } => {
                let result = guarded(|| match source {
                    Source::File(path) => engine.open_file(&path, password.as_deref()),
                    Source::Bytes(bytes) => engine.open_bytes(bytes, password.as_deref()),
                })
                .map(|id| {
                    let doc = WorkerDocument(next_doc);
                    shared.issued.store(next_doc, Ordering::SeqCst);
                    next_doc += 1;
                    docs.insert(doc, id);
                    doc
                });
                slot.complete(result);
            }
            Job::Close { doc, slot } => {
                let result = match docs.remove(&doc) {
                    Some(id) => {
                        shared.cache().close_document(doc);
                        sizes.close_document(doc);
                        guarded(|| engine.close(id))
                    }
                    None => Err(JobError::UnknownDocument),
                };
                slot.complete(result);
            }
            Job::PageCount { doc, slot } => {
                let result = lookup(&docs, doc).and_then(|id| guarded(|| engine.page_count(id)));
                slot.complete(result);
            }
            Job::PageSize { doc, page, slot } => {
                let result = lookup(&docs, doc).and_then(|id| {
                    sizes.get_or_ask(doc, page, || guarded(|| engine.page_size(id, page)))
                });
                slot.complete(result);
            }
            Job::RenderTile { key, slot } => {
                let result = lookup(&docs, key.doc)
                    .and_then(|id| render(&engine, shared, &mut sizes, id, key));
                slot.complete(result);
            }
            Job::PageText { doc, page, slot } => {
                let result =
                    lookup(&docs, doc).and_then(|id| guarded(|| engine.page_text(id, page)));
                slot.complete(result);
            }
            Job::SearchPage {
                doc,
                page,
                query,
                options,
                slot,
            } => {
                let result = lookup(&docs, doc)
                    .and_then(|id| guarded(|| engine.search_page(id, page, &query, options)));
                slot.complete(result);
            }
            Job::SearchDocument {
                doc,
                query,
                options,
                slot,
            } => {
                let result = lookup(&docs, doc)
                    .and_then(|id| guarded(|| engine.search_document(id, &query, options)));
                slot.complete(result);
            }
            Job::FileId { doc, slot } => {
                let result = lookup(&docs, doc).and_then(|id| guarded(|| engine.file_id(id)));
                slot.complete(result);
            }
            Job::InfoText { doc, key, slot } => {
                let result =
                    lookup(&docs, doc).and_then(|id| guarded(|| engine.info_text(id, &key)));
                slot.complete(result);
            }
            Job::Call { doc, call, control } => match lookup(&docs, doc) {
                Ok(id) => call(&mut engine, id, shared),
                Err(err) => control.fail(err),
            },
        }
    }
}

fn lookup(
    docs: &HashMap<WorkerDocument, types::DocumentId>,
    doc: WorkerDocument,
) -> Result<types::DocumentId, JobError> {
    docs.get(&doc).copied().ok_or(JobError::UnknownDocument)
}

/// Renders a tile and puts it into the cache, also if its request was cancelled meanwhile.
fn render<E: PdfEngine>(
    engine: &E,
    shared: &Shared,
    sizes: &mut PageSizes,
    id: types::DocumentId,
    key: TileKey,
) -> Result<Arc<Tile>, JobError> {
    // An equal request may have rendered the tile while this one waited.
    if let Some(tile) = shared.cache().get(&key) {
        return Ok(tile);
    }
    let scale = key.scale();
    let size = sizes.get_or_ask(key.doc, key.page, || {
        guarded(|| engine.page_size(id, key.page))
    })?;
    let grid = TileGrid::new(size, scale)?;
    let rect = grid.tile_rect(key.col, key.row).ok_or_else(|| {
        JobError::InvalidRequest(format!(
            "tile {}/{} outside the {}x{} grid",
            key.col, key.row, grid.columns, grid.rows
        ))
    })?;
    let request = types::TileRequest {
        page: key.page,
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
        scale,
    };
    let tile = Arc::new(guarded(|| engine.render_tile(id, &request))?);
    shared.cache().insert(key, Arc::clone(&tile));
    Ok(tile)
}
