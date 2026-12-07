use std::sync::Arc;

use annotate_model::{ObjectId, ObjectType, Op};
use serde_json::json;

use super::*;
use crate::clock::{WallClock, month_of};
use crate::device::DeviceIdentity;
use crate::files::LibraryFiles;
use crate::log::{Change, DeviceEntry, MAX_IDS, device_entry_path, log_path};
use crate::state::LocalState;
use crate::state::tests::{Row, rows};
use crate::testing::lines::{Writer, annotation, annotation_data, body, change, doc, object};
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

    fn open(&self) -> LibraryStore {
        self.open_with(Arc::clone(&self.identity))
    }

    /// Opens the library after a restart of the app: the device id read anew from
    /// `device.json`.
    fn restart(&self) -> LibraryStore {
        let identity = DeviceIdentity::open(&self.folder.path().join("data")).expect("identity");
        self.open_with(Arc::new(identity))
    }

    fn open_with(&self, identity: Arc<DeviceIdentity>) -> LibraryStore {
        LibraryStore::open(
            Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
            identity,
            Arc::clone(&self.clock) as Arc<dyn WallClock>,
            &self.folder.path().join("cache"),
        )
        .expect("open")
    }

    fn own_log(&self) -> String {
        log_path(self.identity.id(), &month_of(self.clock.now_ms()))
    }

    /// Paths in the log folder of `device`.
    fn folder_of(&self, device: DeviceId) -> Vec<String> {
        self.files.paths(&format!("{LOG_FOLDER}{device}/"))
    }

    fn creates(&self) -> usize {
        self.files.with(|fake| fake.creates)
    }

    /// Rows of a local state built from the logs alone.
    fn fresh_rows(&self) -> Vec<Row> {
        let dir = self.folder.path().join(format!(
            "fresh-{}",
            self.files.with(|fake| fake.files.len())
        ));
        let library = crate::library::read_library_id(&*self.files).expect("library");
        let mut state = LocalState::open(&dir, library.as_deref()).expect("state");
        state
            .refresh(&*self.files, None, self.clock.now_ms())
            .expect("refresh");
        rows(&state)
    }
}

fn put(n: ObjectId, text: &str) -> Change {
    let mut data = annotation_data(n, doc(), None);
    data.insert("body".into(), body(text));
    change(Op::Put, ObjectType::Annotation, n, Some(data))
}

fn note(n: ObjectId, text: &str) -> Change {
    change(
        Op::Patch,
        ObjectType::Annotation,
        n,
        Some(object(json!({ "body": body(text) }))),
    )
}

/// Writes three lines, then lets the sync service bring back the version of the own log
/// with only the first line and keep the newer one as a conflict copy beside it, as in
/// #188. Returns the old id, the conflict copy and the two lines only the copy holds.
fn bring_back(setup: &Setup) -> (DeviceId, String, String) {
    let store = setup.open();
    let a = annotation(1);
    store.write(put(a, "Eins")).expect("put");
    store.write(note(a, "Zwei")).expect("note");
    store.write(note(annotation(1), "Drei")).expect("note");
    drop(store);
    let path = setup.own_log();
    let content = setup.files.content(&path);
    let (first, rest) = content.split_once('\n').expect("first line");
    setup.files.put(&path, format!("{first}\n").as_bytes());
    let copy = path.replace(".jsonl", " (Konflikt).jsonl");
    setup.files.put(&copy, content.as_bytes());
    (setup.identity.id(), copy, rest.to_owned())
}

/// The files of taken over lines in the folder of `device`.
fn adopted(setup: &Setup, device: DeviceId) -> Vec<String> {
    setup
        .folder_of(device)
        .into_iter()
        .filter(|path| path.rsplit('/').next().is_some_and(is_adopted))
        .collect()
}

#[test]
fn names_of_taken_over_lines() {
    assert!(is_adopted("adopted-0123456789abcdef.jsonl"));
    for name in [
        "adopted-0123456789ABCDEF.jsonl",
        "adopted-0123456789abcde.jsonl",
        "adopted-0123456789abcdef0.jsonl",
        "adopted-0123456789abcdeg.jsonl",
        "adopted-0123456789abcdef (Konflikt).jsonl",
        "2026-11.jsonl",
        "adopted-0123456789abcdef.json",
    ] {
        assert!(!is_adopted(name), "{name}");
    }
    let path = adopted_path("p/", b"x\n");
    assert!(path.starts_with("p/adopted-") && is_adopted(&path["p/".len()..]));
}

