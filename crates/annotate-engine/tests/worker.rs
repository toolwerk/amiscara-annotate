//! Tests of the render worker with a test engine that logs calls, can be held at a gate
//! and detects overlapping calls.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use annotate_engine::worker::{CacheUsage, TILE_SIZE, TileRect};
use annotate_engine::{
    DocumentId, EngineError, JobError, OutlineEntry, PageLink, PageSize, PageText, PdfEngine,
    Priority, Rect, RenderWorker, SearchHit, SearchOptions, Tile, TileCoord, TileGrid, TileRequest,
    WorkerConfig, WorkerDocument,
};

const WAIT: Duration = Duration::from_secs(30);
/// `page_text` of this page panics.
const PANIC_PAGE: u32 = 7;
const PAGE: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

#[derive(Default)]
struct Probe {
    calls: Mutex<Vec<String>>,
    /// `true` while calls are held at the gate.
    closed: Mutex<bool>,
    gate: Condvar,
    /// Number of calls that started.
    started: Mutex<usize>,
    started_cv: Condvar,
    busy: AtomicBool,
    overlaps: AtomicUsize,
}

impl Probe {
    fn close_gate(&self) {
        *self.closed.lock().expect("gate") = true;
    }

    fn open_gate(&self) {
        *self.closed.lock().expect("gate") = false;
        self.gate.notify_all();
    }

    fn started(&self) -> usize {
        *self.started.lock().expect("started")
    }

    /// Waits until `n` calls have started.
    fn wait_started(&self, n: usize) {
        let started = self.started.lock().expect("started");
        let (_started, timeout) = self
            .started_cv
            .wait_timeout_while(started, WAIT, |s| *s < n)
            .expect("started");
        assert!(!timeout.timed_out(), "engine call did not start");
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls").clone()
    }

    fn count(&self, prefix: &str) -> usize {
        self.calls()
            .iter()
            .filter(|c| c.starts_with(prefix))
            .count()
    }

    fn enter(&self, call: String) -> Busy<'_> {
        if self.busy.swap(true, Ordering::SeqCst) {
            self.overlaps.fetch_add(1, Ordering::SeqCst);
        }
        self.calls.lock().expect("calls").push(call);
        *self.started.lock().expect("started") += 1;
        self.started_cv.notify_all();
        let closed = self.closed.lock().expect("gate");
        drop(self.gate.wait_while(closed, |c| *c).expect("gate"));
        Busy(self)
    }
}

/// Marks the end of an engine call, also when it panics.
struct Busy<'a>(&'a Probe);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

struct TestEngine {
    probe: Arc<Probe>,
    next: u64,
}

impl PdfEngine for TestEngine {
    fn open_file(&mut self, path: &Path, _: Option<&str>) -> Result<DocumentId, EngineError> {
        let _busy = self.probe.enter(format!("open:{}", path.display()));
        self.next += 1;
        Ok(DocumentId(self.next))
    }

    fn open_bytes(&mut self, _: Vec<u8>, _: Option<&str>) -> Result<DocumentId, EngineError> {
        let _busy = self.probe.enter("open".into());
        self.next += 1;
        Ok(DocumentId(self.next))
    }

    fn close(&mut self, document: DocumentId) -> Result<(), EngineError> {
        let _busy = self.probe.enter(format!("close:{}", document.0));
        Ok(())
    }

    fn page_count(&self, _: DocumentId) -> Result<u32, EngineError> {
        let _busy = self.probe.enter("count".into());
        Ok(3)
    }

    fn page_size(&self, _: DocumentId, page: u32) -> Result<PageSize, EngineError> {
        let _busy = self.probe.enter(format!("size:{page}"));
        if page < 3 {
            Ok(PAGE)
        } else {
            Err(EngineError::PageOutOfRange)
        }
    }

