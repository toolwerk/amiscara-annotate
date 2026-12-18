use std::path::PathBuf;
use std::sync::Arc;

use annotate_model::{ObjectId, ObjectStatus, ObjectType, Op};
use serde_json::json;

use super::*;
use crate::backup::{BACKUP_KEEP, list_backups};
use crate::clock::WallClock;
use crate::device::DeviceIdentity;
use crate::documents::DocumentFacts;
use crate::files::{FileState, LibraryFiles};
use crate::library::read_library_id;
use crate::log::{LibraryCreation, log_path};
use crate::snapshot::{Header, SNAPSHOT_FORMAT, SnapshotWriter};
use crate::testing::lines::{SHA, Writer, anchor_data, annotation_data, body, object};
use crate::testing::{FakeFiles, Folder, ManualClock};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const DAY: u64 = 86_400_000;

/// One device with its data folder, cache and library.
struct Device {
    files: Arc<FakeFiles>,
    identity: Arc<DeviceIdentity>,
    clock: Arc<ManualClock>,
    cache: PathBuf,
    backups: PathBuf,
}

impl Device {
    /// A device whose data folder is `data` in `folder`, on `files`.
    fn new(folder: &Folder, name: &str, files: Arc<FakeFiles>, clock: Arc<ManualClock>) -> Self {
        let data = folder.path().join(name);
        Self {
            files,
            identity: Arc::new(DeviceIdentity::open(&data).expect("identity")),
            clock,
            cache: folder.path().join(format!("{name}-cache")),
            backups: data.join(crate::backup::BACKUP_FOLDER),
        }
    }

