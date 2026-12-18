use std::path::PathBuf;
use std::sync::Arc;

use annotate_model::{ObjectId, ObjectType, Op};
use serde_json::json;

use super::*;
use crate::backup::{BACKUP_KEEP, list_backups};
use crate::clock::{WallClock, month_of};
use crate::device::DeviceIdentity;
use crate::documents::DocumentFacts;
use crate::files::LibraryFiles;
use crate::library::read_library_id;
use crate::log::{Change, LibraryCreation, log_path};
use crate::testing::lines::{SHA, annotation_data, body};
use crate::testing::{FakeFiles, Folder, ManualClock};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const DAY: u64 = 86_400_000;

/// One device with its data folder, cache and library.
struct Device {
    folder: Folder,
    files: Arc<FakeFiles>,
    identity: Arc<DeviceIdentity>,
    clock: Arc<ManualClock>,
    backups: PathBuf,
}

impl Device {
    fn new(name: &str) -> Self {
        let folder = Folder::new(name);
        let data = folder.path().join("data");
        Self {
            identity: Arc::new(DeviceIdentity::open(&data).expect("identity")),
            files: Arc::new(FakeFiles::default()),
            clock: Arc::new(ManualClock::new(NOV)),
            backups: data.join(crate::backup::BACKUP_FOLDER),
            folder,
        }
    }

    fn open(&self) -> LibraryStore {
        self.open_cache("cache")
    }

    /// Opens with the local state in `cache`, a new one for a name not used before.
    fn open_cache(&self, cache: &str) -> LibraryStore {
        self.open_on(&self.files, cache)
    }

    /// Opens the library behind `files` with the local state in `cache`.
    fn open_on(&self, files: &Arc<FakeFiles>, cache: &str) -> LibraryStore {
        LibraryStore::open_with_backups(
            Arc::clone(files) as Arc<dyn LibraryFiles>,
            Arc::clone(&self.identity),
            Arc::clone(&self.clock) as Arc<dyn WallClock>,
            &self.folder.path().join(cache),
            LibraryCreation::Always,
            Some(&self.backups),
        )
        .expect("open")
    }

    fn library(&self) -> String {
        read_library_id(&*self.files)
            .expect("library.json")
            .expect("library id")
    }

    fn own_log(&self) -> String {
        log_path(self.identity.id(), &month_of(self.clock.now_ms()))
    }

    fn log_backups(&self) -> Vec<crate::backup::BackupEntry> {
        list_log_backups(&self.backups).expect("list")
    }

    fn latest_log_backup(&self) -> Vec<u8> {
        let latest = self.log_backups().into_iter().next().expect("log backup");
        std::fs::read(latest.path).expect("read")
    }

    /// Paths in the log folder of `device`.
    fn folder_of(&self, device: DeviceId) -> Vec<String> {
        self.files.paths(&format!("{LOG_FOLDER}{device}/"))
    }
}

fn facts(path: &str) -> DocumentFacts {
    DocumentFacts {
        path: path.to_owned(),
        sha256: SHA.to_owned(),
        size: 4096,
        pages: 3,
        pdfid: None,
        fingerprint: None,
        embedded: None,
        content_base: None,
    }
}

fn annotation_id(n: u8) -> ObjectId {
    format!("urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e{n:02x}")
        .parse()
        .expect("id")
}

/// Annotation `n` of `doc` with a note.
fn annotate(store: &LibraryStore, doc: ObjectId, n: u8) -> ObjectId {
    let annotation = annotation_id(n);
    let mut data = annotation_data(annotation, doc, None);
    data.insert("body".into(), body(&format!("Notiz {n}")));
    store
        .write(Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id: annotation,
            doc: Some(doc),
            base: None,
            data: Some(data),
        })
        .expect("annotation");
    annotation
}

/// A device with a document and two annotations, backed up on the first day.
fn backed_up(name: &str) -> (Device, ObjectId, [ObjectId; 2]) {
    let device = Device::new(name);
    let store = device.open();
    let doc = store.register(&facts("a.pdf")).expect("doc");
    let annotations = [annotate(&store, doc, 1), annotate(&store, doc, 2)];
    let pass = store.refresh().expect("refresh");
    assert!(pass.backup_error.is_none(), "{pass:?}");
    assert_eq!(device.log_backups().len(), 1);
    (device, doc, annotations)
}

