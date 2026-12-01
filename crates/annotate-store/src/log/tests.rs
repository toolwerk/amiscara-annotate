use std::fs;

use super::*;
use crate::device::DEVICE_FILE;
use crate::testing::{FakeFiles, Folder, ManualClock};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
/// 2026-12-23T04:26:40Z
const DEC: u64 = 1_798_000_000_000;
const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;

struct Setup {
    // Kept for the data folder of the identity, removed at the end.
    _folder: Folder,
    data: std::path::PathBuf,
    files: Arc<FakeFiles>,
    identity: Arc<DeviceIdentity>,
    clock: Arc<ManualClock>,
}

impl Setup {
    fn new(name: &str) -> Self {
        let folder = Folder::new(name);
        let data = folder.path().to_owned();
        let identity = Arc::new(DeviceIdentity::open(&data).expect("identity"));
        Self {
            _folder: folder,
            data,
            files: Arc::new(FakeFiles::default()),
            identity,
            clock: Arc::new(ManualClock::new(NOV)),
        }
    }

    fn try_open(&self) -> Result<LogStore, StoreError> {
        LogStore::open(
            Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
            Arc::clone(&self.identity),
            Arc::clone(&self.clock) as Arc<dyn WallClock>,
        )
    }

    fn open(&self) -> LogStore {
        self.try_open().expect("open")
    }

    fn device(&self) -> DeviceId {
        self.identity.id()
    }

    fn log(&self, month: &str) -> String {
        log_path(self.device(), month)
    }
}

fn change() -> Change {
    let mut data = Map::new();
    data.insert("name".into(), Value::from("iPad"));
    Change {
        op: Op::Patch,
        t: ObjectType::Device,
        id: "urn:uuid:01937b00-0000-7000-8000-00000000000a"
            .parse()
            .expect("id"),
        doc: None,
        base: None,
        data: Some(data),
    }
}

/// The line the store writes for `change()` with this `seq` and time.
fn line_text(seq: u64, millis: u64, counter: u32, device: DeviceId) -> String {
    let change = change();
    LogLine {
        v: FORMAT_VERSION,
        seq,
        op: change.op,
        t: change.t,
        id: change.id,
        doc: change.doc,
        hlc: Hlc {
            millis,
            counter,
            device,
        },
        base: change.base,
        data: change.data,
        extra: Map::new(),
    }
    .encode()
}

/// `seq` of the valid lines of a file, in file order.
fn seqs(files: &FakeFiles, path: &str) -> Vec<u64> {
    files
        .content(path)
        .lines()
        .filter_map(|text| LogLine::decode(text).ok())
        .map(|line| line.seq)
        .collect()
}

fn other_device() -> DeviceId {
    "01937b00-0000-7000-8000-0000000000ff"
        .parse()
        .expect("device")
}

/// The entry the store writes on the day of `ms`, with `replaces` if given.
fn entry_text(ms: u64, replaces: Option<DeviceId>) -> String {
    let replaces = replaces.map_or_else(String::new, |old| format!(",\"replaces\":\"{old}\""));
    format!(
        "{{\"v\":1,\"platform\":\"{}\",\"format\":1,\"active\":\"{}\"{replaces}}}\n",
        std::env::consts::OS,
        crate::clock::date_of(ms)
    )
}

fn replaces(setup: &Setup) -> usize {
    setup.files.with(|fake| fake.replaces)
}

#[test]
fn the_device_entry_is_written_once_a_day() {
    let setup = Setup::new("entry");
    let store = setup.open();
    let path = device_entry_path(setup.device());
    assert_eq!(setup.files.content(&path), entry_text(NOV, None));
    assert_eq!(replaces(&setup), 1);
    // The same day: neither opening again nor touching writes.
    setup.clock.set(NOV + HOUR);
    store.touch().expect("touch");
    drop(store);
    let store = setup.open();
    store.touch().expect("touch");
    assert_eq!(replaces(&setup), 1);
    // The next day in UTC: touching writes the new day once.
    setup.clock.set(NOV + DAY);
    store.touch().expect("touch");
    store.touch().expect("touch");
    assert_eq!(setup.files.content(&path), entry_text(NOV + DAY, None));
    assert_eq!(replaces(&setup), 2);
    // Opening three days later writes as well, never by appending.
    setup.clock.set(NOV + 3 * DAY);
    setup.open();
    assert_eq!(setup.files.content(&path), entry_text(NOV + 3 * DAY, None));
    assert_eq!(replaces(&setup), 3);
    assert_eq!(setup.files.with(|fake| fake.appends), 0);
}

#[test]
fn a_half_evicted_or_other_entry_is_written_again() {
    let setup = Setup::new("entry-broken");
    setup.open();
    let path = device_entry_path(setup.device());
    let cases: [(&str, &[u8]); 5] = [
        ("half", b"{\"v\":1,\"platfo"),
        ("empty", b""),
        ("other platform", b"{\"v\":1,\"platform\":\"beos\",\"format\":1,\"active\":\"2026-11-20\"}\n"),
        ("no date", b"{\"v\":1,\"platform\":\"macos\",\"format\":1,\"active\":\"gestern\"}\n"),
        ("wrong replaces", b"{\"v\":1,\"platform\":\"macos\",\"format\":1,\"active\":\"2026-11-20\",\"replaces\":7}\n"),
    ];
    for (name, content) in cases {
        setup.files.put(&path, content);
        setup.open();
        assert_eq!(setup.files.content(&path), entry_text(NOV, None), "{name}");
    }
    // An evicted entry without a known predecessor is fetched first: it may name one.
    setup.files.set_state(&path, FileState::NotDownloaded);
    let before = replaces(&setup);
    let store = setup.open();
    assert_eq!(replaces(&setup), before);
    assert_eq!(
        setup.files.with(|fake| fake.downloads.clone()),
        std::slice::from_ref(&path)
    );
    setup.files.set_state(&path, FileState::Local);
    store.touch().expect("touch");
    assert_eq!(setup.files.content(&path), entry_text(NOV, None));
}