    fn open(&self) -> LibraryStore {
        LibraryStore::open_with_backups(
            Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
            Arc::clone(&self.identity),
            Arc::clone(&self.clock) as Arc<dyn WallClock>,
            &self.cache,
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

    fn backups(&self) -> Vec<crate::backup::BackupEntry> {
        list_backups(&self.backups).expect("list")
    }

    fn own_lines(&self) -> usize {
        let path = log_path(
            self.identity.id(),
            &crate::clock::month_of(self.clock.now_ms()),
        );
        if self.files.exists(&path) {
            self.files.content(&path).lines().count()
        } else {
            0
        }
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

/// Annotation `n` of `doc` with a tag and a note, and its anchor.
fn annotate(store: &LibraryStore, doc: ObjectId, n: u8) -> (ObjectId, ObjectId) {
    let annotation = annotation_id(n);
    let mut data = annotation_data(annotation, doc, None);
    data.insert("aa:tags".into(), json!(["klausur"]));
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
    let (anchor, data) = anchor_data(annotation, SHA);
    store
        .write(Change {
            op: Op::Put,
            t: ObjectType::Anchor,
            id: anchor,
            doc: Some(doc),
            base: None,
            data: Some(data),
        })
        .expect("anchor");
    (annotation, anchor)
}

fn colors(store: &LibraryStore, library: &str) {
    store
        .write(Change {
            op: Op::Put,
            t: ObjectType::Library,
            id: format!("urn:uuid:{library}").parse().expect("library"),
            doc: None,
            base: None,
            data: Some(object(
                json!({ "colors": [{ "color": "#123456", "meaning": "Eigen" }] }),
            )),
        })
        .expect("colors");
}

fn fields(
    store: &LibraryStore,
    t: &ObjectType,
    id: ObjectId,
) -> Option<serde_json::Map<String, Value>> {
    store
        .object(t, id)
        .expect("query")
        .and_then(|state| state.fields())
}

#[test]
fn the_backup_is_written_once_a_day_after_a_whole_pass() {
    let folder = Folder::new("backup-daily");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let store = device.open();
    let doc = store.register(&facts("a.pdf")).expect("doc");
    annotate(&store, doc, 1);
    let pass = store.refresh().expect("refresh");
    assert!(pass.backup_written, "{pass:?}");
    let backups = device.backups();
    assert_eq!(backups.len(), 1);
    assert_eq!(backups[0].date, "2026-11-20");
    assert_eq!(backups[0].library, device.library());
    // The same day writes no second one.
    annotate(&store, doc, 2);
    assert!(!store.refresh().expect("refresh").backup_written);
    // The next day does.
    clock.set(NOV + DAY);
    assert!(store.refresh().expect("refresh").backup_written);
    let dates: Vec<String> = device
        .backups()
        .into_iter()
        .map(|entry| entry.date)
        .collect();
    assert_eq!(dates, ["2026-11-21", "2026-11-20"]);
}

#[test]
fn no_backup_without_folder_without_log_or_with_an_evicted_log() {
    let folder = Folder::new("backup-none");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    // Nothing read yet: no log, no backup.
    let store = device.open();
    assert!(!store.refresh().expect("refresh").backup_written);
    assert!(device.backups().is_empty());
    // A log of another device that is evicted: no whole pass.
    let mut other = Writer::new(9);
    other.write(
        &*device.files,
        Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id: annotation_id(5),
            doc: Some(crate::testing::lines::doc()),
            base: None,
            data: Some(annotation_data(
                annotation_id(5),
                crate::testing::lines::doc(),
                None,
            )),
        },
        NOV,
    );
    let path = log_path(other.device, "2026-11");
    device.files.set_state(&path, FileState::NotDownloaded);
    annotate(&store, crate::testing::lines::doc(), 1);
    assert!(!store.refresh().expect("refresh").backup_written);
    assert!(device.backups().is_empty());
    // A store without the folder writes none.
    device.files.set_state(&path, FileState::Local);
    let plain = LibraryStore::open(
        Arc::clone(&device.files) as Arc<dyn LibraryFiles>,
        Arc::clone(&device.identity),
        Arc::clone(&device.clock) as Arc<dyn WallClock>,
        &folder.path().join("plain-cache"),
    )
    .expect("open");
    assert!(!plain.refresh().expect("refresh").backup_written);
    assert!(device.backups().is_empty());
}

#[test]
fn a_backup_of_another_schema_is_replaced_the_same_day() {
    let folder = Folder::new("backup-schema");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let store = device.open();
    let library = device.library();
    let path = crate::backup::backup_path(&device.backups, "2026-11-20", &library);
    let old = SnapshotWriter::new(&Header {
        v: SNAPSHOT_FORMAT,
        library: library.clone(),
        device: device.identity.id(),
        schema: STATE_SCHEMA - 1,
        written: NOV,
        logs: Vec::new(),
    })
    .expect("writer")
    .finish()
    .expect("finish");
    crate::backup::write_file(&path, &old).expect("write");
    annotate(&store, crate::testing::lines::doc(), 1);
    assert!(store.refresh().expect("refresh").backup_written);
    let bytes = std::fs::read(&path).expect("read");
    assert_eq!(header_of(&bytes).expect("header").schema, STATE_SCHEMA);
    assert!(!store.refresh().expect("refresh").backup_written);
}

#[test]
fn only_the_latest_backups_of_a_library_stay() {
    let folder = Folder::new("backup-prune");
    let dir = folder.path().join("backup");
    let a = "01937b00-0000-7000-8000-00000000000a";
    let b = "01937b00-0000-7000-8000-00000000000b";
    for day in 1..=20 {
        let date = format!("2026-10-{day:02}");
        crate::backup::write_file(&crate::backup::backup_path(&dir, &date, a), b"a").expect("a");
    }
    crate::backup::write_file(&crate::backup::backup_path(&dir, "2026-10-01", b), b"b").expect("b");
    std::fs::write(dir.join("2026-10-02").join("notiz.txt"), b"x").expect("foreign");
    std::fs::create_dir_all(dir.join("kein-tag")).expect("foreign folder");
    crate::backup::prune(&dir, a).expect("prune");
    let left = list_backups(&dir).expect("list");
    let of_a: Vec<&str> = left
        .iter()
        .filter(|entry| entry.library == a)
        .map(|entry| entry.date.as_str())
        .collect();
    assert_eq!(of_a.len(), BACKUP_KEEP);
    assert_eq!(of_a.first(), Some(&"2026-10-20"));
    assert_eq!(of_a.last(), Some(&"2026-10-07"));
    assert!(left.iter().any(|entry| entry.library == b));
    assert!(dir.join("2026-10-02").join("notiz.txt").exists());
    assert!(dir.join("kein-tag").exists());
    // Day folders left empty go.
    assert!(!dir.join("2026-10-03").exists());
    assert!(dir.join("2026-10-01").exists());
}

/// A library with a document, two live annotations with tags, notes and anchors, one in
/// the trash, one deleted for good, and own colors; its backup of today. Returns the
/// store, the objects and the bytes of the backup.
struct Source {
    store: LibraryStore,
    doc: ObjectId,
    live: Vec<(ObjectId, ObjectId)>,
    trashed: (ObjectId, ObjectId),
    purged: (ObjectId, ObjectId),
    backup: Vec<u8>,
}

fn source(folder: &Folder, clock: &Arc<ManualClock>) -> Source {
    let device = Device::new(
        folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(clock),
    );
    let store = device.open();
    colors(&store, &device.library());
    let doc = store.register(&facts("Skript.pdf")).expect("doc");
    let live = vec![annotate(&store, doc, 1), annotate(&store, doc, 2)];
    let trashed = annotate(&store, doc, 3);
    store
        .delete(ObjectType::Annotation, trashed.0, Some(doc))
        .expect("delete");
    let purged = annotate(&store, doc, 4);
    store
        .purge(ObjectType::Annotation, purged.0, Some(doc))
        .expect("purge");
    assert!(store.refresh().expect("refresh").backup_written);
    let backups = device.backups();
    let backup = std::fs::read(&backups[0].path).expect("backup");
    Source {
        store,
        doc,
        live,
        trashed,
        purged,
        backup,
    }
}

#[test]
fn a_backup_plays_back_into_a_library_whose_companion_folder_is_gone() {
    let folder = Folder::new("backup-restore");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    // The companion folder is gone everywhere: a new, empty library on another device.
    clock.set(NOV + DAY);
    let files = Arc::new(FakeFiles::default());
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    let restored = store.restore_backup(&source.backup).expect("restore");
    assert!(restored.waiting.is_empty());
    // Document, two live and one trashed annotation, each with its anchor.
    assert_eq!(restored.written, 7, "{restored:?}");
    assert_eq!(
        restored.colors,
        Some(json!([{ "color": "#123456", "meaning": "Eigen" }]))
    );
    assert_eq!(
        fields(&store, &ObjectType::Document, source.doc),
        fields(&source.store, &ObjectType::Document, source.doc)
    );
    for (annotation, anchor) in source.live.iter().chain([&source.trashed]) {
        assert_eq!(
            fields(&store, &ObjectType::Annotation, *annotation),
            fields(&source.store, &ObjectType::Annotation, *annotation)
        );
        assert_eq!(
            fields(&store, &ObjectType::Anchor, *anchor),
            fields(&source.store, &ObjectType::Anchor, *anchor)
        );
    }
    let trashed = store
        .object(&ObjectType::Annotation, source.trashed.0)
        .expect("query")
        .expect("trashed");
    assert!(matches!(trashed.status(), ObjectStatus::Deleted { .. }));
    assert_eq!(store.annotations(source.doc).expect("annotations").len(), 2);
    // Deleted for good stays deleted for good: nothing of it comes back.
    assert!(
        store
            .object(&ObjectType::Annotation, source.purged.0)
            .expect("query")
            .is_none()
    );
    assert!(
        store
            .object(&ObjectType::Anchor, source.purged.1)
            .expect("query")
            .is_none()
    );
    // Another device reads the same from the logs.
    let other = Device::new(&folder, "c", Arc::clone(&files), Arc::clone(&clock));
    let other = other.open();
    for (annotation, _) in &source.live {
        assert_eq!(
            fields(&other, &ObjectType::Annotation, *annotation),
            fields(&source.store, &ObjectType::Annotation, *annotation)
        );
    }
    // A second call passes over what the first wrote.
    let lines = device.own_lines();
    let again = store.restore_backup(&source.backup).expect("again");
    assert_eq!(again.written, 0);
    assert_eq!(device.own_lines(), lines);
}

#[test]
fn playing_back_keeps_what_the_library_still_knows() {
    let folder = Folder::new("backup-known");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    // The library is still there and changed since the backup: a newer note and the
    // annotation in the trash taken back.
    let (first, _) = source.live[0];
    source
        .store
        .write(Change {
            op: Op::Patch,
            t: ObjectType::Annotation,
            id: first,
            doc: Some(source.doc),
            base: None,
            data: Some(object(json!({ "body": body("Neuer") }))),
        })
        .expect("note");
    source
        .store
        .restore(ObjectType::Annotation, source.trashed.0, Some(source.doc))
        .expect("restore");
    let before = fields(&source.store, &ObjectType::Annotation, first);
    let restored = source
        .store
        .restore_backup(&source.backup)
        .expect("restore");
    assert_eq!(restored.written, 0, "{restored:?}");
    assert_eq!(
        fields(&source.store, &ObjectType::Annotation, first),
        before
    );
    let trashed = source
        .store
        .object(&ObjectType::Annotation, source.trashed.0)
        .expect("query")
        .expect("known");
    assert!(!matches!(trashed.status(), ObjectStatus::Deleted { .. }));
}

#[test]
fn an_unusable_backup_writes_nothing() {
    let folder = Folder::new("backup-unusable");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    let files = Arc::new(FakeFiles::default());
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    // Cut off: no end line.
    let cut = &source.backup[..source.backup.len() / 2];
    assert!(matches!(
        store.restore_backup(cut),
        Err(StoreError::Backup(_))
    ));
    // Another schema.
    let other = SnapshotWriter::new(&Header {
        v: SNAPSHOT_FORMAT,
        library: device.library(),
        device: device.identity.id(),
        schema: STATE_SCHEMA + 1,
        written: NOV,
        logs: Vec::new(),
    })
    .expect("writer")
    .finish()
    .expect("finish");
    assert!(matches!(
        store.restore_backup(&other),
        Err(StoreError::Backup(_))
    ));
    assert_eq!(device.own_lines(), 0);
}

/// A backup whose objects are all valid but whose end line does not match writes nothing:
/// the whole file is checked before the first object goes back (#255).
#[test]
fn a_backup_broken_behind_its_objects_writes_nothing() {
    use std::io::Read;

    let folder = Folder::new("backup-broken-end");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    let mut text = String::new();
    ruzstd::decoding::StreamingDecoder::new(source.backup.as_slice())
        .expect("zstd")
        .read_to_string(&mut text)
        .expect("unpack");
    let end = text
        .trim_end()
        .rsplit('\n')
        .next()
        .expect("end line")
        .to_owned();
    assert!(end.starts_with("{\"end\":"), "{end}");
    let mut value: serde_json::Value = serde_json::from_str(&end).expect("end");
    value["sha256"] = json!("0".repeat(64));
    let broken = text.replacen(&end, &value.to_string(), 1);
    assert_ne!(broken, text);
    let bytes = ruzstd::encoding::compress_to_vec(
        broken.as_bytes(),
        ruzstd::encoding::CompressionLevel::Fastest,
    );
    clock.set(NOV + DAY);
    let files = Arc::new(FakeFiles::default());
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    assert!(matches!(
        store.restore_backup(&bytes),
        Err(StoreError::Backup(_))
    ));
    assert_eq!(device.own_lines(), 0);
    // The same file unbroken plays back.
    assert_eq!(
        store
            .restore_backup(&source.backup)
            .expect("restore")
            .written,
        7
    );
}

/// A backup larger than the limit is refused before it is read (#255).
#[test]
fn a_backup_larger_than_the_limit_is_refused() {
    let folder = Folder::new("backup-too-large");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let store = device.open();
    let large = vec![0_u8; usize::try_from(MAX_BACKUP_BYTES + 1).expect("size")];
    match store.restore_backup(&large) {
        Err(StoreError::Backup(detail)) => assert!(detail.contains("larger than"), "{detail}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn playing_back_waits_for_an_evicted_log() {
    let folder = Folder::new("backup-wait");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    let files = Arc::new(FakeFiles::default());
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    let mut other = Writer::new(9);
    other.write(
        &*files,
        Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id: annotation_id(9),
            doc: Some(source.doc),
            base: None,
            data: Some(annotation_data(annotation_id(9), source.doc, None)),
        },
        NOV,
    );
    let path = log_path(other.device, "2026-11");
    files.set_state(&path, FileState::NotDownloaded);
    let restored = store.restore_backup(&source.backup).expect("restore");
    assert_eq!(restored.written, 0);
    assert_eq!(restored.waiting, vec![path]);
    assert_eq!(device.own_lines(), 0);
}

#[test]
fn an_anchor_deleted_for_good_after_the_backup_stays_gone() {
    let folder = Folder::new("backup-purged-later");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    let (annotation, anchor) = source.live[0];
    source
        .store
        .purge(ObjectType::Annotation, annotation, Some(source.doc))
        .expect("purge");
    let restored = source
        .store
        .restore_backup(&source.backup)
        .expect("restore");
    assert_eq!(restored.written, 0, "{restored:?}");
    assert!(
        source
            .store
            .object(&ObjectType::Anchor, anchor)
            .expect("query")
            .is_none()
    );
}

#[test]
fn a_library_id_that_is_no_uuid_gets_no_backup() {
    let folder = Folder::new("backup-bad-id");
    let clock = Arc::new(ManualClock::new(NOV));
    let files = Arc::new(FakeFiles::default());
    files.put(
        crate::library::LIBRARY_FILE,
        b"{\"v\":1,\"id\":\"../../ausserhalb\"}\n",
    );
    let device = Device::new(&folder, "a", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    annotate(&store, crate::testing::lines::doc(), 1);
    let pass = store.refresh().expect("refresh");
    assert!(!pass.backup_written);
    assert!(
        matches!(pass.backup_error, Some(StoreError::Backup(_))),
        "{pass:?}"
    );
    // Without the check the path would lead from `a/backup/<day>/` up to `a/`.
    assert!(
        !folder
            .path()
            .join("a")
            .join("ausserhalb.jsonl.zst")
            .exists()
    );
    assert!(!device.backups.exists() || device.backups().is_empty());
}

#[test]
fn a_library_open_read_only_neither_backs_up_nor_plays_back() {
    let folder = Folder::new("backup-read-only");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    let files = Arc::new(FakeFiles::default());
    files.put(
        crate::library::LIBRARY_FILE,
        b"{\"v\":2,\"id\":\"01937b00-0000-7000-8000-00000000000c\"}\n",
    );
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    let mut other = Writer::new(9);
    other.write(
        &*files,
        Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id: annotation_id(9),
            doc: Some(source.doc),
            base: None,
            data: Some(annotation_data(annotation_id(9), source.doc, None)),
        },
        NOV,
    );
    assert!(!store.refresh().expect("refresh").backup_written);
    assert!(device.backups().is_empty());
    assert!(matches!(
        store.restore_backup(&source.backup),
        Err(StoreError::ReadOnly(2))
    ));
}

#[test]
fn playing_back_waits_for_the_library_json_of_the_local_state() {
    let folder = Folder::new("backup-other-library");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    let files = Arc::new(FakeFiles::default());
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    // The companion folder is lost while the library is open, and created again.
    files.put(
        crate::library::LIBRARY_FILE,
        b"{\"v\":1,\"id\":\"01937b00-0000-7000-8000-00000000000d\"}\n",
    );
    assert!(matches!(
        store.restore_backup(&source.backup),
        Err(StoreError::Backup(_))
    ));
    assert_eq!(device.own_lines(), 0);
}

#[test]
fn only_the_colors_of_the_library_of_the_backup_come_back() {
    let folder = Folder::new("backup-colors");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let store = device.open();
    colors(&store, &device.library());
    // Settings of a library created at the same time elsewhere, with a larger id.
    store
        .write(Change {
            op: Op::Put,
            t: ObjectType::Library,
            id: "urn:uuid:ffffffff-0000-7000-8000-000000000000"
                .parse()
                .expect("id"),
            doc: None,
            base: None,
            data: Some(object(json!({ "colors": [{ "color": "#000000" }] }))),
        })
        .expect("other");
    assert!(store.refresh().expect("refresh").backup_written);
    let backup = std::fs::read(&device.backups()[0].path).expect("backup");
    let target = Device::new(
        &folder,
        "b",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let restored = target.open().restore_backup(&backup).expect("restore");
    assert_eq!(
        restored.colors,
        Some(json!([{ "color": "#123456", "meaning": "Eigen" }]))
    );
}

#[test]
fn an_object_changed_after_the_loss_comes_back_with_the_change() {
    let folder = Folder::new("backup-incomplete");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    clock.set(NOV + DAY);
    let files = Arc::new(FakeFiles::default());
    // A device that still had the library open changes a note after the loss: only a
    // `patch` of the annotation is left.
    let (first, _) = source.live[0];
    let mut late = Writer::new(9);
    late.write(
        &*files,
        Change {
            op: Op::Patch,
            t: ObjectType::Annotation,
            id: first,
            doc: Some(source.doc),
            base: None,
            data: Some(object(json!({ "body": body("Nach dem Verlust") }))),
        },
        NOV + DAY - 1000,
    );
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    let before = store
        .object(&ObjectType::Annotation, first)
        .expect("query")
        .expect("incomplete");
    assert_eq!(before.status(), ObjectStatus::Incomplete);
    let restored = store.restore_backup(&source.backup).expect("restore");
    assert_eq!(restored.written, 7, "{restored:?}");
    let after = store
        .object(&ObjectType::Annotation, first)
        .expect("query")
        .expect("live");
    assert_eq!(after.status(), ObjectStatus::Live);
    let fields = after.fields().expect("fields");
    assert_eq!(fields.get("body"), Some(&body("Nach dem Verlust")));
    assert_eq!(fields.get("aa:tags"), Some(&json!(["klausur"])));
    assert_eq!(store.annotations(source.doc).expect("annotations").len(), 2);
}

/// A change of annotation `id` of `doc` by `writer` at `millis`.
fn late(
    writer: &mut Writer,
    files: &FakeFiles,
    op: Op,
    id: ObjectId,
    doc: ObjectId,
    data: Value,
    millis: u64,
) -> annotate_model::LogLine {
    writer.write(
        files,
        Change {
            op,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base: None,
            data: Some(object(data)),
        },
        millis,
    )
}

#[test]
fn completing_keeps_removals_after_the_loss_and_the_trash() {
    let folder = Folder::new("backup-complete-removals");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    clock.set(NOV + DAY);
    let files = Arc::new(FakeFiles::default());
    let (first, _) = source.live[0];
    let mut writer = Writer::new(9);
    let at = NOV + DAY - 10_000;
    // After the loss: the note removed, the tag of the backup removed, a new one added,
    // and a change to the annotation that lay in the trash.
    late(
        &mut writer,
        &files,
        Op::Patch,
        first,
        source.doc,
        json!({ "body": null }),
        at,
    );
    let before = source
        .store
        .object(&ObjectType::Annotation, first)
        .expect("query")
        .expect("annotation");
    late(
        &mut writer,
        &files,
        Op::Remove,
        first,
        source.doc,
        json!({ "value": "klausur", "adds": before.tag_adds("klausur") }),
        at + 1,
    );
    late(
        &mut writer,
        &files,
        Op::Add,
        first,
        source.doc,
        json!({ "value": "neu" }),
        at + 2,
    );
    late(
        &mut writer,
        &files,
        Op::Patch,
        source.trashed.0,
        source.doc,
        json!({ "aa:style": { "kind": "underline", "color": "#ff453a" } }),
        at + 3,
    );
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    let restored = store.restore_backup(&source.backup).expect("restore");
    assert_eq!(restored.written, 7, "{restored:?}");
    let after = store
        .object(&ObjectType::Annotation, first)
        .expect("query")
        .expect("annotation");
    assert_eq!(after.status(), ObjectStatus::Live);
    let fields = after.fields().expect("fields");
    assert_eq!(fields.get("body"), None);
    assert_eq!(after.tags(), ["neu"]);
    let trashed = store
        .object(&ObjectType::Annotation, source.trashed.0)
        .expect("query")
        .expect("trashed");
    assert!(matches!(trashed.status(), ObjectStatus::Deleted { .. }));
    assert_eq!(
        trashed.fields().expect("fields").get("aa:style"),
        Some(&json!({ "kind": "underline", "color": "#ff453a" }))
    );
}

#[test]
fn an_object_without_put_comes_back_as_a_patch() {
    let folder = Folder::new("backup-patch-only");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let store = device.open();
    let doc = store.register(&facts("a.pdf")).expect("doc");
    let only = annotation_id(8);
    store
        .write(Change {
            op: Op::Patch,
            t: ObjectType::Annotation,
            id: only,
            doc: Some(doc),
            base: None,
            data: Some(object(json!({ "body": body("Nur ein Patch") }))),
        })
        .expect("patch");
    assert!(store.refresh().expect("refresh").backup_written);
    let backup = std::fs::read(&device.backups()[0].path).expect("backup");
    let target = Device::new(
        &folder,
        "b",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let target_store = target.open();
    let restored = target_store.restore_backup(&backup).expect("restore");
    assert_eq!(restored.written, 2, "{restored:?}");
    let state = target_store
        .object(&ObjectType::Annotation, only)
        .expect("query")
        .expect("incomplete");
    assert_eq!(state.status(), ObjectStatus::Incomplete);
    assert!(state.put_time().is_none());
    assert_eq!(
        state.fields().expect("fields").get("body"),
        Some(&body("Nur ein Patch"))
    );
}

#[test]
fn a_backup_of_another_format_version_is_refused() {
    let folder = Folder::new("backup-format");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let store = device.open();
    let newer = SnapshotWriter::new(&Header {
        v: SNAPSHOT_FORMAT + 1,
        library: device.library(),
        device: device.identity.id(),
        schema: STATE_SCHEMA,
        written: NOV,
        logs: Vec::new(),
    })
    .expect("writer")
    .finish()
    .expect("finish");
    assert!(matches!(
        store.restore_backup(&newer),
        Err(StoreError::Backup(_))
    ));
    assert_eq!(device.own_lines(), 0);
}

#[test]
fn playing_back_waits_for_a_line_in_transfer() {
    let folder = Folder::new("backup-transfer");
    let clock = Arc::new(ManualClock::new(NOV));
    let source = source(&folder, &clock);
    let files = Arc::new(FakeFiles::default());
    let device = Device::new(&folder, "b", Arc::clone(&files), Arc::clone(&clock));
    let store = device.open();
    // Half a line of another device, not yet transferred to the end.
    let path = log_path(crate::testing::lines::device(9), "2026-11");
    files.put(&path, b"{\"v\":1,\"seq\":1,\"op\":\"put\"");
    let restored = store.restore_backup(&source.backup).expect("restore");
    assert_eq!(restored.written, 0);
    assert_eq!(restored.waiting, vec![path]);
    assert_eq!(device.own_lines(), 0);
}

#[test]
fn each_pass_keeps_the_latest_backups_over_gaps() {
    let folder = Folder::new("backup-gaps");
    let clock = Arc::new(ManualClock::new(NOV));
    let device = Device::new(
        &folder,
        "a",
        Arc::new(FakeFiles::default()),
        Arc::clone(&clock),
    );
    let store = device.open();
    let library = device.library();
    // Fifteen older backups on days with gaps between them.
    for n in 0..15_u32 {
        let date = format!("2026-{:02}-{:02}", 1 + n / 2, 1 + (n % 2) * 14);
        crate::backup::write_file(
            &crate::backup::backup_path(&device.backups, &date, &library),
            b"alt",
        )
        .expect("old");
    }
    annotate(&store, crate::testing::lines::doc(), 1);
    assert!(store.refresh().expect("refresh").backup_written);
    let dates: Vec<String> = device
        .backups()
        .into_iter()
        .map(|entry| entry.date)
        .collect();
    assert_eq!(dates.len(), BACKUP_KEEP);
    assert_eq!(dates.first().map(String::as_str), Some("2026-11-20"));
    // The latest 13 old ones stay, the two oldest go.
    assert_eq!(dates.last().map(String::as_str), Some("2026-02-01"));
    assert!(!device.backups.join("2026-01-01").exists());
    assert!(!device.backups.join("2026-01-15").exists());
}
