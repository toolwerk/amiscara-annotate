use std::fs;
use std::time::{Duration, Instant};

use annotate_model::Anchor;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::*;
use crate::clock::month_of;
use crate::files::FileState;
use crate::fs::FsFiles;
use crate::log::log_path;
use crate::state::{QuarantineReason, STATE_FILE};
use crate::testing::lines::{
    SHA, SHA2, Writer, anchor_data, annotation, annotation_data, body, change, device, doc, object,
};
use crate::testing::{FakeFiles, Folder, ManualClock};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const DAY: u64 = 86_400_000;

struct Setup {
    folder: Folder,
    files: Arc<FakeFiles>,
    identity: Arc<DeviceIdentity>,
    clock: Arc<ManualClock>,
}

impl Setup {
    fn new(name: &str) -> Self {
        let folder = Folder::new(name);
        let identity =
            Arc::new(DeviceIdentity::open(&folder.path().join("data")).expect("identity"));
        Self {
            folder,
            files: Arc::new(FakeFiles::default()),
            identity,
            clock: Arc::new(ManualClock::new(NOV)),
        }
    }

    fn cache(&self) -> std::path::PathBuf {
        self.folder.path().join("cache")
    }

    fn try_open(&self) -> Result<LibraryStore, StoreError> {
        LibraryStore::open(
            Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
            Arc::clone(&self.identity),
            Arc::clone(&self.clock) as Arc<dyn WallClock>,
            &self.cache(),
        )
    }

    fn open(&self) -> LibraryStore {
        self.try_open().expect("open")
    }

    fn own_log(&self) -> String {
        log_path(self.identity.id(), &month_of(self.clock.now_ms()))
    }

    fn own_lines(&self) -> usize {
        let path = self.own_log();
        if self.files.exists(&path) {
            self.files.content(&path).lines().count()
        } else {
            0
        }
    }
}

fn put(n: ObjectId, text: Option<&str>) -> Change {
    let mut data = annotation_data(n, doc(), None);
    if let Some(text) = text {
        data.insert("body".into(), body(text));
    }
    change(Op::Put, ObjectType::Annotation, n, Some(data))
}

fn note(n: ObjectId, text: &str, base: Option<Vec<Hlc>>) -> Change {
    let mut note = change(
        Op::Patch,
        ObjectType::Annotation,
        n,
        Some(object(json!({ "body": body(text) }))),
    );
    note.base = base;
    note
}

fn texts(versions: Vec<(Hlc, Option<Value>)>) -> Vec<String> {
    versions
        .into_iter()
        .map(|(_, value)| {
            value
                .and_then(|value| value[0]["value"].as_str().map(str::to_owned))
                .unwrap_or_default()
        })
        .collect()
}

#[test]
fn a_change_is_in_the_log_and_in_the_local_state() {
    let setup = Setup::new("store-write");
    let store = setup.open();
    let a = annotation(1);
    let written = store.write(put(a, None)).expect("write");
    assert_eq!(written.cache_error, None);
    assert_eq!(written.appended.path, setup.own_log());
    assert_eq!(
        written.state.map(|state| state.status()),
        Some(ObjectStatus::Live)
    );
    assert_eq!(store.annotations(doc()).expect("live").len(), 1);

    let deleted = store
        .delete(ObjectType::Annotation, a, Some(doc()))
        .expect("delete");
    assert!(matches!(
        deleted.state.map(|state| state.status()),
        Some(ObjectStatus::Deleted { .. })
    ));
    assert_eq!(store.trash(Some(doc())).expect("trash").len(), 1);
    store
        .restore(ObjectType::Annotation, a, Some(doc()))
        .expect("restore");
    assert!(store.trash(None).expect("trash").is_empty());
    assert_eq!(setup.own_lines(), 3);

    // Another store on the same cache reads nothing new: every line was recorded.
    drop(store);
    let store = setup.open();
    assert_eq!(store.refresh().expect("refresh").lines, 0);
    assert_eq!(store.annotations(doc()).expect("live").len(), 1);
}

#[test]
fn a_note_change_names_the_versions_of_the_local_state() {
    let setup = Setup::new("store-base");
    let store = setup.open();
    let a = annotation(1);
    store.write(put(a, Some("Eins"))).expect("put");
    // Mac and iPhone change the note at the same time, without having seen each other.
    let second = Writer::new(2)
        .write(&*setup.files, note(a, "Zwei", Some(Vec::new())), NOV + 5)
        .hlc;
    let third = Writer::new(3)
        .write(&*setup.files, note(a, "Drei", Some(Vec::new())), NOV + 6)
        .hlc;
    store.refresh().expect("refresh");
    let state = store
        .object(&ObjectType::Annotation, a)
        .expect("object")
        .expect("state");
    assert_eq!(state.base(), [third]);
    assert_eq!(texts(state.other_versions()), ["Zwei", "Eins"]);

    // Without a base of its own the change names the valid version. "Eins" is replaced
    // as an earlier version of this device, "Zwei" stays as another version.
    let written = store.write(note(a, "Vier", None)).expect("note");
    let fourth = written.appended.line.hlc;
    assert_eq!(written.appended.line.base, Some(vec![third]));
    let state = written.state.expect("state");
    assert_eq!(state.base(), [fourth]);
    assert_eq!(texts(state.other_versions()), ["Zwei"]);

    // Dropping the other version: the caller names it, the store adds the valid one.
    let written = store
        .write(note(a, "Vier", Some(vec![second, fourth, second])))
        .expect("drop");
    assert_eq!(written.appended.line.base, Some(vec![fourth, second]));
    assert!(written.state.expect("state").other_versions().is_empty());

    // A note of an annotation the local state does not know names no version.
    let b = annotation(2);
    let written = store.write(note(b, "Neu", None)).expect("unknown");
    assert_eq!(written.appended.line.base, Some(Vec::new()));
}