#[test]
fn the_missing_lines_of_an_own_copy_are_taken_over_word_for_word() {
    let setup = Setup::new("adopt-missing");
    let (old, copy, rest) = bring_back(&setup);
    let store = setup.open();
    let renewed = store.device().expect("device");
    assert_ne!(renewed, old);
    let pass = store.take_opening_pass().expect("opening pass");
    assert_eq!(pass.adopted, std::slice::from_ref(&copy));
    assert_eq!(pass.adopt_error, None);
    assert!(!setup.files.exists(&copy));
    let taken = adopted(&setup, old);
    assert_eq!(taken.len(), 1);
    // Unchanged: the two lines only the copy held, with their numbers and times.
    assert_eq!(setup.files.content(&taken[0]), rest);
    assert_eq!(
        taken[0],
        adopted_path(&format!("{LOG_FOLDER}{old}/"), rest.as_bytes())
    );
    // The local state is the one the logs give, without the copy.
    let own = rows(&store.state.lock().expect("state"));
    assert_eq!(own, setup.fresh_rows());
    // A second pass has nothing to do.
    let creates = setup.creates();
    let removes = setup.files.with(|fake| fake.removes);
    let pass = store.refresh().expect("refresh");
    assert!(pass.adopted.is_empty() && pass.adopt_error.is_none());
    assert_eq!(setup.creates(), creates);
    assert_eq!(setup.files.with(|fake| fake.removes), removes);
    assert_eq!(adopted(&setup, old), taken);
}

#[test]
fn a_copy_whose_lines_are_all_there_goes_without_a_new_file() {
    let setup = Setup::new("adopt-held");
    let store = setup.open();
    store.write(put(annotation(1), "Eins")).expect("put");
    store.write(note(annotation(1), "Zwei")).expect("note");
    let path = setup.own_log();
    let content = setup.files.content(&path);
    let first = content.lines().next().expect("first line");
    // An older version of the own log as a copy, also with a piece of a line at its end.
    let copy = path.replace(".jsonl", " (Konflikt).jsonl");
    setup
        .files
        .put(&copy, format!("{first}\n{}", &first[..20]).as_bytes());
    let creates = setup.creates();
    // Reading waits at the piece, which may still be in transfer, and so does taking over.
    let pass = store.refresh().expect("refresh");
    assert!(!pass.waiting.is_empty() && pass.adopted.is_empty());
    assert!(setup.files.exists(&copy));
    // After 24 hours the piece is in quarantine and the pass whole.
    setup.clock.set(NOV + DAY + 1000);
    let pass = store.refresh().expect("refresh");
    assert_eq!(pass.adopted, std::slice::from_ref(&copy));
    assert!(!setup.files.exists(&copy));
    assert_eq!(setup.creates(), creates);
    assert!(adopted(&setup, setup.identity.id()).is_empty());
    assert_eq!(store.device().expect("device"), setup.identity.id());
}

#[test]
fn a_failed_deletion_is_done_in_the_next_pass_without_a_new_file() {
    let setup = Setup::new("adopt-remove-fails");
    let (old, copy, rest) = bring_back(&setup);
    setup.files.with(|fake| {
        fake.remove_errors
            .insert(copy.clone(), FileError::Io("refused".into()))
    });
    let store = setup.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.adopted.is_empty());
    assert!(matches!(
        pass.adopt_error,
        Some(StoreError::File(FileError::Io(_)))
    ));
    assert!(setup.files.exists(&copy));
    let taken = adopted(&setup, old);
    assert_eq!(taken.len(), 1);
    // The lines are safe before the copy goes: a break here loses none.
    assert_eq!(setup.files.content(&taken[0]), rest);
    setup.files.with(|fake| fake.remove_errors.clear());
    let creates = setup.creates();
    let pass = store.refresh().expect("refresh");
    assert_eq!(pass.adopted, std::slice::from_ref(&copy));
    assert_eq!(pass.adopt_error, None);
    assert!(!setup.files.exists(&copy));
    assert_eq!(setup.creates(), creates);
    assert_eq!(adopted(&setup, old), taken);
}