#[test]
fn an_evicted_entry_keeps_its_predecessor_over_a_restart() {
    let setup = Setup::new("entry-evicted-replaces");
    let old = setup.device();
    let lines = [line_text(1, NOV, 0, old), line_text(3, NOV, 1, old)];
    let content: String = lines.iter().map(|line| format!("{line}\n")).collect();
    setup.files.put(&setup.log("2026-11"), content.as_bytes());
    drop(setup.open());
    let entry = device_entry_path(setup.device());
    assert_eq!(setup.files.content(&entry), entry_text(NOV, Some(old)));
    // The service evicts the entry; the next start a day later must not lose `replaces`.
    setup.files.set_state(&entry, FileState::NotDownloaded);
    setup.clock.set(NOV + DAY);
    let store = setup.open();
    assert_eq!(store.touch(), Err(StoreError::NotDownloaded(entry.clone())));
    setup.files.set_state(&entry, FileState::Local);
    store.touch().expect("touch");
    assert_eq!(
        setup.files.content(&entry),
        entry_text(NOV + DAY, Some(old))
    );
    // With the predecessor in memory, an evicted entry is written over at once.
    setup.files.set_state(&entry, FileState::NotDownloaded);
    setup.clock.set(NOV + 2 * DAY);
    store.touch().expect("touch");
    assert_eq!(
        setup.files.content(&entry),
        entry_text(NOV + 2 * DAY, Some(old))
    );
}

#[test]
fn a_failed_entry_does_not_stop_opening_and_is_tried_again() {
    let setup = Setup::new("entry-fails");
    let io = FileError::Io("disk full".into());
    setup
        .files
        .with(|fake| fake.replace_faults.push_back(io.clone()));
    let store = setup.open();
    let path = device_entry_path(setup.device());
    assert!(!setup.files.exists(&path));
    // Writing works without it; the next touch writes it, even on the same day.
    store.append(change()).expect("append");
    setup
        .files
        .with(|fake| fake.replace_faults.push_back(io.clone()));
    assert_eq!(store.touch(), Err(StoreError::File(io)));
    assert!(!setup.files.exists(&path));
    store.touch().expect("touch");
    assert_eq!(setup.files.content(&path), entry_text(NOV, None));
    let count = replaces(&setup);
    store.touch().expect("touch");
    assert_eq!(replaces(&setup), count);
}

#[test]
fn a_new_id_names_the_old_one_in_its_entry() {
    let setup = Setup::new("entry-replaces");
    let old = setup.device();
    let path = setup.log("2026-11");
    let lines = [line_text(1, NOV, 0, old), line_text(3, NOV, 1, old)];
    let content: String = lines.iter().map(|line| format!("{line}\n")).collect();
    setup.files.put(&path, content.as_bytes());
    let store = setup.open();
    let new = setup.device();
    assert_ne!(new, old);
    // Only the id it writes under gets an entry at opening.
    assert!(!setup.files.exists(&device_entry_path(old)));
    let entry = device_entry_path(new);
    assert_eq!(setup.files.content(&entry), entry_text(NOV, Some(old)));
    // The predecessor stays over a new day and a new start, which reads it from the file.
    setup.clock.set(NOV + DAY);
    store.touch().expect("touch");
    assert_eq!(
        setup.files.content(&entry),
        entry_text(NOV + DAY, Some(old))
    );
    drop(store);
    setup.clock.set(NOV + 2 * DAY);
    setup.open();
    assert_eq!(
        setup.files.content(&entry),
        entry_text(NOV + 2 * DAY, Some(old))
    );
    let parsed = DeviceEntry::parse(setup.files.content(&entry).as_bytes()).expect("entry");
    assert_eq!(parsed.replaces, Some(old));
    assert_eq!(parsed.active, "2026-11-22");
}

#[test]
fn touching_takes_over_an_id_renewed_by_another_store() {
    let setup = Setup::new("entry-switch");
    let store = setup.open();
    let old = setup.device();
    let new = setup.identity.renew(old).expect("renew");
    store.touch().expect("touch");
    assert_eq!(store.device(), Ok(new));
    assert_eq!(
        setup.files.content(&device_entry_path(new)),
        entry_text(NOV, Some(old))
    );
    let appended = store.append(change()).expect("append");
    assert_eq!(appended.line.seq, 1);
    assert_eq!(appended.line.hlc.device, new);
}

/// The reader takes and refuses the same entries as `schema/v1/device.schema.json`.
#[test]
fn device_entries_match_the_fixtures_of_the_schema() {
    let valid = include_str!("../../../annotate-model/tests/fixtures/devices/valid.jsonl");
    let invalid = include_str!("../../../annotate-model/tests/fixtures/devices/invalid.jsonl");
    for line in valid.lines() {
        assert!(DeviceEntry::parse(line.as_bytes()).is_some(), "{line}");
    }
    for line in invalid.lines() {
        assert_eq!(DeviceEntry::parse(line.as_bytes()), None, "{line}");
    }
}

#[test]
fn device_entries_are_read_leniently() {
    let newer = b"{\"v\":2,\"platform\":\"ios\",\"format\":3,\"active\":\"2026-11-20\",\"name\":\"x\"}\nmehr";
    assert_eq!(
        DeviceEntry::parse(newer),
        Some(DeviceEntry {
            platform: "ios".into(),
            format: 3,
            active: "2026-11-20".into(),
            replaces: None,
        })
    );
    for wrong in [
        &b"[]"[..],
        b"{\"v\":0,\"platform\":\"ios\",\"format\":1,\"active\":\"2026-11-20\"}",
        b"{\"platform\":\"ios\",\"format\":1,\"active\":\"2026-11-20\"}",
        b"{\"v\":1,\"format\":1,\"active\":\"2026-11-20\"}",
        b"{\"v\":1,\"platform\":\"ios\",\"format\":\"1\",\"active\":\"2026-11-20\"}",
        b"{\"v\":1,\"platform\":\"ios\",\"format\":1,\"active\":\"2026-11-31\"}",
        b"{\"v\":1,\"platform\":\"ios\",\"format\":1,\"active\":\"2026-11-20\",\"replaces\":\"x\"}",
        b"{\"v\":1,\"platform\":\"ios\",\"format\":1,\"active\":\"2026-11-20\",\"replaces\":\"01937B00-0000-7000-8000-0000000000FF\"}",
    ] {
        assert_eq!(DeviceEntry::parse(wrong), None, "{}", String::from_utf8_lossy(wrong));
    }
}

#[test]
fn opening_creates_the_library_files_once() {
    let setup = Setup::new("library");
    assert!(setup.open().created_library());
    let library = setup.files.content(crate::LIBRARY_FILE);
    assert!(library.starts_with("{\"v\":1,\"id\":\""), "{library}");
    assert!(setup.files.exists(crate::README_FILE));
    let writes = setup.files.with(|fake| (fake.appends, fake.creates));
    assert!(!setup.open().created_library());
    assert_eq!(
        setup.files.with(|fake| (fake.appends, fake.creates)),
        writes
    );
    assert_eq!(setup.files.content(crate::LIBRARY_FILE), library);
}

impl Setup {
    fn open_with(&self, creation: LibraryCreation) -> LogStore {
        LogStore::open_with(
            Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
            Arc::clone(&self.identity),
            Arc::clone(&self.clock) as Arc<dyn WallClock>,
            creation,
        )
        .expect("open")
    }
}

