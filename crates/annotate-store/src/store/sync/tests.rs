use std::sync::Arc;

use annotate_model::{ObjectType, Op};

use super::*;
use crate::clock::{WallClock, date_of, month_of};
use crate::device::DeviceIdentity;
use crate::files::LibraryFiles;
use crate::log::{LibraryCreation, device_entry_path, log_path};
use crate::state::QuarantineReason;
use crate::testing::lines::{Writer, annotation, annotation_data, change, device, doc};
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
        LibraryStore::open(
            Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
            Arc::clone(&self.identity),
            Arc::clone(&self.clock) as Arc<dyn WallClock>,
            &self.folder.path().join("cache"),
        )
        .expect("open")
    }

    /// The entry of device `n`, last active `days` before today.
    fn entry(&self, n: u8, days: u64, replaces: Option<DeviceId>) {
        let replaces = replaces.map_or_else(String::new, |old| format!(",\"replaces\":\"{old}\""));
        let text = format!(
            "{{\"v\":1,\"platform\":\"ios\",\"format\":1,\"active\":\"{}\"{replaces}}}\n",
            date_of(NOV - days * DAY)
        );
        self.files
            .put(&device_entry_path(device(n)), text.as_bytes());
    }
}

fn status(store: &LibraryStore) -> SyncStatus {
    store.sync_status().expect("sync status")
}

fn find(status: &SyncStatus, n: u8) -> Option<&DeviceStatus> {
    status
        .devices
        .iter()
        .find(|entry| entry.device == device(n))
}

fn put(writer: &mut Writer, files: &dyn LibraryFiles, n: u8, millis: u64) {
    writer.write(
        files,
        change(
            Op::Put,
            ObjectType::Annotation,
            annotation(n),
            Some(annotation_data(annotation(n), doc(), None)),
        ),
        millis,
    );
}

#[test]
fn another_device_is_silent_from_seven_to_179_days() {
    let setup = Setup::new("sync-silent");
    for (n, days) in [(1, 6), (2, 7), (3, 179), (4, 180)] {
        setup.entry(n, days, None);
    }
    let store = setup.open();
    let status = status(&store);
    let this = &status.devices[0];
    assert!(this.this);
    assert_eq!(this.device, setup.identity.id());
    assert_eq!(this.entry, EntryState::Ok);
    assert_eq!(this.active.as_deref(), Some("2026-11-20"));
    assert_eq!(this.inactive_days, Some(0));
    assert!(!this.silent);
    let silent: Vec<(u8, bool, Option<u64>)> = (1..=4)
        .map(|n| {
            let entry = find(&status, n).expect("listed");
            (n, entry.silent, entry.inactive_days)
        })
        .collect();
    assert_eq!(
        silent,
        [
            (1, false, Some(6)),
            (2, true, Some(7)),
            (3, true, Some(179)),
            (4, false, Some(180))
        ]
    );
    assert_eq!(
        find(&status, 2).and_then(|e| e.platform.as_deref()),
        Some("ios")
    );
    // Latest active first after this device.
    let order: Vec<DeviceId> = status.devices.iter().map(|e| e.device).collect();
    assert_eq!(
        order,
        [
            setup.identity.id(),
            device(1),
            device(2),
            device(3),
            device(4)
        ]
    );
    // Days count in UTC: late on the 26th the entry of the 20th is six days old.
    setup.clock.set(NOV + 6 * DAY + 9 * 3_600_000);
    let later = store.sync_status().expect("later");
    assert_eq!(find(&later, 1).map(|e| e.inactive_days), Some(Some(12)));
}

#[test]
fn recent_lines_keep_an_old_entry_from_being_silent() {
    let setup = Setup::new("sync-delivers");
    setup.entry(1, 30, None);
    setup.entry(2, 30, None);
    let mut writer = Writer::new(1);
    put(&mut writer, &*setup.files, 1, NOV - 2 * DAY);
    let mut old = Writer::new(2);
    put(&mut old, &*setup.files, 2, NOV - 9 * DAY);
    let store = setup.open();
    let status = status(&store);
    assert!(!find(&status, 1).expect("listed").silent);
    assert!(find(&status, 2).expect("listed").silent);
}

#[test]
fn a_file_not_read_to_its_end_shows_no_gap() {
    let setup = Setup::new("sync-halfway");
    let mut writer = Writer::new(1);
    setup.entry(1, 0, None);
    let sep = NOV - 70 * DAY;
    put(&mut writer, &*setup.files, 1, sep);
    put(&mut writer, &*setup.files, 2, sep + 1);
    writer.seq = 4;
    put(&mut writer, &*setup.files, 3, NOV - DAY);
    let store = setup.open();
    assert_eq!(find(&status(&store), 1).expect("listed").gaps.len(), 1);
    // Lines 3 and 4 arrive in September; until a pass has read them, nothing is judged.
    writer.seq = 2;
    put(&mut writer, &*setup.files, 4, sep + 2);
    put(&mut writer, &*setup.files, 5, sep + 3);
    assert!(find(&status(&store), 1).expect("listed").gaps.is_empty());
    store.refresh().expect("refresh");
    assert!(find(&status(&store), 1).expect("listed").gaps.is_empty());
}