#[test]
fn a_cut_off_file_of_taken_over_lines_counts_with_its_whole_lines() {
    let setup = Setup::new("adopt-cut");
    let (old, copy, rest) = bring_back(&setup);
    let path = adopted_path(&format!("{LOG_FOLDER}{old}/"), rest.as_bytes());
    let (second, third) = rest.split_once('\n').expect("two lines");
    // A break while writing left the first line and a piece of the second.
    setup
        .files
        .put(&path, format!("{second}\n{}", &third[..10]).as_bytes());
    let store = setup.open();
    // Reading waits 24 hours at the piece, which may still be in transfer.
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(!pass.waiting.is_empty() && pass.adopted.is_empty());
    setup.clock.set(NOV + DAY + 1000);
    let pass = store.refresh().expect("refresh");
    assert_eq!(pass.adopted, std::slice::from_ref(&copy));
    assert!(!setup.files.exists(&copy));
    let taken = adopted(&setup, old);
    assert_eq!(taken.len(), 2);
    // The rest went into a file of its own name.
    let new = taken.iter().find(|p| **p != path).expect("new file");
    assert_eq!(setup.files.content(new), third);
    assert_eq!(
        rows(&store.state.lock().expect("state")),
        setup.fresh_rows()
    );
}

#[test]
fn a_file_of_taken_over_lines_cut_in_its_first_line_gets_its_rest() {
    let setup = Setup::new("adopt-cut-first");
    let (old, copy, rest) = bring_back(&setup);
    let path = adopted_path(&format!("{LOG_FOLDER}{old}/"), rest.as_bytes());
    // A break while writing left only a piece of the first line.
    setup.files.put(&path, &rest.as_bytes()[..10]);
    let store = setup.open();
    setup.clock.set(NOV + DAY + 1000);
    let pass = store.refresh().expect("refresh");
    assert_eq!(pass.adopted, std::slice::from_ref(&copy), "{pass:?}");
    assert_eq!(pass.adopt_error, None);
    assert!(!setup.files.exists(&copy));
    // The same file, now whole; no second one.
    assert_eq!(adopted(&setup, old), std::slice::from_ref(&path));
    assert_eq!(setup.files.content(&path), rest);
    assert_eq!(
        rows(&store.state.lock().expect("state")),
        setup.fresh_rows()
    );
}

#[test]
fn a_file_of_taken_over_lines_with_other_lines_is_an_error() {
    let setup = Setup::new("adopt-other");
    let (old, copy, rest) = bring_back(&setup);
    let path = adopted_path(&format!("{LOG_FOLDER}{old}/"), rest.as_bytes());
    setup.files.put(&path, b"x");
    let store = setup.open();
    setup.clock.set(NOV + DAY + 1000);
    let pass = store.refresh().expect("refresh");
    assert!(pass.adopted.is_empty());
    assert!(matches!(
        pass.adopt_error,
        Some(StoreError::File(FileError::Io(_)))
    ));
    assert!(setup.files.exists(&copy));
}

#[test]
fn lines_with_a_wrong_checksum_go_with_the_copy() {
    let setup = Setup::new("adopt-checksum");
    let (old, copy, rest) = bring_back(&setup);
    let broken = rest.lines().next().expect("line").replace("Zwei", "Zwoo");
    setup.files.add(&copy, format!("{broken}\n").as_bytes());
    let store = setup.open();
    setup.clock.set(NOV + DAY + 1000);
    let pass = store.refresh().expect("refresh");
    assert_eq!(pass.adopted, [copy]);
    let taken = adopted(&setup, old);
    assert_eq!(taken.len(), 1);
    assert_eq!(setup.files.content(&taken[0]), rest);
}

#[test]
fn an_evicted_folder_is_only_asked_for() {
    let setup = Setup::new("adopt-evicted");
    let (old, copy, _) = bring_back(&setup);
    let store = setup.open();
    // Put the copy back, the month file evicted: the folder waits.
    let content = setup.files.content(&adopted(&setup, old)[0]);
    let month = log_path(old, &month_of(NOV));
    setup.files.put(&copy, content.as_bytes());
    setup.files.set_state(&month, FileState::NotDownloaded);
    let creates = setup.creates();
    let ids = store.own_ids().expect("ids");
    assert_eq!(ids, [store.device().expect("device"), old]);
    let (removed, error) = store.adopt_copies(&ids);
    assert!(removed.is_empty() && error.is_none());
    assert!(setup.files.exists(&copy));
    assert_eq!(setup.creates(), creates);
    assert!(setup.files.with(|fake| fake.downloads.contains(&month)));
    // So does an evicted copy.
    setup.files.set_state(&month, FileState::Local);
    setup.files.set_state(&copy, FileState::NotDownloaded);
    let (removed, error) = store.adopt_copies(&ids);
    assert!(removed.is_empty() && error.is_none());
    assert!(setup.files.exists(&copy));
    assert!(setup.files.with(|fake| fake.downloads.contains(&copy)));
}