#[test]
fn a_store_waits_for_library_json_while_devices_have_written() {
    // Another device has written its entry and a log; its `library.json` has not come.
    let other = "01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e";
    for creation in [LibraryCreation::IfUnused, LibraryCreation::Never] {
        let setup = Setup::new("library-wait");
        setup.files.put(
            &format!("Amiscara Annotate/devices/{other}.json"),
            b"{\"v\":1,\"platform\":\"macos\",\"format\":1,\"active\":\"2026-11-20\"}",
        );
        let store = setup.open_with(creation);
        assert!(!store.created_library());
        assert_eq!(store.newer_format(), None);
        store.append(change()).expect("append");
        assert!(!setup.files.exists(crate::LIBRARY_FILE), "{creation:?}");
        assert!(!setup.files.exists(crate::README_FILE), "{creation:?}");
        assert!(setup.files.exists(&setup.log("2026-11")));
        assert!(setup.files.exists(&device_entry_path(setup.device())));
        // Opened again, the own entry and log alone keep it waiting as well.
        let again = setup.open_with(LibraryCreation::IfUnused);
        assert!(!again.created_library());
        assert!(!setup.files.exists(crate::LIBRARY_FILE));
    }
}

#[test]
fn a_store_creates_library_json_in_an_unused_folder() {
    let setup = Setup::new("library-unused");
    setup.files.put(crate::README_FILE, b"alt");
    assert!(setup.open_with(LibraryCreation::IfUnused).created_library());
    assert!(setup.files.exists(crate::LIBRARY_FILE));

    let setup = Setup::new("library-never");
    assert!(!setup.open_with(LibraryCreation::Never).created_library());
    assert!(!setup.files.exists(crate::LIBRARY_FILE));
}

#[test]
fn a_store_on_a_library_of_another_device_has_not_created_it() {
    let setup = Setup::new("library-foreign");
    let foreign = "{\"v\":1,\"id\":\"01937b00-0000-7000-8000-00000000000a\"}\n";
    setup.files.put(crate::LIBRARY_FILE, foreign.as_bytes());
    assert!(!setup.open().created_library());
    assert_eq!(setup.files.content(crate::LIBRARY_FILE), foreign);
}

/// Files written so far: appends, created and replaced files.
fn writes(setup: &Setup) -> (usize, usize, usize) {
    setup
        .files
        .with(|fake| (fake.appends, fake.creates, fake.replaces))
}

#[test]
fn a_library_in_a_newer_format_is_opened_read_only() {
    let setup = Setup::new("newer-format");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    drop(store);
    assert_eq!(setup.open().newer_format(), None);
    // A newer app moved the library on; the own log ends in a half line, the device entry
    // is from yesterday.
    let id = crate::read_library_id(&*setup.files)
        .expect("id")
        .expect("some");
    setup.files.put(
        crate::LIBRARY_FILE,
        format!("{{\"v\":2,\"id\":\"{id}\"}}\n").as_bytes(),
    );
    setup.files.add(&first.path, b"{\"v\":1,\"seq\":2");
    let entry = device_entry_path(setup.device());
    setup
        .files
        .put(&entry, entry_text(NOV - DAY, None).as_bytes());
    let log = setup.files.content(&first.path);
    let before = writes(&setup);

    let store = setup.open();
    assert_eq!(store.newer_format(), Some(2));
    assert_eq!(store.device().expect("device"), setup.device());
    assert_eq!(store.append(change()), Err(StoreError::ReadOnly(2)));
    setup.clock.set(NOV + DAY);
    store.touch().expect("touch");
    assert_eq!(store.verify(setup.device(), Some(99)), Ok(false));
    // A version that is no longer there does not unlock the store.
    store.check_format();
    setup.files.put(
        crate::LIBRARY_FILE,
        format!("{{\"v\":1,\"id\":\"{id}\"}}\n").as_bytes(),
    );
    store.check_format();
    assert_eq!(store.append(change()), Err(StoreError::ReadOnly(2)));
    assert_eq!(writes(&setup), before);
    assert_eq!(setup.files.content(&first.path), log);
    assert_eq!(setup.files.content(&entry), entry_text(NOV - DAY, None));
    assert!(
        StoreError::ReadOnly(2).to_string().contains("read-only"),
        "{}",
        StoreError::ReadOnly(2)
    );
}

#[test]
fn an_open_store_turns_read_only_when_the_format_moves_on() {
    let setup = Setup::new("newer-format-later");
    let store = setup.open();
    store.append(change()).expect("one");
    let id = crate::read_library_id(&*setup.files)
        .expect("id")
        .expect("some");
    // Broken or without a version: nothing changes.
    for content in ["kein json".to_owned(), format!("{{\"id\":\"{id}\"}}\n")] {
        setup.files.put(crate::LIBRARY_FILE, content.as_bytes());
        store.check_format();
        assert_eq!(store.newer_format(), None);
    }
    setup.files.put(
        crate::LIBRARY_FILE,
        format!("{{\"v\":3,\"id\":\"{id}\"}}\n").as_bytes(),
    );
    // Evicted: asked for, and read once it is there.
    setup
        .files
        .set_state(crate::LIBRARY_FILE, FileState::NotDownloaded);
    store.check_format();
    assert_eq!(store.newer_format(), None);
    assert!(
        setup
            .files
            .with(|fake| fake.downloads.contains(&crate::LIBRARY_FILE.to_owned()))
    );
    setup.files.set_state(crate::LIBRARY_FILE, FileState::Local);
    store.check_format();
    assert_eq!(store.newer_format(), Some(3));
    assert_eq!(store.append(change()), Err(StoreError::ReadOnly(3)));
}

#[test]
fn an_evicted_library_json_stops_opening_before_anything_is_written() {
    let setup = Setup::new("newer-format-evicted");
    drop(setup.open());
    setup
        .files
        .set_state(crate::LIBRARY_FILE, FileState::NotDownloaded);
    setup.clock.set(NOV + DAY);
    let before = writes(&setup);
    assert_eq!(
        setup.try_open().err(),
        Some(StoreError::NotDownloaded(crate::LIBRARY_FILE.to_owned()))
    );
    assert_eq!(writes(&setup), before);
}

#[test]
fn the_first_line_has_seq_1_and_lies_in_the_month_file() {
    let setup = Setup::new("first");
    let store = setup.open();
    assert_eq!(store.device(), Ok(setup.device()));
    let appended = store.append(change()).expect("append");
    let path = setup.log("2026-11");
    let text = line_text(1, NOV, 0, setup.device());
    assert_eq!(appended.path, path);
    assert_eq!(appended.line.seq, 1);
    assert_eq!(appended.line.encode(), text);
    assert_eq!(appended.end, text.len() as u64 + 1);
    assert_eq!(setup.files.content(&path), format!("{text}\n"));

    let second = store.append(change()).expect("second");
    assert_eq!(second.line.seq, 2);
    assert_eq!(second.line.hlc.counter, 1);
    assert_eq!(second.end, setup.files.content(&path).len() as u64);
}