#[test]
fn base_on_a_line_without_note_text_is_refused() {
    let setup = Setup::new("store-base-refused");
    let store = setup.open();
    let a = annotation(1);
    store.write(put(a, Some("Eins"))).expect("put");
    let lines = setup.own_lines();
    let hlc = store
        .object(&ObjectType::Annotation, a)
        .expect("object")
        .expect("state")
        .base();
    let mut del = change(Op::Del, ObjectType::Annotation, a, None);
    del.base = Some(hlc.clone());
    let mut style = change(
        Op::Patch,
        ObjectType::Annotation,
        a,
        Some(object(
            json!({ "aa:style": { "kind": "highlight", "color": "#00ff00" } }),
        )),
    );
    style.base = Some(hlc.clone());
    let mut device_name = change(
        Op::Patch,
        ObjectType::Device,
        device(1).to_urn(),
        Some(object(json!({ "body": "kein Notiztext" }))),
    );
    device_name.base = Some(hlc);
    for refused in [del, style, device_name] {
        assert!(matches!(
            store.write(refused),
            Err(StoreError::Line(LineError::Invalid(_)))
        ));
    }
    assert_eq!(setup.own_lines(), lines);
}

#[test]
fn the_trash_empties_after_30_days_on_every_device() {
    let setup = Setup::new("store-trash");
    let store = setup.open();
    let (a, b, c) = (annotation(1), annotation(2), annotation(3));
    for n in [a, b] {
        store.write(put(n, None)).expect("put");
    }
    let (anchor, data) = anchor_data(a, SHA);
    store
        .write(change(Op::Put, ObjectType::Anchor, anchor, Some(data)))
        .expect("anchor");
    store
        .delete(ObjectType::Annotation, a, Some(doc()))
        .expect("delete a");
    store
        .delete(ObjectType::Annotation, b, Some(doc()))
        .expect("delete b");
    // The Mac deleted c; this device empties the trash for it as well.
    let mut mac = Writer::new(2);
    mac.write(&*setup.files, put(c, None), NOV);
    mac.write(
        &*setup.files,
        change(Op::Del, ObjectType::Annotation, c, None),
        NOV,
    );
    store.refresh().expect("refresh");
    assert_eq!(store.trash(None).expect("trash").len(), 3);

    setup.clock.set(NOV + 10 * DAY);
    store
        .restore(ObjectType::Annotation, b, Some(doc()))
        .expect("restore b");

    setup.clock.set(NOV + 30 * DAY - 1);
    let refreshed = store.refresh().expect("before");
    assert_eq!((refreshed.purged, refreshed.purge_error), (0, None));
    assert_eq!(store.trash(None).expect("trash").len(), 2);

    setup.clock.set(NOV + 30 * DAY);
    // While a log of another device is evicted, a restore could lie in it: nothing is
    // deleted for good.
    let mac_log = log_path(device(2), &month_of(NOV));
    setup.files.set_state(&mac_log, FileState::NotDownloaded);
    let refreshed = store.refresh().expect("evicted");
    assert_eq!(refreshed.evicted, vec![mac_log.clone()]);
    assert_eq!(refreshed.purged, 0);
    assert_eq!(store.trash(None).expect("trash").len(), 2);
    setup.files.set_state(&mac_log, FileState::Local);

    let refreshed = store.refresh().expect("after");
    assert_eq!((refreshed.purged, refreshed.purge_error), (2, None));
    assert!(store.trash(None).expect("trash").is_empty());
    for n in [a, c] {
        let state = store
            .object(&ObjectType::Annotation, n)
            .expect("object")
            .expect("tombstone");
        assert!(matches!(state.status(), ObjectStatus::Purged { .. }));
    }
    assert_eq!(
        store.object(&ObjectType::Anchor, anchor).expect("anchor"),
        None
    );
    assert_eq!(
        store
            .annotations(doc())
            .expect("live")
            .iter()
            .map(ObjectState::id)
            .collect::<Vec<_>>(),
        [b]
    );
    let purges = setup
        .files
        .content(&setup.own_log())
        .lines()
        .filter(|line| line.contains("\"op\":\"purge\""))
        .count();
    assert_eq!(purges, 2);

    // An anchor the Mac computes later for the purged annotation stays away.
    let (late, data) = anchor_data(a, SHA2);
    mac.write(
        &*setup.files,
        change(Op::Put, ObjectType::Anchor, late, Some(data)),
        NOV + 30 * DAY + 1,
    );
    store.refresh().expect("late anchor");
    assert_eq!(store.object(&ObjectType::Anchor, late).expect("late"), None);
    assert!(store.anchors(doc()).expect("anchors").is_empty());
    assert_eq!(Anchor::id_for(a, SHA), anchor);
}