#[test]
fn copies_of_other_devices_and_a_read_only_library_stay() {
    let setup = Setup::new("adopt-foreign");
    let mut other = Writer::new(9);
    other.write(&*setup.files, put(annotation(2), "fremd"), NOV - DAY);
    let foreign = log_path(other.device, &month_of(NOV - DAY));
    let foreign_copy = foreign.replace(".jsonl", " (Konflikt).jsonl");
    setup
        .files
        .put(&foreign_copy, setup.files.content(&foreign).as_bytes());
    let store = setup.open();
    assert!(setup.files.exists(&foreign_copy));
    drop(store);

    // A library in a newer format version is only read.
    let (_, copy, _) = bring_back(&setup);
    let id = crate::read_library_id(&*setup.files)
        .expect("id")
        .expect("some");
    setup.files.put(
        crate::LIBRARY_FILE,
        format!("{{\"v\":99,\"id\":\"{id}\"}}\n").as_bytes(),
    );
    let removes = setup.files.with(|fake| fake.removes);
    let store = setup.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.adopted.is_empty());
    assert!(setup.files.exists(&copy) && setup.files.exists(&foreign_copy));
    assert_eq!(setup.files.with(|fake| fake.removes), removes);
}

#[test]
fn the_state_of_an_earlier_id_goes_once_the_own_one_is_there() {
    let setup = Setup::new("adopt-state");
    let (old, _, _) = bring_back(&setup);
    let old_state = state_path(old);
    setup.files.put(&old_state, b"alter Stand");
    setup.files.set_state(&old_state, FileState::NotDownloaded);
    // The own compacted state cannot be written: the old one stays. The first write that
    // fails is the entry of the new id, which the next pass writes again.
    setup.files.with(|fake| {
        fake.replace_faults
            .extend([FileError::Io("voll".into()), FileError::Io("voll".into())]);
    });
    let store = setup.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.snapshot_error.is_some());
    let own = state_path(store.device().expect("device"));
    assert!(!setup.files.exists(&own));
    assert!(setup.files.exists(&old_state));
    // Written in the next pass, then the old one goes, evicted as it is.
    store.write(note(annotation(1), "Vier")).expect("note");
    let pass = store.refresh().expect("refresh");
    assert!(pass.snapshot_written, "{pass:?}");
    assert_eq!(pass.adopt_error, None);
    assert!(setup.files.exists(&own));
    assert!(!setup.files.exists(&old_state));
}

/// Writes the entry of `id` naming `replaces` as its predecessor.
fn entry(setup: &Setup, id: DeviceId, replaces: DeviceId) {
    setup.files.put(
        &device_entry_path(id),
        format!(
            "{{\"v\":1,\"platform\":\"macos\",\"format\":1,\"active\":\"2026-11-20\",\"replaces\":\"{replaces}\"}}\n"
        )
        .as_bytes(),
    );
}