fn pack(text: &str) -> Vec<u8> {
    compress_to_vec(text.as_bytes(), CompressionLevel::Fastest)
}

#[test]
fn the_log_backup_lies_beside_the_backup_and_is_listed_apart() {
    let (device, _, _) = backed_up("log-backup-names");
    let logs = device.log_backups();
    assert_eq!(logs[0].date, "2026-11-20");
    assert_eq!(logs[0].library, device.library());
    assert_eq!(
        logs[0].path,
        log_backup_path(&device.backups, "2026-11-20", &device.library())
    );
    // The backup of the state passes it over, and the other way round.
    let states = list_backups(&device.backups).expect("list");
    assert_eq!(states.len(), 1);
    assert_ne!(states[0].path, logs[0].path);
    // It holds the own log byte for byte.
    let backup = read_log_backup(&device.latest_log_backup()).expect("usable");
    assert_eq!(backup.files.len(), 1);
    let (_, path, lines) = &backup.files[0];
    assert_eq!(*path, device.own_log());
    let mut text = Vec::new();
    for line in lines {
        text.extend_from_slice(line);
        text.push(b'\n');
    }
    assert_eq!(
        String::from_utf8(text).expect("utf-8"),
        device.files.content(&device.own_log())
    );
}

#[test]
fn a_deleted_month_file_comes_back_as_taken_over_lines() {
    let (device, _, annotations) = backed_up("log-backup-month");
    let old = device.identity.id();
    let log = device.own_log();
    let original = device.files.content(&log);
    assert!(device.files.remove(&log).expect("remove"));
    // The next day the app starts again.
    device.clock.set(NOV + DAY);
    let store = device.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.backup_error.is_none(), "{pass:?}");
    assert_eq!(pass.restored.len(), 1, "{pass:?}");
    let (adopted, lines) = &pass.restored[0];
    assert_eq!(*lines, original.lines().count());
    assert!(adopted.starts_with(&format!("{LOG_FOLDER}{old}/adopted-")));
    assert_eq!(device.files.content(adopted), original);
    // Those numbers are taken: the device writes under a new id.
    assert_ne!(device.identity.id(), old);
    // The backup of today holds the taken over lines once the pass after has read them.
    store.refresh().expect("refresh");
    assert_eq!(device.log_backups().len(), 2);
    let today = read_log_backup(&device.latest_log_backup()).expect("usable");
    assert!(today.files.iter().any(|(_, path, _)| path == adopted));
    // A local state built from the logs alone knows the annotations again.
    drop(store);
    let fresh = device.open_cache("fresh");
    for id in annotations {
        assert!(
            fresh
                .object(&ObjectType::Annotation, id)
                .expect("object")
                .is_some()
        );
    }
}

#[test]
fn a_deleted_device_folder_comes_back() {
    let (device, _, annotations) = backed_up("log-backup-folder");
    let old = device.identity.id();
    for path in device.folder_of(old) {
        assert!(device.files.remove(&path).expect("remove"));
    }
    // The cache goes as well: the local state at the same place counts.
    std::fs::remove_dir_all(device.folder.path().join("cache")).expect("cache");
    device.clock.set(NOV + DAY);
    let store = device.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert_eq!(pass.restored.len(), 1, "{pass:?}");
    drop(store);
    let fresh = device.open_cache("fresh");
    for id in annotations {
        assert!(
            fresh
                .object(&ObjectType::Annotation, id)
                .expect("object")
                .is_some()
        );
    }
    let status = fresh.sync_status().expect("status");
    assert!(
        status.devices.iter().all(|entry| entry.gaps.is_empty()),
        "{status:?}"
    );
}