    fn render_tile(&self, _: DocumentId, request: &TileRequest) -> Result<Tile, EngineError> {
        let _busy = self.probe.enter(format!(
            "tile:{}:{}:{}:{}x{}",
            request.page, request.x, request.y, request.width, request.height
        ));
        Ok(Tile {
            width: request.width,
            height: request.height,
            rgba: vec![255; request.width as usize * request.height as usize * 4],
        })
    }

    fn image_rects(&self, _: DocumentId, _: u32) -> Result<Vec<Rect>, EngineError> {
        Ok(vec![])
    }

    fn outline(&self, _: DocumentId) -> Result<Vec<OutlineEntry>, EngineError> {
        Ok(vec![])
    }

    fn page_links(&self, _: DocumentId, _: u32) -> Result<Vec<PageLink>, EngineError> {
        Ok(Vec::new())
    }

    fn page_text(&self, _: DocumentId, page: u32) -> Result<PageText, EngineError> {
        let _busy = self.probe.enter(format!("text:{page}"));
        assert!(
            page != PANIC_PAGE,
            "test engine panics on page {PANIC_PAGE}"
        );
        Ok(PageText::default())
    }

    fn search_page(
        &self,
        _: DocumentId,
        page: u32,
        _: &str,
        _: SearchOptions,
    ) -> Result<Vec<SearchHit>, EngineError> {
        let _busy = self.probe.enter(format!("search:{page}"));
        Ok(Vec::new())
    }

    fn hide_annotations(
        &mut self,
        _: DocumentId,
        page: u32,
        indexes: &[u32],
    ) -> Result<(), EngineError> {
        let _busy = self.probe.enter(format!("hide:{page}:{indexes:?}"));
        // Position 99 stands for an annotation the engine cannot hide.
        if page < 3 && !indexes.contains(&99) {
            Ok(())
        } else {
            Err(EngineError::PageOutOfRange)
        }
    }
}

fn start_with(config: WorkerConfig) -> (RenderWorker, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let engine_probe = Arc::clone(&probe);
    let worker = RenderWorker::start(
        move || {
            Ok(TestEngine {
                probe: engine_probe,
                next: 0,
            })
        },
        config,
    )
    .expect("worker starts");
    (worker, probe)
}

fn start() -> (RenderWorker, Arc<Probe>) {
    start_with(WorkerConfig::default())
}

fn open(worker: &RenderWorker) -> WorkerDocument {
    worker.open_bytes(Vec::new(), None).wait().expect("open")
}

fn coord(doc: WorkerDocument, page: u32, scale: f32, col: u32, row: u32) -> TileCoord {
    TileCoord {
        doc,
        page,
        scale,
        col,
        row,
    }
}

/// Holds the worker inside an engine call. Returns the ticket of that call.
fn hold(worker: &RenderWorker, probe: &Probe, doc: WorkerDocument) -> annotate_engine::Ticket<u32> {
    probe.close_gate();
    let before = probe.started();
    let blocker = worker.page_count(doc);
    probe.wait_started(before + 1);
    blocker
}

/// Waits until every job submitted so far has run.
fn settle(worker: &RenderWorker, doc: WorkerDocument) {
    worker
        .page_count(doc)
        .wait()
        .expect("worker answers after earlier jobs");
}

// (a)
#[test]
fn higher_priority_overtakes_waiting_lower_ones() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    let tickets = [
        worker.page_text(doc, 1, Priority::Background),
        worker.page_text(doc, 2, Priority::Thumbnail),
        worker.page_text(doc, 3, Priority::Visible),
        worker.page_text(doc, 11, Priority::Background),
        worker.page_text(doc, 12, Priority::Thumbnail),
        worker.page_text(doc, 13, Priority::Visible),
    ];
    probe.open_gate();
    blocker.wait().expect("blocker");
    for ticket in tickets {
        ticket.wait().expect("text");
    }

    let texts: Vec<_> = probe
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("text:"))
        .collect();
    assert_eq!(
        texts,
        [
            "text:3", "text:13", "text:2", "text:12", "text:1", "text:11"
        ]
    );
    assert_eq!(probe.overlaps.load(Ordering::SeqCst), 0);
}

