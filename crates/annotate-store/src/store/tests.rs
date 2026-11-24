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