#[test]
fn a_log_waiting_at_a_line_in_transfer_holds_up_the_trash() {
    let setup = Setup::new("store-trash-waiting");
    let store = setup.open();
    let c = annotation(3);
    let mut mac = Writer::new(2);
    mac.write(&*setup.files, put(c, None), NOV);
    mac.write(
        &*setup.files,
        change(Op::Del, ObjectType::Annotation, c, None),
        NOV,
    );
    // The sync service has brought only the start of the next line, maybe a restore.
    let mac_log = log_path(device(2), &month_of(NOV));
    setup.files.add(&mac_log, b"{\"v\":1,\"seq\":3");

    setup.clock.set(NOV + 30 * DAY);
    let refreshed = store.refresh().expect("waiting");
    assert_eq!(refreshed.waiting, vec![mac_log.clone()]);
    assert_eq!(refreshed.purged, 0);
    assert_eq!(store.trash(None).expect("trash").len(), 1);
    assert!(store.quarantine().expect("quarantine").is_empty());

    // A day later the piece is in quarantine, and the trash is emptied.
    setup.clock.set(NOV + 31 * DAY);
    let refreshed = store.refresh().expect("a day later");
    assert!(refreshed.waiting.is_empty());
    assert_eq!(refreshed.purged, 1);
    let quarantine = store.quarantine().expect("quarantine");
    assert_eq!(quarantine.len(), 1);
    assert_eq!(quarantine[0].path, mac_log);
    assert_eq!(quarantine[0].reason, QuarantineReason::Damaged);
    assert_eq!(quarantine[0].since, NOV + 31 * DAY);
}

#[test]
fn opening_empties_the_trash_as_well() {
    let setup = Setup::new("store-trash-open");
    let store = setup.open();
    let a = annotation(1);
    store.write(put(a, None)).expect("put");
    store
        .delete(ObjectType::Annotation, a, Some(doc()))
        .expect("delete");
    drop(store);
    setup.clock.set(NOV + 31 * DAY);
    let store = setup.open();
    assert!(store.trash(None).expect("trash").is_empty());
    assert!(matches!(
        store
            .object(&ObjectType::Annotation, a)
            .expect("object")
            .map(|state| state.status()),
        Some(ObjectStatus::Purged { .. })
    ));
}

#[test]
fn a_failing_local_state_does_not_fail_the_change() {
    let setup = Setup::new("store-cache-error");
    let store = setup.open();
    let a = annotation(1);
    store.write(put(a, None)).expect("put");
    let style = || {
        change(
            Op::Patch,
            ObjectType::Annotation,
            a,
            Some(object(
                json!({ "aa:style": { "kind": "highlight", "color": "#00ff00" } }),
            )),
        )
    };

    // The local state fails on writing, but can still be read: the state comes from
    // the state before with the line applied.
    {
        let conn = Connection::open(setup.cache().join(STATE_FILE)).expect("raw");
        conn.execute_batch("CREATE TRIGGER no_update BEFORE UPDATE ON objects BEGIN SELECT RAISE(ABORT, 'gesperrt'); END")
            .expect("trigger");
    }
    let written = store.write(style()).expect("write");
    assert!(matches!(written.cache_error, Some(StoreError::Cache(_))));
    let state = written.state.expect("state");
    assert_eq!(state.status(), ObjectStatus::Live);
    let fields = state.fields().expect("fields");
    assert_eq!(fields["aa:style"]["color"], json!("#00ff00"));
    assert!(fields.contains_key("target"));

    // The local state cannot even be read: no state, but the change is made.
    {
        let conn = Connection::open(setup.cache().join(STATE_FILE)).expect("raw");
        conn.execute_batch("DROP TABLE objects").expect("drop");
    }
    let written = store.write(style()).expect("write");
    assert!(matches!(written.cache_error, Some(StoreError::Cache(_))));
    assert_eq!(written.state, None);
    assert_eq!(setup.own_lines(), 3);

    // The next start builds the local state again, from the log.
    drop(store);
    let store = setup.open();
    let state = store
        .object(&ObjectType::Annotation, a)
        .expect("object")
        .expect("state");
    assert_eq!(
        state.fields().expect("fields")["aa:style"]["color"],
        json!("#00ff00")
    );
}

#[test]
fn reading_takes_over_the_time_of_other_devices() {
    let setup = Setup::new("store-observe");
    let store = setup.open();
    let mut mac = Writer::new(2);
    let name = |text: &str| {
        change(
            Op::Patch,
            ObjectType::Device,
            device(2).to_urn(),
            Some(object(json!({ "name": text }))),
        )
    };
    let ahead = mac.write(&*setup.files, name("Mac"), NOV + 3_600_000);
    // A line two days ahead does not count, and does not hide the one before.
    mac.write(&*setup.files, name("Mac morgen"), NOV + 2 * DAY);
    store.refresh().expect("refresh");
    let written = store.write(put(annotation(1), None)).expect("write");
    assert!(written.appended.line.hlc > ahead.hlc);
    assert!(written.appended.line.hlc.millis < NOV + DAY);
}

#[test]
fn an_evicted_library_json_is_asked_for() {
    let setup = Setup::new("store-evicted-library");
    drop(setup.open());
    setup
        .files
        .set_state(crate::LIBRARY_FILE, FileState::NotDownloaded);
    assert_eq!(
        setup.try_open().err(),
        Some(StoreError::NotDownloaded(crate::LIBRARY_FILE.to_owned()))
    );
    assert!(
        setup
            .files
            .with(|fake| fake.downloads.contains(&crate::LIBRARY_FILE.to_owned()))
    );
}