#[test]
fn open_and_page_count_take_the_given_priority() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    let background_open = worker.open_bytes_with(Vec::new(), None, Priority::Background);
    let background_count = worker.page_count_with(doc, Priority::Background);
    let thumbnail = worker.page_text(doc, 2, Priority::Thumbnail);
    let visible_open = worker.open_bytes(Vec::new(), None);
    probe.open_gate();
    blocker.wait().expect("blocker");
    visible_open.wait().expect("visible open");
    thumbnail.wait().expect("thumbnail");
    background_open.wait().expect("background open");
    background_count.wait().expect("background count");

    // The first call is the open of `doc`, the second the blocker.
    let calls: Vec<_> = probe.calls().into_iter().skip(2).collect();
    assert_eq!(calls, ["open", "text:2", "open", "count"]);
}

#[test]
fn close_runs_before_waiting_jobs_and_cancels_its_own() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let other = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    let own = worker.page_text(doc, 1, Priority::Visible);
    let foreign = worker.page_text(other, 1, Priority::Visible);
    let closed = worker.close(doc);
    assert_eq!(own.wait(), Err(JobError::Cancelled));
    probe.open_gate();
    blocker.wait().expect("blocker");
    closed.wait().expect("close");
    foreign.wait().expect("other document");

    let calls = probe.calls();
    let close_at = calls.iter().position(|c| c.starts_with("close:"));
    let text_at = calls.iter().position(|c| c == "text:1");
    assert!(close_at < text_at, "close before waiting jobs: {calls:?}");
    assert_eq!(probe.count("text:"), 1);
    assert_eq!(
        worker.page_count(doc).wait(),
        Err(JobError::UnknownDocument)
    );
}

#[test]
fn dropped_close_ticket_still_closes() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let other = open(&worker);
    drop(worker.close(doc));
    settle(&worker, other);
    assert_eq!(probe.count("close:"), 1);
    assert_eq!(
        worker.page_count(doc).wait(),
        Err(JobError::UnknownDocument)
    );
    assert_eq!(
        worker
            .render_tile(coord(doc, 0, 1.0, 0, 0), Priority::Visible)
            .wait(),
        Err(JobError::UnknownDocument)
    );
}

#[test]
fn cancelled_open_closes_the_document_again() {
    let (worker, probe) = start();
    let other = open(&worker);

    // Cancelled while the engine opens.
    probe.close_gate();
    let before = probe.started();
    let opening = worker.open_bytes(Vec::new(), None);
    probe.wait_started(before + 1);
    opening.cancel();
    probe.open_gate();
    assert_eq!(opening.wait(), Err(JobError::Cancelled));
    settle(&worker, other);
    assert_eq!(probe.count("close:"), 1);

    // Finished, but dropped before the result was taken.
    let opened = worker.open_bytes(Vec::new(), None);
    settle(&worker, other);
    drop(opened);
    settle(&worker, other);
    assert_eq!(probe.count("close:"), 2);

    // Cancelled before it ran: the engine never opened it.
    let blocker = hold(&worker, &probe, other);
    drop(worker.open_bytes(Vec::new(), None));
    probe.open_gate();
    blocker.wait().expect("blocker");
    settle(&worker, other);
    assert_eq!(
        probe.count("open"),
        3,
        "one open per document plus none for the last"
    );
    assert_eq!(probe.count("close:"), 2);
}

// (b)
#[test]
fn cancel_before_start_skips_the_engine() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    let ticket = worker.page_text(doc, 5, Priority::Background);
    ticket.cancel();
    probe.open_gate();
    blocker.wait().expect("blocker");
    assert_eq!(ticket.wait(), Err(JobError::Cancelled));
    settle(&worker, doc);
    assert_eq!(probe.count("text:5"), 0);
}