#[test]
fn reopening_continues_seq_and_clock_also_with_the_clock_set_back() {
    let setup = Setup::new("reopen");
    let store = setup.open();
    store.append(change()).expect("one");
    let last = store.append(change()).expect("two").line.hlc;
    drop(store);

    // Set back by less than a day; more takes a new id
    // (`own_lines_far_ahead_renew_the_id_on_open`).
    setup.clock.set(NOV - 20 * HOUR);
    let store = setup.open();
    let next = store.append(change()).expect("three");
    assert_eq!(next.line.seq, 3);
    assert!(next.line.hlc > last);
    assert_eq!(next.path, setup.log("2026-11"));
    assert_eq!(seqs(&setup.files, &next.path), [1, 2, 3]);
}

#[test]
fn a_new_month_starts_a_new_file_and_never_goes_back() {
    let setup = Setup::new("month");
    let store = setup.open();
    store.append(change()).expect("november");
    setup.clock.set(DEC);
    let december = store.append(change()).expect("december");
    assert_eq!(december.path, setup.log("2026-12"));
    assert_eq!(december.line.seq, 2);
    assert_eq!(
        december.end,
        setup.files.content(&december.path).len() as u64
    );
    // The wall clock goes back to November: the clock and the file stay in December.
    setup.clock.set(NOV);
    let back = store.append(change()).expect("back");
    assert_eq!(back.path, december.path);
    drop(store);

    // Reopened with the wall clock in December again (more than a day back, the own
    // lines would count as ahead and take a new id).
    setup.clock.set(DEC);
    let store = setup.open();
    assert_eq!(store.append(change()).expect("reopen").line.seq, 4);
    assert_eq!(seqs(&setup.files, &setup.log("2026-11")), [1]);
    assert_eq!(seqs(&setup.files, &setup.log("2026-12")), [2, 3, 4]);
}

#[test]
fn a_half_line_from_a_crash_is_closed_on_open() {
    let setup = Setup::new("half-open");
    let store = setup.open();
    store.append(change()).expect("one");
    let second = store.append(change()).expect("two");
    drop(store);
    // The process died while the second line was written.
    let full = setup.files.content(&second.path);
    setup
        .files
        .put(&second.path, &full.as_bytes()[..full.len() - 20]);

    let store = setup.open();
    let content = setup.files.content(&second.path);
    assert!(content.ends_with('\n'));
    assert_eq!(content.len(), full.len() - 20 + 1);
    let next = store.append(change()).expect("next");
    assert_eq!(next.line.seq, 2);
    assert_eq!(seqs(&setup.files, &second.path), [1, 2]);
    assert_eq!(setup.device(), next.line.hlc.device);
    drop(store);
    assert_eq!(setup.open().append(change()).expect("again").line.seq, 3);
}

#[test]
fn a_newest_file_without_a_valid_line_takes_seq_from_the_one_before() {
    let setup = Setup::new("half-only");
    let store = setup.open();
    store.append(change()).expect("one");
    drop(store);
    // The first line of December broke off.
    let december = setup.log("2026-12");
    let text = line_text(2, DEC, 0, setup.device());
    setup.files.put(&december, &text.as_bytes()[..30]);

    setup.clock.set(NOV + HOUR);
    let store = setup.open();
    let next = store.append(change()).expect("next");
    assert_eq!(next.line.seq, 2);
    // Not back to November, although the clock says so.
    assert_eq!(next.path, december);
    assert_eq!(seqs(&setup.files, &december), [2]);
}

#[test]
fn a_failed_append_that_wrote_nothing_is_forgotten() {
    let setup = Setup::new("fail-nothing");
    let store = setup.open();
    store.append(change()).expect("one");
    setup.files.fail_next(0, FileError::Io("disk full".into()));
    assert_eq!(
        store.append(change()),
        Err(StoreError::File(FileError::Io("disk full".into())))
    );
    assert_eq!(store.append(change()).expect("again").line.seq, 2);
    assert_eq!(seqs(&setup.files, &setup.log("2026-11")), [1, 2]);
}

#[test]
fn a_failed_append_that_wrote_a_piece_gets_a_line_end() {
    let setup = Setup::new("fail-piece");
    let store = setup.open();
    store.append(change()).expect("one");
    setup.files.fail_next(10, FileError::Io("cut".into()));
    assert!(store.append(change()).is_err());
    let next = store.append(change()).expect("again");
    assert_eq!(next.line.seq, 2);
    let path = setup.log("2026-11");
    let content = setup.files.content(&path);
    assert_eq!(content.lines().count(), 3);
    assert_eq!(content.lines().nth(1).map(str::len), Some(10));
    assert_eq!(next.end, content.len() as u64);
    assert_eq!(seqs(&setup.files, &path), [1, 2]);
    drop(store);
    assert_eq!(setup.open().append(change()).expect("reopen").line.seq, 3);
}

#[test]
fn a_failed_append_that_wrote_the_line_without_its_end_counts() {
    let setup = Setup::new("fail-no-end");
    let store = setup.open();
    store.append(change()).expect("one");
    let text = line_text(2, NOV, 1, setup.device());
    setup
        .files
        .fail_next(text.len(), FileError::Io("cut".into()));
    assert!(store.append(change()).is_err());
    assert_eq!(store.append(change()).expect("again").line.seq, 3);
    let path = setup.log("2026-11");
    assert_eq!(seqs(&setup.files, &path), [1, 2, 3]);
    assert!(setup.files.content(&path).contains(&format!("{text}\n")));
}

#[test]
fn a_failed_append_that_wrote_everything_counts_once() {
    let setup = Setup::new("fail-all");
    let store = setup.open();
    store.append(change()).expect("one");
    setup
        .files
        .fail_next(usize::MAX, FileError::Io("fsync".into()));
    assert!(store.append(change()).is_err());
    let next = store.append(change()).expect("again");
    assert_eq!(next.line.seq, 3);
    let path = setup.log("2026-11");
    assert_eq!(seqs(&setup.files, &path), [1, 2, 3]);
    assert_eq!(setup.files.content(&path).lines().count(), 3);
}