#[test]
fn nothing_missing_writes_nothing_and_a_second_call_neither() {
    let (device, doc, _) = backed_up("log-backup-nothing");
    let old = device.identity.id();
    device.clock.set(NOV + DAY);
    let store = device.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.restored.is_empty(), "{pass:?}");
    assert_eq!(device.identity.id(), old);
    // Lost lines come back once only.
    annotate(&store, doc, 3);
    let bytes = {
        store.refresh().expect("refresh");
        std::fs::read(log_backup_path(
            &device.backups,
            "2026-11-21",
            &device.library(),
        ))
        .expect("today")
    };
    let log = device.own_log();
    assert!(device.files.remove(&log).expect("remove"));
    let first = store.restore_log_lines(&bytes).expect("restore");
    assert_eq!(first.lines(), 3);
    let second = store.restore_log_lines(&bytes).expect("restore");
    assert_eq!(second, RestoredLines::default());
    assert_eq!(
        device.folder_of(old).len(),
        1,
        "{:?}",
        device.folder_of(old)
    );
}

#[test]
fn an_evicted_log_in_the_folder_waits() {
    let (device, _, _) = backed_up("log-backup-evicted");
    let store = device.open();
    let bytes = device.latest_log_backup();
    let old = device.identity.id();
    // An older month of the same id is evicted, the current one cut.
    let older = log_path(old, "2026-10");
    device.files.put(&older, b"");
    device
        .files
        .set_state(&older, crate::files::FileState::NotDownloaded);
    let log = device.own_log();
    assert!(device.files.remove(&log).expect("remove"));
    let restored = store.restore_log_lines(&bytes).expect("restore");
    assert_eq!(restored.lines(), 0);
    assert_eq!(restored.waiting, std::slice::from_ref(&older));
    assert!(device.files.with(|fake| fake.downloads.contains(&older)));
    assert_eq!(device.folder_of(old), [older]);
}

#[test]
fn an_evicted_own_log_holds_the_backup_back() {
    let (device, _, _) = backed_up("log-backup-evicted-own");
    let store = device.open();
    device.clock.set(NOV + DAY);
    let older = log_path(device.identity.id(), "2026-10");
    device.files.put(&older, b"");
    device.files.set_state(&older, FileState::NotDownloaded);
    // A backup without the lines of that log would hide them: none today, and it is
    // asked for.
    assert!(!store.write_log_backup().expect("write"));
    assert!(device.files.with(|fake| fake.downloads.contains(&older)));
    let today = log_backup_path(&device.backups, "2026-11-21", &device.library());
    assert!(!today.try_exists().expect("exists"));
    // Once it is there, the backup of today follows.
    device.files.set_state(&older, FileState::Local);
    assert!(store.write_log_backup().expect("write"));
    assert!(today.try_exists().expect("exists"));
}

#[test]
fn the_daily_pass_writes_no_backup_while_a_folder_waits_or_bringing_back_fails() {
    let (device, _, _) = backed_up("log-backup-daily-held");
    let old = device.identity.id();
    let log = device.own_log();
    let original = device.files.content(&log);
    let store = device.open();
    // The next day an older month of the own id is evicted and the current one lost.
    device.clock.set(NOV + DAY);
    let older = log_path(old, "2026-10");
    device.files.put(&older, b"");
    device.files.set_state(&older, FileState::NotDownloaded);
    assert!(device.files.remove(&log).expect("remove"));
    let today = log_backup_path(&device.backups, "2026-11-21", &device.library());
    // A folder that waits: nothing comes back, no backup of today, the day is not done.
    let (restored, error) = store.back_up_logs();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(restored.waiting, std::slice::from_ref(&older));
    assert!(!today.try_exists().expect("exists"));
    // Reading fails: the error, still nothing written.
    device.files.set_state(&older, FileState::Local);
    device.files.with(|fake| {
        fake.read_errors
            .insert(older.clone(), FileError::Io("disk".into()))
    });
    let (restored, error) = store.back_up_logs();
    assert!(matches!(error, Some(StoreError::File(_))), "{error:?}");
    assert!(restored.files.is_empty());
    assert!(!today.try_exists().expect("exists"));
    // Then the lines come back, and the backup of today is written beside them.
    device.files.with(|fake| fake.read_errors.remove(&older));
    let (restored, error) = store.back_up_logs();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(restored.lines(), original.lines().count());
    assert!(today.try_exists().expect("exists"));
}