// (c)
#[test]
fn cancel_while_running_yields_no_result_but_caches_the_tile() {
    let (worker, probe) = start();
    let doc = open(&worker);
    probe.close_gate();
    let before = probe.started();
    let tile = coord(doc, 0, 1.0, 0, 0);
    let ticket = worker.render_tile(tile, Priority::Visible);
    // The job is running: its first engine call (page size) is held at the gate.
    probe.wait_started(before + 1);
    ticket.cancel();
    probe.open_gate();
    assert_eq!(ticket.wait(), Err(JobError::Cancelled));
    settle(&worker, doc);

    assert_eq!(probe.count("tile:"), 1);
    assert_eq!(worker.cache_usage().tiles, 1);
    let again = worker
        .render_tile(tile, Priority::Visible)
        .wait()
        .expect("cached tile");
    assert_eq!((again.width, again.height), (512, 512));
    assert_eq!(probe.count("tile:"), 1, "answered from the cache");
}

// (d)
#[test]
fn dropping_a_ticket_cancels() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    drop(worker.page_text(doc, 6, Priority::Visible));
    drop(worker.render_tile(coord(doc, 0, 1.0, 0, 0), Priority::Visible));
    probe.open_gate();
    blocker.wait().expect("blocker");
    settle(&worker, doc);
    assert_eq!(probe.count("text:6"), 0);
    assert_eq!(probe.count("tile:"), 0);
}

#[test]
fn wait_timeout_returns_none_until_ready() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    let mut ticket = worker.page_text(doc, 1, Priority::Visible);
    assert!(ticket.wait_timeout(Duration::from_millis(20)).is_none());
    probe.open_gate();
    blocker.wait().expect("blocker");
    assert!(matches!(ticket.wait_timeout(WAIT), Some(Ok(_))));
    assert!(ticket.wait_timeout(Duration::ZERO).is_none(), "taken once");
}