/// Sets the format version in `library.json`, keeping its id.
fn set_format(setup: &Setup, v: u64) {
    let id = crate::read_library_id(&*setup.files)
        .expect("id")
        .expect("some");
    setup.files.put(
        crate::LIBRARY_FILE,
        format!("{{\"v\":{v},\"id\":\"{id}\"}}\n").as_bytes(),
    );
}

/// Files written so far: appends, created and replaced files.
fn writes(setup: &Setup) -> (usize, usize, usize) {
    setup
        .files
        .with(|fake| (fake.appends, fake.creates, fake.replaces))
}

#[test]
fn a_library_in_a_newer_format_is_read_but_not_written() {
    let setup = Setup::new("store-newer-format");
    let store = setup.open();
    let (a, b) = (annotation(1), annotation(2));
    store.write(put(a, None)).expect("put a");
    store
        .delete(ObjectType::Annotation, a, Some(doc()))
        .expect("delete a");
    drop(store);
    set_format(&setup, 2);
    // Another device writes in the new format; its lines of this version are still read.
    let mut mac = Writer::new(2);
    mac.write(&*setup.files, put(b, None), NOV);

    setup.clock.set(NOV + 31 * DAY);
    let before = writes(&setup);
    let store = setup.open();
    assert_eq!(store.newer_format(), Some(2));
    assert_eq!(
        store
            .annotations(doc())
            .expect("live")
            .iter()
            .map(ObjectState::id)
            .collect::<Vec<_>>(),
        [b]
    );
    // Out of the trash only after an update: the purge would be a write.
    let refreshed = store.refresh().expect("refresh");
    assert_eq!((refreshed.purged, refreshed.purge_error), (0, None));
    assert_eq!(store.trash(None).expect("trash").len(), 1);
    assert_eq!(
        store.write(put(annotation(3), None)),
        Err(StoreError::ReadOnly(2))
    );
    assert_eq!(
        store.restore(ObjectType::Annotation, a, Some(doc())),
        Err(StoreError::ReadOnly(2))
    );
    assert_eq!(writes(&setup), before);
    // Nor a compacted state (#38).
    assert!(!refreshed.snapshot_written);
    assert!(setup.files.paths(crate::STATE_FOLDER).is_empty());
}

#[test]
fn an_evicted_library_json_holds_up_the_trash() {
    let setup = Setup::new("store-evicted-library-trash");
    let store = setup.open();
    let a = annotation(1);
    store.write(put(a, None)).expect("put");
    store
        .delete(ObjectType::Annotation, a, Some(doc()))
        .expect("delete");
    setup.clock.set(NOV + 31 * DAY);
    // It may name a newer version by now: nothing that cannot be taken back.
    setup
        .files
        .set_state(crate::LIBRARY_FILE, FileState::NotDownloaded);
    let refreshed = store.refresh().expect("evicted");
    assert_eq!(refreshed.purged, 0);
    assert_eq!(store.trash(None).expect("trash").len(), 1);
    assert!(
        setup
            .files
            .with(|fake| fake.downloads.contains(&crate::LIBRARY_FILE.to_owned()))
    );
    setup.files.set_state(crate::LIBRARY_FILE, FileState::Local);
    assert_eq!(store.refresh().expect("local").purged, 1);
}

#[test]
fn a_library_moved_to_a_newer_format_turns_read_only_on_the_next_pass() {
    let setup = Setup::new("store-newer-format-later");
    let store = setup.open();
    store.write(put(annotation(1), None)).expect("put");
    set_format(&setup, 2);
    assert_eq!(store.newer_format(), None);
    store.refresh().expect("refresh");
    assert_eq!(store.newer_format(), Some(2));
    assert_eq!(
        store.write(put(annotation(2), None)),
        Err(StoreError::ReadOnly(2))
    );
    // Back to version 1 the store stays read-only until it is opened again.
    set_format(&setup, 1);
    store.refresh().expect("again");
    assert_eq!(store.newer_format(), Some(2));
    drop(store);
    let store = setup.open();
    assert_eq!(store.newer_format(), None);
    store
        .write(put(annotation(2), None))
        .expect("writable again");
}

#[test]
fn recording_a_change_takes_less_than_10_ms() {
    let folder = Folder::new("store-timing");
    let files: Arc<dyn LibraryFiles> = Arc::new(FsFiles::new(folder.path().join("library")));
    let identity = Arc::new(DeviceIdentity::open(&folder.path().join("data")).expect("identity"));
    let clock: Arc<dyn WallClock> = Arc::new(ManualClock::new(NOV));
    let log = LogStore::open(Arc::clone(&files), identity, clock).expect("log");
    let mut state = LocalState::open(&folder.path().join("cache"), None).expect("state");
    let mut times: Vec<Duration> = (0..200u8)
        .map(|n| {
            let change = if n % 2 == 0 {
                put(annotation(n), Some("Notiz"))
            } else {
                note(annotation(n - 1), "Geaendert", Some(Vec::new()))
            };
            let appended = log.append(change).expect("append");
            let start = Instant::now();
            state.record(&appended).expect("record");
            start.elapsed()
        })
        .collect();
    times.sort();
    let median = times[times.len() / 2];
    println!("median of record over 200 changes: {median:?}");
    assert!(median < Duration::from_millis(10), "{median:?}");
}