#[test]
fn a_log_of_another_id_or_a_cut_file_is_refused() {
    let (device, _, _) = backed_up("log-backup-refused");
    let store = device.open();
    let library = device.library();
    let own = device.identity.id();
    let other: DeviceId = "01937b00-0000-7000-8000-0000000000ff".parse().expect("id");
    let line = device
        .files
        .content(&device.own_log())
        .lines()
        .next()
        .expect("line")
        .to_owned();
    let build = |ids: &[DeviceId], file: &str| {
        let header = json!({"v": 1, "library": library, "device": own, "ids": ids, "written": NOV});
        let mut text = format!("{header}\n{}\n{line}\n", json!({"file": file, "lines": 1}));
        let end = json!({"end": 2, "sha256": hex(&Sha256::digest(text.as_bytes()))});
        text.push_str(&format!("{end}\n"));
        text
    };
    // The text as written is usable.
    let good = build(&[own], &device.own_log());
    assert!(read_log_backup(&pack(&good)).is_ok());
    // A log of an id the header does not name.
    let foreign = build(&[own], &log_path(other, "2026-11"));
    assert!(matches!(
        store.restore_log_lines(&pack(&foreign)),
        Err(StoreError::Backup(_))
    ));
    // A conflict copy is no log of the backup.
    let copy = build(&[own], &format!("{LOG_FOLDER}{own}/2026-11 (1).jsonl"));
    assert!(matches!(
        store.restore_log_lines(&pack(&copy)),
        Err(StoreError::Backup(_))
    ));
    // Cut before the end line.
    let cut = &good[..good.rfind("{\"end\"").expect("end")];
    assert!(matches!(
        store.restore_log_lines(&pack(cut)),
        Err(StoreError::Backup(_))
    ));
    // Another line in place of the own one.
    let changed = good.replace(&line, &line.replace("a.pdf", "b.pdf"));
    assert!(matches!(
        store.restore_log_lines(&pack(&changed)),
        Err(StoreError::Backup(_))
    ));
    // Nothing was written.
    assert_eq!(device.folder_of(own), [device.own_log()]);
    // A folder of an id this device never wrote under stays as it is, even if the header
    // names it.
    let elsewhere = build(&[own, other], &log_path(other, "2026-11"));
    let restored = store.restore_log_lines(&pack(&elsewhere)).expect("usable");
    assert_eq!(restored, RestoredLines::default());
    assert!(device.folder_of(other).is_empty());
}

#[test]
fn a_copied_library_with_the_same_id_gets_no_lines_of_the_other() {
    let (device, _, _) = backed_up("log-backup-copy");
    let bytes = device.latest_log_backup();
    let own = device.identity.id();
    // A second library with the same id in which this device wrote on its own.
    let copy = Arc::new(FakeFiles::default());
    let library = device.files.content(crate::library::LIBRARY_FILE);
    copy.put(crate::library::LIBRARY_FILE, library.as_bytes());
    let store = device.open_on(&copy, "copy-cache");
    let doc = store.register(&facts("b.pdf")).expect("doc");
    annotate(&store, doc, 7);
    let before = copy.paths(&format!("{LOG_FOLDER}{own}/"));
    // Played back by hand: the same numbers at other times, so not this log.
    let restored = store.restore_log_lines(&bytes).expect("usable");
    assert!(restored.files.is_empty(), "{restored:?}");
    assert_eq!(restored.foreign, [format!("{LOG_FOLDER}{own}/")]);
    assert_eq!(copy.paths(&format!("{LOG_FOLDER}{own}/")), before);
}

#[test]
fn the_daily_pass_brings_back_only_into_the_library_the_backup_is_of() {
    let (device, _, _) = backed_up("log-backup-other-state");
    let own = device.identity.id();
    // A library with the same id in which this device has not written yet: the lines of
    // the backup are missing there, but the backup was written beside another local state.
    let other = Arc::new(FakeFiles::default());
    let library = device.files.content(crate::library::LIBRARY_FILE);
    other.put(crate::library::LIBRARY_FILE, library.as_bytes());
    device.clock.set(NOV + DAY);
    let store = device.open_on(&other, "other-cache");
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.restored.is_empty(), "{pass:?}");
    assert!(pass.backup_error.is_none(), "{pass:?}");
    assert!(other.paths(&format!("{LOG_FOLDER}{own}/")).is_empty());
}

