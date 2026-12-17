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
        LibraryStore::open_with_backups(
            Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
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
    assert_eq!(device.folder_of(old), [older]);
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