/// Writes the notes "Eins" and "Zwei" to annotation 1, "Zwei" a second later, then lets
/// the sync service bring back the version of the own log with only the first line,
/// with or without the newer version as a conflict copy beside it (#188). The wall
/// clock then stands between the two, so only the time of the lost line puts the next
/// one after it. Returns the old id and the time of the lost line.
fn bring_back_own_log(setup: &Setup, copy: bool) -> (DeviceId, Hlc) {
    let store = setup.open();
    let a = annotation(1);
    store.write(put(a, Some("Eins"))).expect("put");
    setup.clock.set(NOV + 1000);
    let lost = store.write(note(a, "Zwei", None)).expect("note");
    drop(store);
    setup.clock.set(NOV + 500);
    let path = setup.own_log();
    let content = setup.files.content(&path);
    let first = content.lines().next().expect("first line");
    setup.files.put(&path, format!("{first}\n").as_bytes());
    if copy {
        let copy = path.replace(".jsonl", " (Konflikt).jsonl");
        setup.files.put(&copy, content.as_bytes());
    }
    (setup.identity.id(), lost.appended.line.hlc)
}

/// The note text of annotation 1 in a local state built from the logs alone.
fn fresh_note(setup: &Setup) -> Option<String> {
    let dir = setup.folder.path().join("fresh");
    let library = crate::library::read_library_id(&*setup.files).expect("library");
    let mut state = LocalState::open(&dir, library.as_deref()).expect("state");
    state.refresh(&*setup.files, None, NOV).expect("refresh");
    let object = state
        .object(&ObjectType::Annotation, annotation(1))
        .expect("object")?;
    object.fields()?["body"][0]["value"]
        .as_str()
        .map(str::to_owned)
}

/// Every valid line in the logs, with its time: no two may share one.
fn assert_unique_times(setup: &Setup) {
    let mut times = std::collections::BTreeMap::new();
    for path in setup.files.paths(crate::files::LOG_FOLDER) {
        for text in setup.files.content(&path).lines() {
            let Ok(line) = annotate_model::LogLine::decode(text) else {
                continue;
            };
            if let Some(other) = times.insert(line.hlc, text.to_owned()) {
                assert_eq!(other, text, "two lines with the same time");
            }
        }
    }
}

#[test]
fn a_log_brought_back_with_a_conflict_copy_takes_a_new_id_on_reopen() {
    let setup = Setup::new("store-revert-copy");
    let (old, lost) = bring_back_own_log(&setup, true);
    let store = setup.open();
    let renewed = store.device().expect("device");
    assert_ne!(renewed, old);
    let written = store
        .write(note(annotation(1), "Drei", None))
        .expect("note");
    assert_eq!(written.appended.line.seq, 1);
    assert_eq!(written.appended.line.hlc.device, renewed);
    assert!(written.appended.line.hlc > lost);
    assert_eq!(fresh_note(&setup).as_deref(), Some("Drei"));
    assert_unique_times(&setup);
}

#[test]
fn a_log_brought_back_without_a_copy_takes_a_new_id_on_reopen() {
    let setup = Setup::new("store-revert-gone");
    let (old, _) = bring_back_own_log(&setup, false);
    let store = setup.open();
    let renewed = store.device().expect("device");
    assert_ne!(renewed, old);
    // Without the copy the time of the lost line is gone; the wall clock stands before
    // it (`docs/store.md`, "Grenzen"). The lost line is in no log, so nothing is merged
    // against it.
    let written = store
        .write(note(annotation(1), "Drei", None))
        .expect("note");
    assert_eq!(written.appended.line.seq, 1);
    assert_eq!(fresh_note(&setup).as_deref(), Some("Drei"));
    assert_unique_times(&setup);
}

#[test]
fn a_log_cut_while_open_takes_one_new_id() {
    let setup = Setup::new("store-revert-running");
    let store = setup.open();
    let old = store.device().expect("device");
    store.write(put(annotation(1), Some("Eins"))).expect("put");
    store
        .write(note(annotation(1), "Zwei", None))
        .expect("note");
    let path = setup.own_log();
    let content = setup.files.content(&path);
    let first = content.lines().next().expect("first line");
    setup.files.put(&path, format!("{first}\n").as_bytes());
    // Reading forgets the second line in the local state; the id changes before that.
    store.refresh().expect("refresh");
    let renewed = store.device().expect("device");
    assert_ne!(renewed, old);
    drop(store);
    let store = setup.open();
    assert_eq!(store.device().expect("device"), renewed);
    let written = store
        .write(note(annotation(1), "Drei", None))
        .expect("note");
    assert_eq!(written.appended.line.hlc.device, renewed);
    assert_eq!(written.appended.line.seq, 1);
    assert_unique_times(&setup);
}

#[test]
fn a_new_local_state_finds_the_newer_own_lines_in_the_copy() {
    let setup = Setup::new("store-revert-new-cache");
    let (old, lost) = bring_back_own_log(&setup, true);
    std::fs::remove_dir_all(setup.cache()).expect("remove cache");
    let store = setup.open();
    let renewed = store.device().expect("device");
    assert_ne!(renewed, old);
    // The clock goes on after the lines of the copy, also those of the old id.
    let written = store
        .write(note(annotation(1), "Drei", None))
        .expect("note");
    assert!(written.appended.line.hlc > lost);
    assert_eq!(fresh_note(&setup).as_deref(), Some("Drei"));
    assert_unique_times(&setup);
}