// (e)
#[test]
fn many_threads_with_cancellations_do_not_overlap_or_hang() {
    let tile_bytes = 306 * 396 * 4;
    let (worker, probe) = start_with(WorkerConfig {
        cache_bytes: 4 * tile_bytes,
    });
    let worker = Arc::new(worker);
    let docs = [open(&worker), open(&worker)];

    let threads: Vec<_> = (0..16u64)
        .map(|t| {
            let worker = Arc::clone(&worker);
            thread::spawn(move || {
                let mut seed = t.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let mut next = move || {
                    seed = seed
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    (seed >> 33) as u32
                };
                for i in 0..200u32 {
                    let r = next();
                    let doc = docs[(r % 2) as usize];
                    let priority = [Priority::Visible, Priority::Thumbnail, Priority::Background]
                        [(r / 2 % 3) as usize];
                    // Thread 0 closes the second document halfway.
                    if t == 0 && i == 100 {
                        let _ = worker.close(docs[1]).wait();
                    }
                    let mode = r / 2592 % 3;
                    match r / 6 % 4 {
                        0 => {
                            let scale = [0.5, 1.0, 2.0][(r / 24 % 3) as usize];
                            let tile = coord(doc, r / 72 % 3, scale, r / 216 % 3, r / 648 % 4);
                            finish(worker.render_tile(tile, priority), mode);
                        }
                        1 => finish(worker.page_text(doc, r / 24 % 3, priority), mode),
                        2 => finish(
                            worker.search_page(
                                doc,
                                r / 24 % 3,
                                "x",
                                SearchOptions::default(),
                                priority,
                            ),
                            mode,
                        ),
                        _ => finish(worker.page_size(doc, r / 24 % 4), mode),
                    }
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("thread finished");
    }
    settle(&worker, docs[0]);
    assert_eq!(probe.overlaps.load(Ordering::SeqCst), 0);
    assert!(worker.cache_usage().bytes <= 4 * tile_bytes);
}

/// Ends a ticket by cancelling, dropping or waiting (`mode` 0, 1, 2).
fn finish<T>(mut ticket: annotate_engine::Ticket<T>, mode: u32) {
    match mode {
        0 => ticket.cancel(),
        1 => {}
        _ => assert!(ticket.wait_timeout(WAIT).is_some(), "ticket hangs"),
    }
}

// (f)
#[test]
fn cache_hits_evicts_by_bytes_and_close_empties() {
    let tile_bytes = 306 * 396 * 4;
    let (worker, probe) = start_with(WorkerConfig {
        cache_bytes: 2 * tile_bytes,
    });
    let doc = open(&worker);
    for page in 0..3 {
        let tile = worker
            .render_tile(coord(doc, page, 0.5, 0, 0), Priority::Visible)
            .wait()
            .expect("tile");
        assert_eq!(tile.rgba.len(), tile_bytes);
    }
    assert_eq!(
        worker.cache_usage(),
        CacheUsage {
            tiles: 2,
            bytes: 2 * tile_bytes
        }
    );
    assert_eq!(probe.count("tile:"), 3);

    // Pages 1 and 2 are cached, page 0 was evicted.
    worker
        .render_tile(coord(doc, 2, 0.5, 0, 0), Priority::Visible)
        .wait()
        .expect("hit");
    assert_eq!(probe.count("tile:"), 3);
    worker
        .render_tile(coord(doc, 0, 0.5, 0, 0), Priority::Visible)
        .wait()
        .expect("miss");
    assert_eq!(probe.count("tile:"), 4);

    worker.close(doc).wait().expect("close");
    assert_eq!(worker.cache_usage(), CacheUsage::default());
}

#[test]
fn page_size_is_asked_once_per_document_and_page() {
    let (worker, probe) = start_with(WorkerConfig { cache_bytes: 0 });
    let doc = open(&worker);
    for page in 0..2 {
        for (scale, col, row) in [(0.5, 0, 0), (2.0, 0, 0), (2.0, 2, 3), (2.0, 1, 1)] {
            worker
                .render_tile(coord(doc, page, scale, col, row), Priority::Visible)
                .wait()
                .expect("tile");
        }
    }
    assert_eq!(probe.count("tile:"), 8, "no cache, every tile rendered");
    assert_eq!(worker.page_size(doc, 1).wait(), Ok(PAGE));
    assert_eq!(probe.count("size:"), 2, "one call per page");

    // An error is not kept.
    for _ in 0..2 {
        assert_eq!(
            worker
                .render_tile(coord(doc, 3, 1.0, 0, 0), Priority::Visible)
                .wait(),
            Err(JobError::Engine(EngineError::PageOutOfRange))
        );
    }
    assert_eq!(probe.count("size:3"), 2);

    // Another document asks again.
    let other = open(&worker);
    worker
        .render_tile(coord(other, 0, 1.0, 0, 0), Priority::Visible)
        .wait()
        .expect("tile");
    assert_eq!(probe.count("size:0"), 2);
}

#[test]
fn closing_an_unissued_id_keeps_the_cache_for_it() {
    let (worker, probe) = start();
    let first = open(&worker);
    let next = WorkerDocument(first.0 + 1);
    assert_eq!(worker.close(next).wait(), Err(JobError::UnknownDocument));
    let doc = open(&worker);
    assert_eq!(doc, next);
    for _ in 0..2 {
        worker
            .render_tile(coord(doc, 0, 0.5, 0, 0), Priority::Visible)
            .wait()
            .expect("tile");
    }
    assert_eq!(probe.count("tile:"), 1, "second request from the cache");
}

#[test]
fn zero_cache_bytes_turns_the_cache_off() {
    let (worker, probe) = start_with(WorkerConfig { cache_bytes: 0 });
    let doc = open(&worker);
    for _ in 0..2 {
        worker
            .render_tile(coord(doc, 0, 0.5, 0, 0), Priority::Visible)
            .wait()
            .expect("tile");
    }
    assert_eq!(probe.count("tile:"), 2);
    assert_eq!(worker.cache_usage().tiles, 0);
}

// (g)
#[test]
fn tile_grid_edges() {
    let grid = TileGrid::new(PAGE, 2.0).expect("grid");
    assert_eq!(
        (grid.width, grid.height, grid.columns, grid.rows),
        (1224, 1584, 3, 4)
    );
    assert_eq!(
        grid.tile_rect(0, 0),
        Some(TileRect {
            x: 0,
            y: 0,
            width: TILE_SIZE,
            height: TILE_SIZE
        })
    );
    assert_eq!(
        grid.tile_rect(2, 3),
        Some(TileRect {
            x: 1024,
            y: 1536,
            width: 200,
            height: 48
        })
    );
    assert_eq!(grid.tile_rect(3, 0), None);
    assert_eq!(grid.tile_rect(0, 4), None);

    // Rounded like the engine: 612.06 px are 612 px, 612.6 px are 613 px.
    assert_eq!(TileGrid::new(PAGE, 1.0001).expect("grid").width, 612);
    assert_eq!(TileGrid::new(PAGE, 1.001).expect("grid").width, 613);
    // f32 like the engine: 500 * 1.333 rounds to 667 in f32 (666.5), to 666 in f64.
    let narrow = PageSize {
        width: 500.0,
        height: 500.0,
    };
    assert_eq!(TileGrid::new(narrow, 1.333).expect("grid").width, 667);
    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(matches!(
            TileGrid::new(PAGE, scale),
            Err(JobError::InvalidRequest(_))
        ));
    }
}

#[test]
fn invalid_tile_requests() {
    let (worker, probe) = start();
    let doc = open(&worker);
    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, 0.0001] {
        assert!(matches!(
            worker
                .render_tile(coord(doc, 0, scale, 0, 0), Priority::Visible)
                .wait(),
            Err(JobError::InvalidRequest(_))
        ));
    }
    assert!(matches!(
        worker
            .render_tile(coord(doc, 0, 1.0, 2, 0), Priority::Visible)
            .wait(),
        Err(JobError::InvalidRequest(_))
    ));
    let edge = worker
        .render_tile(coord(doc, 0, 1.0, 1, 1), Priority::Visible)
        .wait()
        .expect("edge tile");
    assert_eq!((edge.width, edge.height), (100, 280));
    assert_eq!(probe.count("tile:"), 1);
    assert_eq!(
        worker
            .render_tile(coord(doc, 5, 1.0, 0, 0), Priority::Visible)
            .wait(),
        Err(JobError::Engine(EngineError::PageOutOfRange))
    );
}

// (h)
#[test]
fn factory_errors_and_panics_fail_start() {
    let err = RenderWorker::start(
        || Err::<TestEngine, _>(EngineError::LibraryNotFound("missing".into())),
        WorkerConfig::default(),
    )
    .expect_err("factory fails");
    assert_eq!(
        err,
        JobError::Engine(EngineError::LibraryNotFound("missing".into()))
    );

    let err = RenderWorker::start(
        || -> Result<TestEngine, EngineError> { panic!("factory panics") },
        WorkerConfig::default(),
    )
    .expect_err("factory panics");
    assert_eq!(err, JobError::EnginePanicked);
}

// (i)
#[test]
fn engine_panic_keeps_the_worker_running() {
    let (worker, probe) = start();
    let doc = open(&worker);
    assert_eq!(
        worker.page_text(doc, PANIC_PAGE, Priority::Visible).wait(),
        Err(JobError::EnginePanicked)
    );
    assert_eq!(worker.page_count(doc).wait(), Ok(3));
    assert_eq!(probe.overlaps.load(Ordering::SeqCst), 0);
}

// (j)
#[test]
fn stop_ends_waiting_jobs_and_rejects_new_ones() {
    let (worker, probe) = start();
    let worker = Arc::new(worker);
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);
    let waiting = worker.page_text(doc, 1, Priority::Visible);

    let stopper = {
        let worker = Arc::clone(&worker);
        thread::spawn(move || worker.shutdown())
    };
    assert_eq!(waiting.wait(), Err(JobError::Stopped));
    probe.open_gate();
    stopper.join().expect("shutdown");
    assert_eq!(blocker.wait(), Ok(3), "running job finishes");

    assert_eq!(worker.page_count(doc).wait(), Err(JobError::Stopped));
    assert_eq!(
        worker
            .render_tile(coord(doc, 0, 1.0, 0, 0), Priority::Visible)
            .wait(),
        Err(JobError::Stopped)
    );
    assert_eq!(
        worker.open_bytes(Vec::new(), None).wait(),
        Err(JobError::Stopped)
    );
    assert_eq!(probe.count("text:"), 0);
}

#[test]
fn drop_stops_waiting_jobs() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);
    let waiting = worker.page_text(doc, 1, Priority::Visible);
    // Dropping the worker stops the queue first and then waits for the held call, so the
    // gate opens only after the waiting job has ended.
    let opener = {
        let probe = Arc::clone(&probe);
        thread::spawn(move || {
            let result = waiting.wait();
            probe.open_gate();
            result
        })
    };
    drop(worker);
    assert_eq!(opener.join().expect("opener"), Err(JobError::Stopped));
    assert_eq!(blocker.wait(), Ok(3));
}