#[test]
fn closing_a_piece_can_fail_and_be_retried() {
    let setup = Setup::new("fail-close");
    let store = setup.open();
    store.append(change()).expect("one");
    setup.files.fail_next(10, FileError::Io("cut".into()));
    assert!(store.append(change()).is_err());
    // The line end for the piece fails without landing, then lands with a failed report.
    setup.files.fail_next(0, FileError::Io("again".into()));
    assert!(store.append(change()).is_err());
    setup.files.fail_next(1, FileError::Io("report".into()));
    assert!(store.append(change()).is_err());
    let next = store.append(change()).expect("finally");
    assert_eq!(next.line.seq, 2);
    let path = setup.log("2026-11");
    assert_eq!(setup.files.content(&path).lines().count(), 3);
    assert_eq!(seqs(&setup.files, &path), [1, 2]);
    assert_eq!(next.line.hlc.device, setup.device());
}

#[test]
fn a_failed_first_line_of_a_month_is_settled_in_its_own_file() {
    let setup = Setup::new("fail-month");
    let store = setup.open();
    store.append(change()).expect("november");
    setup.clock.set(DEC);
    setup.files.fail_next(15, FileError::Io("cut".into()));
    assert!(store.append(change()).is_err());
    let next = store.append(change()).expect("december");
    assert_eq!(next.path, setup.log("2026-12"));
    assert_eq!(next.line.seq, 2);
    assert_eq!(setup.files.content(&next.path).lines().count(), 2);
}

/// Opening with the lines `lines` writes for the own id takes a new id and leaves the old
/// log alone.
fn assert_renews_on_open(name: &str, lines: fn(DeviceId) -> Vec<String>) {
    let setup = Setup::new(name);
    let old = setup.device();
    let path = setup.log("2026-11");
    let content: String = lines(old).iter().map(|line| format!("{line}\n")).collect();
    setup.files.put(&path, content.as_bytes());

    let store = setup.open();
    let new = setup.device();
    assert_ne!(new, old, "{name}");
    assert_eq!(store.device(), Ok(new));
    assert!(setup.files.exists(&device_entry_path(new)));
    let appended = store.append(change()).expect("append");
    assert_eq!(appended.path, log_path(new, "2026-11"));
    assert_eq!(appended.line.seq, 1);
    // The lines are an hour ahead of the wall clock: the new id orders after them.
    assert!(appended.line.hlc.millis >= NOV + HOUR, "{name}");
    assert_eq!(setup.files.content(&path), content);
}

#[test]
fn a_gap_on_open_renews_the_id() {
    assert_renews_on_open("gap", |own| {
        vec![
            line_text(1, NOV + HOUR, 0, own),
            line_text(3, NOV + HOUR, 1, own),
        ]
    });
}

#[test]
fn a_doubled_number_on_open_renews_the_id() {
    assert_renews_on_open("double", |own| {
        vec![
            line_text(1, NOV + HOUR, 0, own),
            line_text(1, NOV + HOUR, 1, own),
        ]
    });
}

#[test]
fn a_line_of_another_device_on_open_renews_the_id() {
    assert_renews_on_open("foreign", |own| {
        vec![
            line_text(1, NOV + HOUR, 0, own),
            line_text(2, NOV + HOUR, 1, other_device()),
        ]
    });
}

#[test]
fn a_foreign_log_with_a_half_line_is_not_written_to() {
    let setup = Setup::new("foreign-half");
    let old = setup.device();
    let path = setup.log("2026-11");
    // Another device writes under this id; its last line has not fully arrived yet.
    let content = format!(
        "{}\n{}\n{}",
        line_text(1, NOV, 0, old),
        line_text(2, NOV, 1, other_device()),
        &line_text(3, NOV, 2, old)[..40]
    );
    setup.files.put(&path, content.as_bytes());
    let store = setup.open();
    assert_ne!(setup.device(), old);
    assert_eq!(setup.files.content(&path), content);
    assert_eq!(store.append(change()).expect("append").line.seq, 1);
}

#[test]
fn lines_added_to_the_month_before_renew_the_id_on_a_new_month() {
    let setup = Setup::new("foreign-old-month");
    let store = setup.open();
    let first = store.append(change()).expect("november");
    let old = setup.device();
    // A copy of this device with the same id keeps writing into November.
    let theirs = format!("{}\n", line_text(2, NOV + HOUR, 0, old));
    setup.files.add(&first.path, theirs.as_bytes());
    setup.clock.set(DEC);
    let next = store.append(change()).expect("december");
    let new = setup.device();
    assert_ne!(new, old);
    assert_eq!(next.path, log_path(new, "2026-12"));
    assert_eq!(next.line.seq, 1);
    assert!(!setup.files.exists(&log_path(old, "2026-12")));
}

#[test]
fn an_evicted_month_before_does_not_hold_up_a_new_month() {
    let setup = Setup::new("evicted-old-month");
    let store = setup.open();
    let first = store.append(change()).expect("november");
    setup.files.set_state(&first.path, FileState::NotDownloaded);
    setup.clock.set(DEC);
    let next = store.append(change()).expect("december");
    assert_eq!(next.path, setup.log("2026-12"));
    assert_eq!(next.line.seq, 2);
    assert_eq!(setup.device(), first.line.hlc.device);
    assert!(setup.files.with(|fake| fake.downloads.is_empty()));
}

#[test]
fn foreign_lines_far_ahead_do_not_carry_the_clock_into_the_future() {
    let setup = Setup::new("foreign-future");
    let old = setup.device();
    let path = setup.log("2026-11");
    // Another device under this id with a clock set two days ahead, one line an hour ahead.
    let content = format!(
        "{}\n{}\n",
        line_text(1, NOV + HOUR, 0, old),
        line_text(1, NOV + 2 * DAY, 0, other_device()),
    );
    setup.files.put(&path, content.as_bytes());
    let store = setup.open();
    assert_ne!(setup.device(), old);
    let appended = store.append(change()).expect("append");
    assert_eq!(appended.line.hlc.millis, NOV + HOUR);
    assert_eq!(appended.path, log_path(setup.device(), "2026-11"));
}

#[test]
fn foreign_bytes_before_a_write_renew_the_id() {
    let setup = Setup::new("foreign-append");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    let old = setup.device();
    // A restored copy of this device writes into the same log.
    let theirs = format!("{}\n", line_text(2, NOV + HOUR, 0, old));
    setup.files.add(&first.path, theirs.as_bytes());

    let next = store.append(change()).expect("renewed");
    let new = setup.device();
    assert_ne!(new, old);
    assert_eq!(next.path, log_path(new, "2026-11"));
    assert_eq!(next.line.seq, 1);
    assert_eq!(next.line.hlc.device, new);
    assert!(next.line.hlc > first.line.hlc);
    assert!(setup.files.exists(&device_entry_path(new)));
    assert_eq!(seqs(&setup.files, &first.path), [1, 2]);
    assert_eq!(store.device(), Ok(new));
}