#[test]
fn a_restart_or_an_older_copy_keeps_the_id() {
    let setup = Setup::new("store-revert-none");
    let store = setup.open();
    let device = store.device().expect("device");
    store.write(put(annotation(1), Some("Eins"))).expect("put");
    store
        .write(note(annotation(1), "Zwei", None))
        .expect("note");
    drop(store);
    let store = setup.open();
    assert_eq!(store.device().expect("device"), device);
    // A conflict copy with an older version of the own log is no step back.
    let path = setup.own_log();
    let content = setup.files.content(&path);
    let first = content.lines().next().expect("first line");
    let copy = path.replace(".jsonl", " (Konflikt).jsonl");
    setup.files.put(&copy, format!("{first}\n").as_bytes());
    store.refresh().expect("refresh");
    assert_eq!(store.device().expect("device"), device);
    drop(store);
    let store = setup.open();
    assert_eq!(store.device().expect("device"), device);
    let written = store
        .write(note(annotation(1), "Drei", None))
        .expect("note");
    assert_eq!(written.appended.line.seq, 3);
    assert_eq!(written.appended.line.hlc.device, device);
}

#[test]
fn opening_and_refreshing_list_only_the_logs() {
    let setup = Setup::new("store-list-folder");
    setup.files.put("Bücher/Lehrbuch.pdf", b"%PDF-1.7");
    setup.files.put("Skript.pdf", b"%PDF-1.7");
    let mut other = Writer::new(9);
    other.write(&*setup.files, put(annotation(1), Some("fremd")), NOV - DAY);
    let store = setup.open();
    store.write(put(annotation(2), None)).expect("write");
    let refreshed = store.refresh().expect("refresh");
    assert_eq!(refreshed.changed, 0);
    assert!(
        store
            .object(&ObjectType::Annotation, annotation(1))
            .expect("object")
            .is_some()
    );
    other.write(&*setup.files, put(annotation(3), None), NOV);
    assert_eq!(store.refresh().expect("refresh").changed, 1);
    // Neither opening nor writing nor refreshing walks the whole library, only the folder
    // of the logs (#35).
    assert_eq!(setup.files.with(|fake| fake.lists), 0);
}

/// A second device on the same library, with its own id, cache and clock.
fn second(setup: &Setup, name: &str) -> Setup {
    let other = Setup::new(name);
    Setup {
        files: Arc::clone(&setup.files),
        ..other
    }
}

fn ids(states: &[ObjectState]) -> Vec<ObjectId> {
    states.iter().map(ObjectState::id).collect()
}

#[test]
fn a_new_device_starts_from_the_compacted_state_of_another() {
    let mac = Setup::new("store-snapshot-mac");
    let store = mac.open();
    store.write(put(annotation(1), Some("Erste"))).expect("put");
    store.write(put(annotation(2), None)).expect("put");
    let refreshed = store.refresh().expect("refresh");
    assert!(refreshed.snapshot_written, "{refreshed:?}");
    let path = crate::state_path(mac.identity.id());
    assert!(mac.files.exists(&path));
    // A line after the compacted state.
    store.write(put(annotation(3), None)).expect("put");

    let ipad = second(&mac, "store-snapshot-ipad");
    let new = ipad.open();
    let opening = new.take_opening_pass().expect("opening pass");
    assert_eq!(opening.started_from.as_deref(), Some(path.as_str()));
    assert_eq!(opening.lines, 1, "only the line after the compacted state");
    assert_eq!(
        ids(&new.annotations(doc()).expect("ipad")),
        ids(&store.annotations(doc()).expect("mac"))
    );
    // Taken over today: the iPad writes its own only tomorrow.
    assert!(!opening.snapshot_written);
    assert!(!mac.files.exists(&crate::state_path(ipad.identity.id())));

    // A cache that is not empty reads on from its positions.
    drop(new);
    let again = ipad.open();
    assert_eq!(again.take_opening_pass().expect("pass").started_from, None);
}

#[test]
fn the_clock_runs_past_the_times_of_a_compacted_state() {
    let mac = Setup::new("store-snapshot-clock-mac");
    // The Mac clock stands ten hours ahead of the iPad.
    mac.clock.set(NOV + 10 * 3_600_000);
    let store = mac.open();
    let a = annotation(1);
    store.write(put(a, None)).expect("put");
    store.refresh().expect("refresh");
    let mac_time = store
        .object(&ObjectType::Annotation, a)
        .expect("object")
        .expect("state")
        .field_time("aa:style")
        .expect("time");

    let ipad = second(&mac, "store-snapshot-clock-ipad");
    let new = ipad.open();
    assert!(
        new.take_opening_pass()
            .expect("pass")
            .started_from
            .is_some()
    );
    let written = new
        .write(change(
            Op::Patch,
            ObjectType::Annotation,
            a,
            Some(object(
                json!({ "aa:style": { "kind": "highlight", "color": "#0A84FF" } }),
            )),
        ))
        .expect("patch");
    assert!(written.appended.line.hlc > mac_time);
    let style = written.state.expect("state").fields().expect("fields")["aa:style"].clone();
    assert_eq!(style["color"], "#0A84FF");
}