#[test]
fn worker_is_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<RenderWorker>();
    check::<annotate_engine::Ticket<Arc<Tile>>>();
    check::<annotate_engine::Canceller>();
}

#[test]
fn opens_files_too() {
    let (worker, probe) = start();
    let doc = worker
        .open_file("/tmp/x.pdf", None)
        .wait()
        .expect("open file");
    assert_ne!(doc, open(&worker));
    assert_eq!(probe.count("open:/tmp/x.pdf"), 1);
}

#[test]
fn ids_of_an_engine_without_them_are_missing() {
    let (worker, _probe) = start();
    let doc = open(&worker);
    // The test engine keeps the defaults of the trait.
    assert_eq!(worker.file_id(doc, Priority::Background).wait(), Ok(None));
    assert_eq!(
        worker
            .info_text(doc, "AmiscaraDocID", Priority::Background)
            .wait(),
        Ok(None)
    );
    let unknown = WorkerDocument(99);
    assert_eq!(
        worker.file_id(unknown, Priority::Visible).wait(),
        Err(JobError::UnknownDocument)
    );
    assert_eq!(
        worker.info_text(unknown, "Title", Priority::Visible).wait(),
        Err(JobError::UnknownDocument)
    );
}

#[test]
fn canceller_cancels_from_another_thread() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    let ticket = worker.page_text(doc, 1, Priority::Visible);
    let canceller = ticket.canceller();
    let waiting = thread::spawn(move || ticket.wait());
    // Give the thread time to block in `wait`: the cancel has to wake it.
    thread::sleep(Duration::from_millis(50));
    assert!(
        !waiting.is_finished(),
        "the job is still queued behind the blocker"
    );
    canceller.cancel();
    canceller.cancel();
    assert_eq!(
        waiting.join().expect("waiting thread"),
        Err(JobError::Cancelled)
    );
    probe.open_gate();
    blocker.wait().expect("blocker");
    settle(&worker, doc);
    assert_eq!(
        probe.count("text:"),
        0,
        "a cancelled waiting job never runs"
    );

    // After the result was taken, cancelling changes nothing.
    let ticket = worker.page_text(doc, 2, Priority::Visible);
    let canceller = ticket.canceller();
    assert!(ticket.wait().is_ok());
    canceller.cancel();
}