#[test]
fn a_cut_off_or_vanished_own_file_renews_the_id() {
    for cut in [true, false] {
        let setup = Setup::new("foreign-cut");
        let store = setup.open();
        let first = store.append(change()).expect("one");
        let old = setup.device();
        if cut {
            // The sync service brought back an older, shorter version.
            setup.files.put(&first.path, b"");
        } else {
            setup.files.with(|fake| fake.files.remove(&first.path));
        }
        let next = store.append(change()).expect("renewed");
        assert_ne!(setup.device(), old);
        assert_eq!(next.line.seq, 1);
        assert!(next.line.hlc > first.line.hlc);
    }
}

#[test]
fn a_foreign_file_for_the_next_month_renews_the_id() {
    let setup = Setup::new("foreign-month");
    let store = setup.open();
    store.append(change()).expect("november");
    let old = setup.device();
    setup.files.put(&log_path(old, "2026-12"), b"{}\n");
    setup.clock.set(DEC);
    let next = store.append(change()).expect("december");
    assert_ne!(setup.device(), old);
    assert_eq!(next.path, log_path(setup.device(), "2026-12"));
}

#[test]
fn a_foreign_piece_after_a_failed_append_renews_the_id() {
    let setup = Setup::new("foreign-pending");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    let old = setup.device();
    setup.files.fail_next(0, FileError::Io("cut".into()));
    assert!(store.append(change()).is_err());
    setup.files.add(&first.path, b"fremd\n");
    let next = store.append(change()).expect("renewed");
    assert_ne!(setup.device(), old);
    assert_eq!(next.line.seq, 1);
}

#[test]
fn an_evicted_own_file_is_asked_for() {
    let setup = Setup::new("evicted");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    drop(store);

    setup.files.set_state(&first.path, FileState::NotDownloaded);
    assert_eq!(
        setup.try_open().err(),
        Some(StoreError::NotDownloaded(first.path.clone()))
    );
    assert_eq!(
        setup.files.with(|fake| fake.downloads.clone()),
        std::slice::from_ref(&first.path)
    );

    setup.files.set_state(&first.path, FileState::Local);
    let store = setup.open();
    setup.files.set_state(&first.path, FileState::NotDownloaded);
    assert_eq!(
        store.append(change()),
        Err(StoreError::NotDownloaded(first.path.clone()))
    );
    setup.files.set_state(&first.path, FileState::Local);
    assert_eq!(store.append(change()).expect("local").line.seq, 2);
    assert_eq!(setup.device(), first.line.hlc.device);
}

#[test]
fn a_read_error_on_open_is_passed_on() {
    let setup = Setup::new("read-error");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    drop(store);
    setup.files.with(|fake| {
        fake.read_errors
            .insert(first.path.clone(), FileError::Io("kaputt".into()))
    });
    assert_eq!(
        setup.try_open().err(),
        Some(StoreError::File(FileError::Io("kaputt".into())))
    );
}

#[test]
fn an_invalid_change_writes_nothing() {
    let setup = Setup::new("invalid");
    let store = setup.open();
    let appends = setup.files.with(|fake| fake.appends);
    let mut deleted = change();
    deleted.op = Op::Del;
    assert!(matches!(
        store.append(deleted),
        Err(StoreError::Line(LineError::Invalid(_)))
    ));
    let mut long = change();
    let mut data = Map::new();
    data.insert("name".into(), Value::from("x".repeat(MAX_LINE_BYTES)));
    long.data = Some(data);
    assert!(matches!(
        store.append(long),
        Err(StoreError::Line(LineError::TooLong(_)))
    ));
    assert_eq!(setup.files.with(|fake| fake.appends), appends);
    assert_eq!(store.append(change()).expect("valid").line.seq, 1);
}

#[test]
fn other_names_in_the_own_folder_are_left_alone() {
    let setup = Setup::new("names");
    let store = setup.open();
    store.append(change()).expect("one");
    drop(store);
    let folder = format!("{LOG_FOLDER}{}/", setup.device());
    for name in [
        "2026-12 (Konflikt).jsonl",
        "2026-13.jsonl",
        "+026-12.jsonl",
        "2026-12.txt",
        "notiz",
    ] {
        setup.files.put(&format!("{folder}{name}"), b"fremd");
    }
    let store = setup.open();
    let next = store.append(change()).expect("two");
    assert_eq!(next.line.seq, 2);
    assert_eq!(next.path, setup.log("2026-11"));
}

#[test]
fn a_renewed_id_is_taken_over_by_the_store_of_another_library() {
    let setup = Setup::new("two-libraries");
    let first = setup.open();
    let other_files = Arc::new(FakeFiles::default());
    let second = LogStore::open(
        Arc::clone(&other_files) as Arc<dyn LibraryFiles>,
        Arc::clone(&setup.identity),
        Arc::clone(&setup.clock) as Arc<dyn WallClock>,
    )
    .expect("second library");
    let old = setup.device();
    second.append(change()).expect("second library line");

    let line = first.append(change()).expect("one");
    setup.files.add(
        &line.path,
        format!("{}\n", line_text(2, NOV, 9, old)).as_bytes(),
    );
    first.append(change()).expect("renews");
    let new = setup.device();
    assert_ne!(new, old);

    let taken = second.append(change()).expect("takes over");
    assert_eq!(taken.line.hlc.device, new);
    assert_eq!(taken.line.seq, 1);
    assert_eq!(taken.path, log_path(new, "2026-11"));
    assert!(other_files.exists(&device_entry_path(new)));
    assert_eq!(seqs(&other_files, &log_path(old, "2026-11")), [1]);
}

#[test]
fn a_restored_backup_writes_under_a_new_id_and_leaves_the_old_logs() {
    let setup = Setup::new("restored");
    let store = setup.open();
    store.append(change()).expect("one");
    store.append(change()).expect("two");
    drop(store);
    let old = setup.device();
    let old_log = setup.log("2026-11");
    let before = setup.files.content(&old_log);

    // The backup holds the data folder without device.json.
    fs::remove_file(setup.data.join(DEVICE_FILE)).expect("not in the backup");
    let identity = Arc::new(DeviceIdentity::open(&setup.data).expect("restored"));
    assert_ne!(identity.id(), old);
    let store = LogStore::open(
        Arc::clone(&setup.files) as Arc<dyn LibraryFiles>,
        Arc::clone(&identity),
        Arc::clone(&setup.clock) as Arc<dyn WallClock>,
    )
    .expect("open");
    let next = store.append(change()).expect("append");
    assert_eq!(next.path, log_path(identity.id(), "2026-11"));
    assert_eq!(next.line.seq, 1);
    assert_eq!(setup.files.content(&old_log), before);
    assert_eq!(setup.files.paths(LOG_FOLDER), {
        let mut paths = vec![old_log, next.path];
        paths.sort();
        paths
    });
}