#[test]
fn the_compacted_state_is_written_once_a_day_and_only_after_a_change() {
    let setup = Setup::new("store-snapshot-daily");
    let store = setup.open();
    store.write(put(annotation(1), None)).expect("put");
    assert!(store.refresh().expect("refresh").snapshot_written);
    store.write(put(annotation(2), None)).expect("put");
    assert!(!store.refresh().expect("same day").snapshot_written);

    setup.clock.set(NOV + DAY);
    assert!(store.refresh().expect("next day").snapshot_written);
    setup.clock.set(NOV + 2 * DAY);
    assert!(!store.refresh().expect("nothing new").snapshot_written);
    store.write(put(annotation(3), None)).expect("put");
    assert!(store.refresh().expect("changed").snapshot_written);

    // A failed write is tried again in the next pass.
    setup.clock.set(NOV + 3 * DAY);
    store.write(put(annotation(4), None)).expect("put");
    setup.files.with(|fake| {
        fake.replace_faults.push_back(FileError::Io("full".into()));
        fake.replace_faults.push_back(FileError::Io("full".into()));
    });
    // The device entry of the new day takes the first fault.
    let failed = store.refresh().expect("failed");
    assert!(!failed.snapshot_written);
    assert_eq!(
        failed.snapshot_error,
        Some(StoreError::File(FileError::Io("full".into())))
    );
    assert!(store.refresh().expect("again").snapshot_written);
}

#[test]
fn an_evicted_compacted_state_is_waited_for_up_to_a_minute() {
    let mac = Setup::new("store-snapshot-evicted-mac");
    let store = mac.open();
    store.write(put(annotation(1), None)).expect("put");
    assert!(store.refresh().expect("refresh").snapshot_written);
    let path = crate::state_path(mac.identity.id());
    let log = mac.own_log();
    // On the iPad both the compacted state and the logs are evicted.
    mac.files.set_state(&path, FileState::NotDownloaded);
    mac.files.set_state(&log, FileState::NotDownloaded);

    let ipad = second(&mac, "store-snapshot-evicted-ipad");
    let new = ipad.open();
    let pass = new.take_opening_pass().expect("pass");
    assert_eq!(pass.evicted, std::slice::from_ref(&path));
    assert_eq!(pass.lines, 0);
    assert!(new.annotations(doc()).expect("none yet").is_empty());
    assert!(mac.files.with(|fake| fake.downloads.contains(&path)));
    ipad.clock.set(NOV + SNAPSHOT_WAIT_MS);
    assert_eq!(
        new.refresh().expect("still").evicted,
        std::slice::from_ref(&path)
    );
    // Once it is there, it is taken over, while the log is still evicted.
    mac.files.set_state(&path, FileState::Local);
    let refreshed = new.refresh().expect("arrived");
    assert_eq!(refreshed.started_from.as_deref(), Some(path.as_str()));
    assert_eq!(
        refreshed.changed, 1,
        "the objects taken over count as changed"
    );
    assert_eq!(new.annotations(doc()).expect("live").len(), 1);
    let asked = mac.files.with(|fake| {
        fake.downloads
            .iter()
            .filter(|asked| **asked == path)
            .count()
    });
    assert_eq!(asked, 1, "asked for once");

    // After a minute the logs are read instead.
    mac.files.set_state(&path, FileState::NotDownloaded);
    let late = second(&mac, "store-snapshot-evicted-late");
    let late_store = late.open();
    assert_eq!(
        late_store.take_opening_pass().expect("pass").evicted,
        std::slice::from_ref(&path)
    );
    late.clock.set(NOV + SNAPSHOT_WAIT_MS + 1);
    let refreshed = late_store.refresh().expect("logs");
    assert_eq!(refreshed.started_from, None);
    assert_eq!(refreshed.evicted, std::slice::from_ref(&log));
    mac.files.set_state(&log, FileState::Local);
    late_store.refresh().expect("log arrived");
    assert_eq!(late_store.annotations(doc()).expect("live").len(), 1);
}

#[test]
fn with_every_log_on_the_device_an_evicted_compacted_state_is_not_waited_for() {
    let mac = Setup::new("store-snapshot-local-logs-mac");
    let store = mac.open();
    store.write(put(annotation(1), None)).expect("put");
    assert!(store.refresh().expect("refresh").snapshot_written);
    let path = crate::state_path(mac.identity.id());
    mac.files.set_state(&path, FileState::NotDownloaded);

    let ipad = second(&mac, "store-snapshot-local-logs-ipad");
    let new = ipad.open();
    let pass = new.take_opening_pass().expect("pass");
    assert!(pass.evicted.is_empty(), "{pass:?}");
    assert_eq!(pass.started_from, None);
    assert_eq!(new.annotations(doc()).expect("live").len(), 1);
}

#[test]
fn the_latest_usable_compacted_state_is_taken_over() {
    let mac = Setup::new("store-snapshot-latest-mac");
    let store = mac.open();
    store.write(put(annotation(1), None)).expect("put");
    assert!(store.refresh().expect("refresh").snapshot_written);
    let older = crate::state_path(mac.identity.id());
    let bytes = mac.files.with(|fake| fake.files[&older].0.clone());
    // A later file of another device that is broken, and an even later one that is a
    // copy of the Mac's under another name: both are passed over.
    let broken = crate::state_path(device(7));
    let copy = crate::state_path(device(8));
    mac.files.put(&broken, b"broken");
    mac.files.put(&copy, &bytes);
    mac.files.with(|fake| {
        fake.modified.insert(older.clone(), 10);
        fake.modified.insert(broken.clone(), 20);
        fake.modified.insert(copy.clone(), 30);
    });

    let ipad = second(&mac, "store-snapshot-latest-ipad");
    let new = ipad.open();
    let pass = new.take_opening_pass().expect("pass");
    assert_eq!(pass.started_from.as_deref(), Some(older.as_str()));
    assert_eq!(new.annotations(doc()).expect("live").len(), 1);
}