#[test]
fn an_entry_of_the_library_does_not_widen_the_own_ids() {
    let setup = Setup::new("adopt-foreign-entry");
    let store = setup.open();
    let current = store.device().expect("device");
    // Another device with a log, a conflict copy that holds a line more and a compacted
    // state; the entry of this device names it as its predecessor (#254).
    let mut other = Writer::new(9);
    other.write(&*setup.files, put(annotation(2), "fremd"), NOV - DAY);
    let foreign = log_path(other.device, &month_of(NOV - DAY));
    let first = setup.files.content(&foreign);
    other.write(
        &*setup.files,
        note(annotation(2), "fremd zwei"),
        NOV - DAY + 1000,
    );
    let foreign_copy = foreign.replace(".jsonl", " (Konflikt).jsonl");
    setup
        .files
        .put(&foreign_copy, setup.files.content(&foreign).as_bytes());
    setup.files.put(&foreign, first.as_bytes());
    let foreign_state = state_path(other.device);
    setup.files.put(&foreign_state, b"fremder Stand");
    entry(&setup, current, other.device);
    // A change, then the app opens the library again: the store takes the predecessor of
    // the entry over for the entry itself (`replaces` stays for the sync check), but not
    // as an own id, and the whole pass at opening, which writes the own compacted state,
    // leaves the other folder alone.
    store.write(note(annotation(1), "Eins")).expect("note");
    drop(store);
    let (creates, removes) = (setup.creates(), setup.files.with(|fake| fake.removes));
    let store = setup.open();
    assert_eq!(store.device().expect("device"), current);
    let written = DeviceEntry::parse(setup.files.content(&device_entry_path(current)).as_bytes());
    assert_eq!(written.and_then(|entry| entry.replaces), Some(other.device));
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.snapshot_written, "{pass:?}");
    assert!(
        pass.adopted.is_empty() && pass.adopt_error.is_none(),
        "{pass:?}"
    );
    assert!(adopted(&setup, other.device).is_empty());
    assert!(setup.files.exists(&foreign_copy) && setup.files.exists(&foreign_state));
    assert_eq!(setup.files.with(|fake| fake.removes), removes);
    assert_eq!(setup.creates(), creates);
    assert_eq!(store.own_ids().expect("ids"), [current]);
}

#[test]
fn the_ids_of_a_change_count_after_a_restart() {
    let setup = Setup::new("adopt-restart");
    let (old, copy, _) = bring_back(&setup);
    let content = setup.files.content(&copy);
    // Opening takes a new id and takes the copy over.
    let store = setup.open();
    let current = store.device().expect("device");
    assert_ne!(current, old);
    assert!(!setup.files.exists(&copy));
    drop(store);
    // The copy comes again, and the entry of the current id no longer names the old one.
    setup.files.put(&copy, content.as_bytes());
    setup.files.put(
        &device_entry_path(current),
        b"{\"v\":1,\"platform\":\"macos\",\"format\":1,\"active\":\"2026-11-20\"}\n",
    );
    // A restart of the app reads the ids from device.json.
    let restarted = setup.restart();
    assert_eq!(restarted.own_ids().expect("ids"), [current, old]);
    let pass = restarted.take_opening_pass().expect("opening pass");
    assert_eq!(pass.adopted, std::slice::from_ref(&copy), "{pass:?}");
    assert!(!setup.files.exists(&copy));
}

/// An id another store of this device has renewed already counts as own before this store
/// switches to it (#254).
#[test]
fn an_id_renewed_by_another_store_counts_as_own() {
    let setup = Setup::new("adopt-renewed-elsewhere");
    let store = setup.open();
    let old = store.device().expect("device");
    let new = setup.identity.renew(old).expect("renew");
    assert_eq!(store.device().expect("device"), old);
    assert_eq!(store.own_ids().expect("ids"), [old, new]);
}

#[test]
fn at_most_sixteen_ids_count_as_own() {
    let setup = Setup::new("adopt-ids-limit");
    let first = setup.identity.id();
    for _ in 0..20 {
        setup.identity.renew(setup.identity.id()).expect("renew");
    }
    let store = setup.open();
    let writes_under = store.device().expect("device");
    // Other stores renew until device.json no longer names the id of this one, so it
    // comes on top of the ids of device.json.
    for _ in 0..16 {
        setup.identity.renew(setup.identity.id()).expect("renew");
    }
    assert!(!setup.identity.ids().contains(&writes_under));
    let ids = store.own_ids().expect("ids");
    assert_eq!(ids.len(), MAX_IDS);
    assert_eq!(ids[..2], [writes_under, setup.identity.id()]);
    assert!(!ids.contains(&first));
}

#[test]
fn the_state_of_an_earlier_id_stays_while_the_own_one_is_evicted() {
    let setup = Setup::new("adopt-state-evicted");
    let (old, _, _) = bring_back(&setup);
    let store = setup.open();
    let current = store.device().expect("device");
    let own = state_path(current);
    let old_state = state_path(old);
    setup.files.put(&own, b"eigener Stand");
    setup.files.put(&old_state, b"alter Stand");
    setup.files.set_state(&own, FileState::NotDownloaded);
    let ids = store.own_ids().expect("ids");
    store.remove_old_states(&ids).expect("remove");
    assert!(setup.files.exists(&old_state));
    // Once it is local, the old one goes.
    setup.files.set_state(&own, FileState::Local);
    store.remove_old_states(&ids).expect("remove");
    assert!(!setup.files.exists(&old_state));
}