#[test]
fn month_keys() {
    assert_eq!(month_key("2026-11.jsonl"), Some((2026, 11)));
    assert_eq!(month_key("12026-01.jsonl"), Some((12026, 1)));
    for name in [
        "2026-00.jsonl",
        "2026-13.jsonl",
        "2026-1.jsonl",
        "226-11.jsonl",
        "2026-11.json",
        "2026_11.jsonl",
        "+026-11.jsonl",
        "02026-11.jsonl",
        "2026-011.jsonl",
    ] {
        assert_eq!(month_key(name), None, "{name}");
    }
}

#[test]
fn log_files_and_conflict_copies() {
    let device = "01937b00-0000-7000-8000-00000000000a";
    let id: DeviceId = device.parse().expect("device");
    assert_eq!(
        log_file(&format!("{LOG_FOLDER}{device}/2026-11.jsonl")),
        Some((id, LogKind::Month))
    );
    for name in [
        "2026-11 (Konflikt).jsonl",
        "2026-11.sync-conflict-20261120-140705-ABCDEFG.jsonl",
        "2026-1.jsonl",
        "kopie.jsonl",
    ] {
        let path = format!("{LOG_FOLDER}{device}/{name}");
        assert_eq!(log_file(&path), Some((id, LogKind::Copy)), "{name}");
    }
    for path in [
        format!("{LOG_FOLDER}{device}/.2026-11.jsonl"),
        format!("{LOG_FOLDER}{device}/.jsonl"),
        format!("{LOG_FOLDER}{device}/2026-11.jsonl.tmp"),
        format!("{LOG_FOLDER}{device}/sub/2026-11.jsonl"),
        format!("{LOG_FOLDER}{}/2026-11.jsonl", device.to_uppercase()),
        format!("{LOG_FOLDER}urn:uuid:{device}/2026-11.jsonl"),
        format!("{LOG_FOLDER}2026-11.jsonl"),
        format!("{DEVICES_FOLDER}{device}.json"),
    ] {
        assert_eq!(log_file(&path), None, "{path}");
    }
}

#[test]
fn own_lines_far_ahead_renew_the_id_on_open() {
    let setup = Setup::new("own-future");
    let store = setup.open();
    // Written while the wall clock stood two days ahead.
    setup.clock.set(NOV + 2 * DAY);
    let ahead = store.append(change()).expect("ahead");
    drop(store);
    let old = setup.device();

    // A day ahead is still the own clock, more is not.
    setup.clock.set(NOV + DAY);
    drop(setup.open());
    assert_eq!(setup.device(), old);
    setup.clock.set(NOV + DAY - 1);
    let store = setup.open();
    let new = setup.device();
    assert_ne!(new, old);
    assert!(setup.files.exists(&device_entry_path(new)));
    let next = store.append(change()).expect("append");
    assert_eq!(next.line.seq, 1);
    assert_eq!(next.line.hlc.millis, NOV + DAY - 1);
    assert!(next.line.hlc < ahead.line.hlc);
    assert_eq!(next.path, log_path(new, "2026-11"));
}

#[test]
fn observe_takes_over_foreign_times_that_are_not_far_ahead() {
    let setup = Setup::new("observe");
    let store = setup.open();
    let foreign = |millis| Hlc {
        millis,
        counter: 4,
        device: other_device(),
    };
    store.observe(&foreign(NOV + HOUR)).expect("observe");
    let line = store.append(change()).expect("append").line;
    // The clock takes over the time with the next counter, the line gets the one after.
    assert_eq!((line.hlc.millis, line.hlc.counter), (NOV + HOUR, 6));

    // More than a day ahead, or the own device: no effect.
    store.observe(&foreign(NOV + 2 * DAY)).expect("ahead");
    store
        .observe(&Hlc {
            millis: NOV + 5 * HOUR,
            counter: 0,
            device: setup.device(),
        })
        .expect("own");
    let line = store.append(change()).expect("append").line;
    assert_eq!((line.hlc.millis, line.hlc.counter), (NOV + HOUR, 7));
}

#[test]
fn a_higher_known_number_takes_a_new_id_at_once() {
    let setup = Setup::new("verify-behind");
    let store = setup.open();
    let old = setup.device();
    let kept = store.append(change()).expect("one").line.hlc;
    store.append(change()).expect("two");
    // The service brought back the version with the first line: this store goes on from
    // there after a restart, while the local state knows the second line.
    let first = setup.files.content(&setup.log("2026-11"));
    let first = first.lines().next().expect("first line").to_owned();
    drop(store);
    setup
        .files
        .put(&setup.log("2026-11"), format!("{first}\n").as_bytes());
    let store = setup.open();
    assert_eq!(store.device().expect("device"), old);
    assert!(store.verify(old, Some(2)).expect("verify"));
    let renewed = store.device().expect("device");
    assert_ne!(renewed, old);
    assert_eq!(setup.device(), renewed);
    assert!(setup.files.exists(&device_entry_path(renewed)));
    // Nothing was appended for the check; the next line starts the new log.
    assert_eq!(seqs(&setup.files, &log_path(old, "2026-11")), [1]);
    let next = store.append(change()).expect("next");
    assert_eq!(next.line.seq, 1);
    assert_eq!(next.line.hlc.device, renewed);
    // The time of the lost line is not known here: the clock goes on after the line
    // that is still in the file (`docs/store.md`, "Grenzen").
    assert!(next.line.hlc > kept);
    // The old id is no longer the one this store writes under: a late check does nothing.
    assert!(!store.verify(old, Some(5)).expect("late"));
}

#[test]
fn the_same_a_lower_or_no_known_number_keeps_the_id() {
    let setup = Setup::new("verify-same");
    let store = setup.open();
    let device = setup.device();
    assert!(!store.verify(device, None).expect("empty"));
    store.append(change()).expect("one");
    store.append(change()).expect("two");
    for known in [None, Some(1), Some(2)] {
        assert!(!store.verify(device, known).expect("verify"), "{known:?}");
    }
    assert_eq!(store.device().expect("device"), device);
    assert_eq!(store.append(change()).expect("three").line.seq, 3);
}

#[test]
fn a_cut_own_file_takes_a_new_id_without_appending() {
    let setup = Setup::new("verify-cut");
    let store = setup.open();
    let old = setup.device();
    store.append(change()).expect("one");
    store.append(change()).expect("two");
    let path = setup.log("2026-11");
    let first = setup.files.content(&path);
    let first = first.lines().next().expect("first line").to_owned();
    setup.files.put(&path, format!("{first}\n").as_bytes());
    // The local state has not read the cut file yet: it knows only the first line.
    assert!(store.verify(old, Some(1)).expect("verify"));
    assert_ne!(store.device().expect("device"), old);
    assert_eq!(setup.files.content(&path), format!("{first}\n"));
}