#[test]
fn a_compacted_state_shows_that_the_own_log_went_back() {
    let setup = Setup::new("store-snapshot-own-back");
    let store = setup.open();
    store.write(put(annotation(1), None)).expect("put");
    let before = setup.files.content(&setup.own_log());
    store.write(put(annotation(2), None)).expect("put");
    store.write(put(annotation(3), None)).expect("put");
    assert!(store.refresh().expect("refresh").snapshot_written);
    let old = store.device().expect("device");
    drop(store);
    // The cache is gone, and the sync service brought back the log with one line.
    std::fs::remove_dir_all(setup.cache()).expect("cache");
    setup.files.put(&setup.own_log(), before.as_bytes());

    let store = setup.open();
    assert!(
        store
            .take_opening_pass()
            .expect("pass")
            .started_from
            .is_some()
    );
    assert_ne!(store.device().expect("device"), old, "a new id at once");
    assert_eq!(store.annotations(doc()).expect("live").len(), 3);
}

#[test]
fn of_two_usable_compacted_states_the_latest_change_wins() {
    let mac = Setup::new("store-snapshot-two-mac");
    let mac_store = mac.open();
    mac_store.write(put(annotation(1), None)).expect("put");
    assert!(mac_store.refresh().expect("mac").snapshot_written);
    let phone = second(&mac, "store-snapshot-two-phone");
    let phone_store = phone.open();
    // The phone started from the Mac's state; on the next day it writes its own.
    phone.clock.set(NOV + DAY);
    phone_store.write(put(annotation(2), None)).expect("put");
    assert!(phone_store.refresh().expect("phone").snapshot_written);
    let (mac_path, phone_path) = (
        crate::state_path(mac.identity.id()),
        crate::state_path(phone.identity.id()),
    );
    let started = |name: &str, mac_at: u64, phone_at: u64| {
        mac.files.with(|fake| {
            fake.modified.insert(mac_path.clone(), mac_at);
            fake.modified.insert(phone_path.clone(), phone_at);
        });
        let new = second(&mac, name);
        let store = new.open();
        store
            .take_opening_pass()
            .expect("pass")
            .started_from
            .expect("from a compacted state")
    };
    assert_eq!(started("store-snapshot-two-a", 10, 20), phone_path);
    assert_eq!(started("store-snapshot-two-b", 20, 10), mac_path);
    // The same time: the larger path first.
    let larger = mac_path.clone().max(phone_path.clone());
    assert_eq!(started("store-snapshot-two-c", 10, 10), larger);
}

#[test]
fn a_clock_set_back_ends_the_waiting_for_a_compacted_state() {
    let mac = Setup::new("store-snapshot-clock-back-mac");
    let store = mac.open();
    store.write(put(annotation(1), None)).expect("put");
    assert!(store.refresh().expect("refresh").snapshot_written);
    let path = crate::state_path(mac.identity.id());
    mac.files.set_state(&path, FileState::NotDownloaded);
    mac.files
        .set_state(&mac.own_log(), FileState::NotDownloaded);

    let ipad = second(&mac, "store-snapshot-clock-back-ipad");
    let new = ipad.open();
    assert_eq!(
        new.take_opening_pass().expect("pass").evicted,
        std::slice::from_ref(&path)
    );
    ipad.clock.set(NOV - DAY);
    let refreshed = new.refresh().expect("clock back");
    assert_eq!(refreshed.started_from, None);
    assert!(!refreshed.evicted.contains(&path), "{refreshed:?}");
}

#[test]
fn a_library_that_is_not_reachable_is_neither_read_nor_written() {
    // #238 on a real folder: the library is moved away (or its volume unmounted) while
    // the folder above stays writable.
    let folder = Folder::new("store-unreachable");
    let root = folder.path().join("Bib");
    let away = folder.path().join("weg");
    let data = folder.path().join("data");
    let identity = Arc::new(DeviceIdentity::open(&data).expect("identity"));
    let store = LibraryStore::open(
        Arc::new(FsFiles::new(&root)) as Arc<dyn LibraryFiles>,
        Arc::clone(&identity),
        Arc::new(ManualClock::new(NOV)) as Arc<dyn WallClock>,
        &folder.path().join("cache"),
    )
    .expect("open");
    store.write(put(annotation(1), Some("eins"))).expect("one");
    let device = identity.id();
    let device_json = fs::read(data.join(crate::DEVICE_FILE)).expect("device.json");

    fs::rename(&root, &away).expect("move away");
    assert_eq!(store.refresh().err(), Some(StoreError::Unreachable));
    assert_eq!(
        store.write(put(annotation(2), Some("zwei"))).err(),
        Some(StoreError::Unreachable)
    );
    assert!(!root.exists(), "no folder at the old place");
    assert_eq!(identity.id(), device);
    assert_eq!(
        fs::read(data.join(crate::DEVICE_FILE)).expect("device.json"),
        device_json
    );

    fs::rename(&away, &root).expect("back");
    store.refresh().expect("refresh");
    let written = store.write(put(annotation(2), Some("zwei"))).expect("two");
    assert_eq!(identity.id(), device);
    assert_eq!(written.appended.line.seq, 2);
    let logs = fs::read_dir(root.join("Amiscara Annotate/log"))
        .expect("logs")
        .count();
    assert_eq!(logs, 1, "one device folder");
}