#[test]
fn a_backup_beside_another_local_state_is_passed_over_for_the_one_before() {
    let (device, _, _) = backed_up("log-backup-other-latest");
    let old = device.identity.id();
    let log = device.own_log();
    let original = device.files.content(&log);
    // The next day a copy of the library with the same id writes the backup of that day.
    let copy = Arc::new(FakeFiles::default());
    let library = device.files.content(crate::library::LIBRARY_FILE);
    copy.put(crate::library::LIBRARY_FILE, library.as_bytes());
    device.clock.set(NOV + DAY);
    {
        let store = device.open_on(&copy, "copy-cache");
        let doc = store.register(&facts("b.pdf")).expect("doc");
        annotate(&store, doc, 7);
        store.refresh().expect("refresh");
    }
    assert_eq!(device.log_backups()[0].date, "2026-11-21");
    // The own log of the first library is lost: its lines come from the day before.
    assert!(device.files.remove(&log).expect("remove"));
    device.clock.set(NOV + 2 * DAY);
    let store = device.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(pass.backup_error.is_none(), "{pass:?}");
    assert_eq!(pass.restored.len(), 1, "{pass:?}");
    assert_eq!(device.files.content(&pass.restored[0].0), original);
    assert!(
        pass.restored[0]
            .0
            .starts_with(&format!("{LOG_FOLDER}{old}/"))
    );
}

#[test]
fn the_key_of_the_local_state_leaves_the_folders_above_out() {
    let device = Device::new("log-backup-state-key");
    let key = |cache: &str| device.open_cache(cache).state_key().expect("key");
    // The container of the app moved after an update: the same key.
    assert_eq!(key("before/cache"), key("after/cache"));
    // Another library of the list: another key.
    assert_ne!(key("before/cache"), key("before/other"));
}

#[test]
fn an_unusable_latest_backup_falls_back_to_the_one_before() {
    let (device, _, _) = backed_up("log-backup-fallback");
    let old = device.identity.id();
    // A broken backup of the next day.
    let next = log_backup_path(&device.backups, "2026-11-21", &device.library());
    std::fs::create_dir_all(next.parent().expect("day")).expect("day");
    std::fs::write(&next, b"broken").expect("write");
    assert!(device.files.remove(&device.own_log()).expect("remove"));
    device.clock.set(NOV + 2 * DAY);
    let store = device.open();
    let pass = store.take_opening_pass().expect("opening pass");
    assert!(
        matches!(pass.backup_error, Some(StoreError::Backup(_))),
        "{pass:?}"
    );
    assert_eq!(pass.restored.len(), 1, "{pass:?}");
    assert!(store.backup_error().is_some());
    // Today's backup is written anyway, here once a pass has read the lines back.
    store.refresh().expect("refresh");
    assert!(
        log_backup_path(&device.backups, "2026-11-22", &device.library())
            .try_exists()
            .expect("exists")
    );
    assert!(device.folder_of(old)[0].contains("adopted-"));
}

#[test]
fn only_the_latest_of_each_kind_stay() {
    let device = Device::new("log-backup-keep");
    let store = device.open();
    let doc = store.register(&facts("a.pdf")).expect("doc");
    for day in 0..20_u8 {
        device.clock.set(NOV + u64::from(day) * DAY);
        annotate(&store, doc, day);
        store.refresh().expect("refresh");
    }
    assert_eq!(device.log_backups().len(), BACKUP_KEEP);
    assert_eq!(
        list_backups(&device.backups).expect("list").len(),
        BACKUP_KEEP
    );
    assert_eq!(device.log_backups()[0].date, "2026-12-09");
}

#[test]
fn a_library_open_read_only_neither_backs_up_nor_brings_back() {
    let (device, _, _) = backed_up("log-backup-read-only");
    let bytes = device.latest_log_backup();
    let library = device.library();
    device.files.put(
        crate::library::LIBRARY_FILE,
        format!("{{\"v\":2,\"id\":\"{library}\"}}\n").as_bytes(),
    );
    device.clock.set(NOV + DAY);
    let store = device.open();
    store.refresh().expect("refresh");
    assert_eq!(device.log_backups().len(), 1);
    assert!(matches!(
        store.restore_log_lines(&bytes),
        Err(StoreError::ReadOnly(2))
    ));
}