#[test]
fn a_failed_append_that_landed_counts_in_the_check() {
    let setup = Setup::new("verify-landed");
    let store = setup.open();
    let device = setup.device();
    store.append(change()).expect("one");
    setup
        .files
        .fail_next(usize::MAX, FileError::Io("fsync".into()));
    assert!(store.append(change()).is_err());
    // The local state has read the line that landed; the store has not settled it yet.
    assert!(!store.verify(device, Some(2)).expect("verify"));
    assert_eq!(store.device().expect("device"), device);
    assert_eq!(store.append(change()).expect("next").line.seq, 3);
    assert_eq!(seqs(&setup.files, &setup.log("2026-11")), [1, 2, 3]);
}

#[test]
fn an_evicted_own_file_is_left_out_of_the_check() {
    let setup = Setup::new("verify-evicted");
    let store = setup.open();
    let device = setup.device();
    store.append(change()).expect("one");
    setup
        .files
        .set_state(&setup.log("2026-11"), FileState::NotDownloaded);
    assert_eq!(store.verify(device, Some(1)), Ok(false));
    assert_eq!(store.device().expect("device"), device);
}

#[test]
fn a_failed_append_before_a_cut_file_is_settled_in_the_check() {
    let setup = Setup::new("verify-pending-cut");
    let store = setup.open();
    let old = setup.device();
    store.append(change()).expect("one");
    store.append(change()).expect("two");
    setup.files.fail_next(0, FileError::Io("disk full".into()));
    assert!(store.append(change()).is_err());
    // The service brings back the version with the first line before the next append.
    let path = setup.log("2026-11");
    let first = setup.files.content(&path);
    let first = first.lines().next().expect("first line").to_owned();
    setup.files.put(&path, format!("{first}\n").as_bytes());
    // The local state knows only the second line: the failed try must not hide the cut.
    assert!(store.verify(old, Some(2)).expect("verify"));
    let renewed = store.device().expect("device");
    assert_ne!(renewed, old);
    drop(store);
    // After a restart the store stays with the new id.
    let store = setup.open();
    assert_eq!(store.device().expect("device"), renewed);
    assert_eq!(store.append(change()).expect("next").line.seq, 1);
}

#[test]
fn a_failed_append_with_an_evicted_file_waits_in_the_check() {
    let setup = Setup::new("verify-pending-evicted");
    let store = setup.open();
    let device = setup.device();
    store.append(change()).expect("one");
    setup
        .files
        .fail_next(usize::MAX, FileError::Io("fsync".into()));
    assert!(store.append(change()).is_err());
    let path = setup.log("2026-11");
    setup.files.set_state(&path, FileState::NotDownloaded);
    // The local state has read the line that landed; the try cannot be settled yet and
    // counts with its number.
    assert_eq!(store.verify(device, Some(2)), Ok(false));
    assert_eq!(store.device().expect("device"), device);
    setup.files.set_state(&path, FileState::Local);
    assert_eq!(store.append(change()).expect("next").line.seq, 3);
    assert_eq!(seqs(&setup.files, &path), [1, 2, 3]);
}

/// Takes every file of the library away, as an unmounted volume or a folder moved away
/// does, and returns them to put back.
fn take_library(files: &FakeFiles) -> std::collections::BTreeMap<String, (Vec<u8>, FileState)> {
    files.with(|fake| std::mem::take(&mut fake.files))
}

fn put_library(files: &FakeFiles, kept: std::collections::BTreeMap<String, (Vec<u8>, FileState)>) {
    files.with(|fake| fake.files = kept);
}

#[test]
fn a_library_that_is_not_reachable_keeps_the_id() {
    // #238: the folder is gone for a while (unmounted, moved away); a missing own file is
    // then no cut log.
    let setup = Setup::new("unreachable");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    let device = setup.device();
    let device_json = fs::read(setup.data.join(DEVICE_FILE)).expect("device.json");
    let kept = take_library(&setup.files);
    let appends = setup.files.with(|fake| fake.appends);
    let replaces = setup.files.with(|fake| fake.replaces);
    assert_eq!(store.append(change()).err(), Some(StoreError::Unreachable));
    assert_eq!(store.touch(), Err(StoreError::Unreachable));
    assert_eq!(store.verify(device, Some(1)), Ok(false));
    assert_eq!(store.verify(device, Some(9)), Ok(false));
    assert_eq!(setup.device(), device);
    assert_eq!(store.device(), Ok(device));
    // Nothing written, no folder created again at the old place.
    assert!(setup.files.paths("").is_empty());
    assert_eq!(setup.files.with(|fake| fake.appends), appends);
    assert_eq!(setup.files.with(|fake| fake.replaces), replaces);
    assert_eq!(
        fs::read(setup.data.join(DEVICE_FILE)).expect("device.json"),
        device_json
    );
    // Back again: the next line follows the first under the same id.
    put_library(&setup.files, kept);
    let next = store.append(change()).expect("back");
    assert_eq!(next.line.seq, 2);
    assert_eq!(next.line.hlc.device, device);
    assert_eq!(next.path, first.path);
    assert_eq!(seqs(&setup.files, &first.path), [1, 2]);
}

#[test]
fn a_failed_append_waits_while_the_library_is_not_reachable() {
    let setup = Setup::new("unreachable-pending");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    let device = setup.device();
    setup
        .files
        .fail_next(usize::MAX, FileError::Io("gone".into()));
    assert!(store.append(change()).is_err());
    let kept = take_library(&setup.files);
    assert_eq!(store.append(change()).err(), Some(StoreError::Unreachable));
    assert_eq!(store.verify(device, Some(2)), Ok(false));
    put_library(&setup.files, kept);
    // The line of the failed try landed whole: it counts, the id stays.
    let next = store.append(change()).expect("back");
    assert_eq!(setup.device(), device);
    assert_eq!(next.line.seq, 3);
    assert_eq!(seqs(&setup.files, &first.path), [1, 2, 3]);
}

#[test]
fn a_vanished_own_file_in_a_reachable_library_still_renews_the_id() {
    // The companion folder is there, only the own file is gone: a cut log as before.
    let setup = Setup::new("unreachable-not");
    let store = setup.open();
    let first = store.append(change()).expect("one");
    let old = setup.device();
    setup.files.with(|fake| fake.files.remove(&first.path));
    assert!(setup.files.folder_exists(DATA_FOLDER).expect("look"));
    store.append(change()).expect("renewed");
    assert_ne!(setup.device(), old);
}