#[test]
fn a_replaced_id_is_left_out_unless_recently_active() {
    let setup = Setup::new("sync-replaced");
    setup.entry(1, 30, None);
    setup.entry(2, 1, Some(device(1)));
    setup.entry(3, 2, None);
    setup.entry(4, 0, Some(device(3)));
    let store = setup.open();
    let status = status(&store);
    assert!(find(&status, 1).is_none());
    assert!(!find(&status, 2).expect("successor").silent);
    // Active two days ago: still shown, but never silent once replaced.
    setup.clock.set(NOV + 10 * DAY);
    let later = store.sync_status().expect("later");
    assert!(find(&later, 3).is_none());
    assert!(find(&status, 3).is_some_and(|e| !e.silent));
}

#[test]
fn entries_that_are_missing_evicted_or_unreadable() {
    let setup = Setup::new("sync-entries");
    let mut writer = Writer::new(1);
    put(&mut writer, &*setup.files, 1, NOV - DAY);
    setup.entry(2, 10, None);
    setup
        .files
        .set_state(&device_entry_path(device(2)), FileState::NotDownloaded);
    setup
        .files
        .put(&device_entry_path(device(3)), b"{\"v\":1,\"platform\"");
    // Neither an entry of another name nor a temporary file of a replace counts.
    setup
        .files
        .put("Amiscara Annotate/devices/notiz.json", b"{}");
    setup.files.put(
        &format!("Amiscara Annotate/devices/.{}.json.tmp-1", device(5)),
        b"{}",
    );
    let store = setup.open();
    let status = status(&store);
    assert_eq!(status.devices.len(), 4);
    let missing = find(&status, 1).expect("logs only");
    assert_eq!(missing.entry, EntryState::Missing);
    assert_eq!(missing.logs, 1);
    assert!(missing.bytes > 0);
    assert!(missing.latest_ms.is_some_and(|ms| ms == NOV - DAY));
    assert!(!missing.silent);
    let evicted = find(&status, 2).expect("evicted");
    assert_eq!(evicted.entry, EntryState::Evicted);
    assert!(!evicted.silent);
    assert!(
        setup
            .files
            .with(|fake| fake.downloads.contains(&device_entry_path(device(2))))
    );
    assert_eq!(
        find(&status, 3).map(|e| e.entry),
        Some(EntryState::Unreadable)
    );
}

#[test]
fn waiting_and_evicted_logs_are_counted() {
    let setup = Setup::new("sync-logs");
    let mut writer = Writer::new(1);
    setup.entry(1, 0, None);
    put(&mut writer, &*setup.files, 1, NOV - 40 * DAY);
    put(&mut writer, &*setup.files, 2, NOV - DAY);
    // A line still in transfer at the end of the newest log.
    let newest = log_path(device(1), &month_of(NOV - DAY));
    setup.files.add(&newest, b"{\"v\":1,\"seq\":3");
    let older = log_path(device(1), &month_of(NOV - 40 * DAY));
    let store = setup.open();
    setup.files.set_state(&older, FileState::NotDownloaded);
    let status = status(&store);
    let other = find(&status, 1).expect("other");
    assert_eq!((other.logs, other.evicted, other.waiting), (2, 1, 1));
    assert_eq!(other.latest_ms, Some(NOV - DAY));
    assert!(other.gaps.is_empty());
    // After 24 hours the piece is in quarantine, and the log no longer waits.
    setup.files.set_state(&older, FileState::Local);
    setup.clock.set(NOV + DAY + 1);
    store.refresh().expect("refresh");
    let status = store.sync_status().expect("later");
    assert_eq!(find(&status, 1).map(|e| e.waiting), Some(0));
    assert_eq!(status.quarantine.len(), 1);
    assert_eq!(status.quarantine[0].reason, QuarantineReason::Damaged);
}

#[test]
fn missing_numbers_between_month_files_are_a_gap() {
    let setup = Setup::new("sync-gap");
    let mut writer = Writer::new(1);
    setup.entry(1, 0, None);
    let sep = NOV - 70 * DAY;
    put(&mut writer, &*setup.files, 1, sep);
    put(&mut writer, &*setup.files, 2, sep + DAY);
    // Lines 3 and 4 of October never arrive; November starts with 5.
    writer.seq = 4;
    put(&mut writer, &*setup.files, 3, NOV - DAY);
    let store = setup.open();
    let gaps = find(&status(&store), 1).expect("listed").gaps.clone();
    assert_eq!(
        gaps,
        [LogGap {
            after: "2026-09".into(),
            before: "2026-11".into()
        }]
    );
    // An evicted earlier file is not judged.
    let september = log_path(device(1), "2026-09");
    setup.files.set_state(&september, FileState::NotDownloaded);
    assert!(find(&status(&store), 1).expect("listed").gaps.is_empty());
    setup.files.set_state(&september, FileState::Local);
    // A conflict copy holding 3 and 4 fills the gap.
    let mut copy = Writer::new(1);
    copy.seq = 2;
    let path = format!(
        "Amiscara Annotate/log/{}/2026-10 (Konflikt).jsonl",
        device(1)
    );
    for n in [4, 5] {
        let mut text = copy
            .line(
                change(
                    Op::Put,
                    ObjectType::Annotation,
                    annotation(n),
                    Some(annotation_data(annotation(n), doc(), None)),
                ),
                NOV - 30 * DAY,
            )
            .encode();
        text.push('\n');
        setup.files.add(&path, text.as_bytes());
    }
    store.refresh().expect("refresh");
    assert!(find(&status(&store), 1).expect("listed").gaps.is_empty());
}