#[test]
fn call_runs_any_engine_call_in_turn() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);

    let background = worker.page_text(doc, 1, Priority::Background);
    let size = worker.call(doc, Priority::Visible, |engine, id| engine.page_size(id, 2));
    let mutable = worker.call(doc, Priority::Visible, |engine, id| {
        engine.hide_annotations(id, 0, &[4])
    });
    probe.open_gate();
    blocker.wait().expect("blocker");
    assert_eq!(size.wait(), Ok(PAGE));
    assert_eq!(mutable.wait(), Ok(()));
    background.wait().expect("text");
    let calls: Vec<_> = probe.calls().into_iter().skip(2).collect();
    assert_eq!(calls, ["size:2", "hide:0:[4]", "text:1"]);
    assert_eq!(probe.overlaps.load(Ordering::SeqCst), 0);

    // Errors and panics of the engine, unknown documents.
    assert_eq!(
        worker
            .call(doc, Priority::Visible, |engine, id| engine.page_size(id, 5))
            .wait(),
        Err(JobError::Engine(EngineError::PageOutOfRange))
    );
    assert_eq!(
        worker
            .call(doc, Priority::Visible, |engine, id| engine
                .page_text(id, PANIC_PAGE))
            .wait(),
        Err(JobError::EnginePanicked)
    );
    let before = probe.calls().len();
    assert_eq!(
        worker
            .call(WorkerDocument(99), Priority::Visible, |engine, id| {
                engine.page_count(id)
            })
            .wait(),
        Err(JobError::UnknownDocument)
    );
    assert_eq!(probe.calls().len(), before, "no engine call");
}