#[test]
fn numbers_that_follow_on_are_no_gap() {
    let setup = Setup::new("sync-no-gap");
    let mut writer = Writer::new(1);
    setup.entry(1, 0, None);
    put(&mut writer, &*setup.files, 1, NOV - 70 * DAY);
    put(&mut writer, &*setup.files, 2, NOV - 40 * DAY);
    put(&mut writer, &*setup.files, 3, NOV - DAY);
    let store = setup.open();
    assert!(find(&status(&store), 1).expect("listed").gaps.is_empty());
    // An empty month file in between names no numbers.
    setup.files.put(&log_path(device(1), "2026-10"), b"");
    store.refresh().expect("refresh");
    assert!(find(&status(&store), 1).expect("listed").gaps.is_empty());
}

#[test]
fn own_lines_count_at_once() {
    let setup = Setup::new("sync-own");
    let store = setup.open();
    let written = store
        .write(change(
            Op::Put,
            ObjectType::Annotation,
            annotation(1),
            Some(annotation_data(annotation(1), doc(), None)),
        ))
        .expect("write");
    let status = status(&store);
    let this = &status.devices[0];
    assert!(this.this);
    assert_eq!((this.logs, this.evicted, this.waiting), (1, 0, 0));
    assert_eq!(this.bytes, written.appended.end);
    assert_eq!(this.latest_ms, Some(written.appended.line.hlc.millis));
}

#[test]
fn refreshing_writes_the_entry_and_reports_a_failure() {
    let setup = Setup::new("sync-entry-error");
    let store = setup.open();
    let path = device_entry_path(setup.identity.id());
    setup.clock.set(NOV + DAY);
    let io = FileError::Io("read-only".into());
    setup
        .files
        .with(|fake| fake.replace_faults.push_back(io.clone()));
    let refreshed = store.refresh().expect("refresh");
    assert_eq!(refreshed.entry_error, Some(StoreError::File(io)));
    assert!(setup.files.content(&path).contains("2026-11-20"));
    let refreshed = store.refresh().expect("refresh");
    assert_eq!(refreshed.entry_error, None);
    assert!(setup.files.content(&path).contains("2026-11-21"));
}

#[test]
fn the_status_names_a_newer_format() {
    let setup = Setup::new("sync-newer-format");
    let store = setup.open();
    assert_eq!(status(&store).newer_format, None);
    let id = crate::read_library_id(&*setup.files)
        .expect("id")
        .expect("some");
    setup.files.put(
        crate::LIBRARY_FILE,
        format!("{{\"v\":2,\"id\":\"{id}\"}}\n").as_bytes(),
    );
    // Looking at the view is enough, without a pass in between.
    let status = status(&store);
    assert_eq!(status.newer_format, Some(2));
    assert_eq!(store.newer_format(), Some(2));
    // This device is still listed, with the day it was last active.
    assert!(status.devices[0].this);
    assert_eq!(status.devices[0].active.as_deref(), Some("2026-11-20"));
}

#[test]
fn the_status_names_a_missing_library_json_and_its_copies() {
    let setup = Setup::new("sync-library");
    setup.entry(1, 0, None);
    let store = LibraryStore::open_with(
        Arc::clone(&setup.files) as Arc<dyn LibraryFiles>,
        Arc::clone(&setup.identity),
        Arc::clone(&setup.clock) as Arc<dyn WallClock>,
        &setup.folder.path().join("cache"),
        LibraryCreation::IfUnused,
    )
    .expect("open");
    let waiting = status(&store);
    assert!(waiting.library_missing);
    assert!(waiting.library_copies.is_empty());
    // The other device is listed while the id is missing.
    assert!(find(&waiting, 1).is_some());

    let library = "{\"v\":1,\"id\":\"01937b00-0000-7000-8000-00000000000a\"}\n";
    setup.files.put(LIBRARY_FILE, library.as_bytes());
    setup.files.put(
        "Amiscara Annotate/library (conflicted copy 2026-11-29 101010).json",
        library.as_bytes(),
    );
    let arrived = status(&store);
    assert!(!arrived.library_missing);
    assert_eq!(
        arrived.library_copies,
        vec!["library (conflicted copy 2026-11-29 101010).json".to_owned()]
    );
    // Evicted is not missing.
    setup
        .files
        .set_state(LIBRARY_FILE, crate::files::FileState::NotDownloaded);
    assert!(!status(&store).library_missing);
}