#[test]
fn close_cancels_a_waiting_call() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);
    let call = worker.call(doc, Priority::Visible, |engine, id| engine.page_count(id));
    let closed = worker.close(doc);
    assert_eq!(call.wait(), Err(JobError::Cancelled));
    probe.open_gate();
    blocker.wait().expect("blocker");
    closed.wait().expect("close");
}

#[test]
fn hiding_annotations_drops_the_cached_tiles_of_the_page() {
    let (worker, probe) = start();
    let doc = open(&worker);
    for page in [0, 1] {
        worker
            .render_tile(coord(doc, page, 1.0, 0, 0), Priority::Visible)
            .wait()
            .expect("tile");
    }
    assert_eq!(worker.cache_usage().tiles, 2);
    worker
        .hide_annotations(doc, 0, vec![1, 2], Priority::Visible)
        .wait()
        .expect("hide");
    assert_eq!(worker.cache_usage().tiles, 1, "only page 1 stays");
    assert_eq!(probe.count("hide:0:[1, 2]"), 1);

    // Page 0 renders again, page 1 comes from the cache.
    let before = probe.count("tile:");
    for page in [0, 1] {
        worker
            .render_tile(coord(doc, page, 1.0, 0, 0), Priority::Visible)
            .wait()
            .expect("tile");
    }
    assert_eq!(probe.count("tile:"), before + 1);

    // A failed hide keeps the cached tiles of its page.
    assert_eq!(
        worker
            .hide_annotations(doc, 0, vec![99], Priority::Visible)
            .wait(),
        Err(JobError::Engine(EngineError::PageOutOfRange))
    );
    assert_eq!(worker.cache_usage().tiles, 2);
    let before = probe.count("tile:");
    worker
        .render_tile(coord(doc, 0, 1.0, 0, 0), Priority::Visible)
        .wait()
        .expect("tile");
    assert_eq!(probe.count("tile:"), before, "page 0 still from the cache");
}

#[test]
fn open_file_takes_the_given_priority() {
    let (worker, probe) = start();
    let doc = open(&worker);
    let blocker = hold(&worker, &probe, doc);
    let thumbnail = worker.open_file_with("/tmp/t.pdf", None, Priority::Thumbnail);
    let size = worker.page_size_with(doc, 2, Priority::Background);
    let visible = worker.page_text(doc, 1, Priority::Visible);
    probe.open_gate();
    blocker.wait().expect("blocker");
    visible.wait().expect("text");
    thumbnail.wait().expect("open");
    size.wait().expect("size");
    let calls: Vec<_> = probe.calls().into_iter().skip(2).collect();
    assert_eq!(calls, ["text:1", "open:/tmp/t.pdf", "size:2"]);
}
