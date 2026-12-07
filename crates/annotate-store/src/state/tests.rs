use std::fs;

use annotate_model::Anchor;
use serde_json::json;

use super::*;
use crate::clock::month_of;
use crate::files::{FileEntry, LOG_FOLDER};
use crate::log::{Change, log_path};
use crate::testing::lines::{
    DOC, OTHER_DOC, SHA, SHA2, Writer, anchor_data, annotation, annotation_data, body, change,
    device, doc, id, object,
};
use crate::testing::{FakeFiles, Folder};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const LIB: &str = "01937b00-0000-7000-8000-0000000000aa";

pub(crate) type Row = (
    String,
    String,
    Option<String>,
    String,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<ObjectState>,
);

/// Every row of the local state, ordered, with the state read back.
pub(crate) fn rows(state: &LocalState) -> Vec<Row> {
    let mut stmt = state
        .conn
        .prepare(
            "SELECT t, id, doc, status, deleted_ms, parent, pdf_nm, state FROM objects
             ORDER BY t, id",
        )
        .expect("prepare");
    stmt.query_map([], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
            row.get(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })
    .expect("query")
    .map(|row| {
        let (t, id, doc, status, deleted, parent, nm, state) = row.expect("row");
        let state = state.map(|text| parse_state(&text).expect("state"));
        (t, id, doc, status, deleted, parent, nm, state)
    })
    .collect()
}

pub(super) fn positions(state: &LocalState) -> Vec<(String, i64)> {
    let mut stmt = state
        .conn
        .prepare("SELECT path, offset FROM logs ORDER BY path")
        .expect("prepare");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query")
        .map(|row| row.expect("row"))
        .collect()
}

fn status_of(state: &LocalState, t: &ObjectType, id: ObjectId) -> Option<String> {
    stored_status(&state.conn, t.as_str(), &id.to_string()).expect("status")
}

fn file_len(files: &FakeFiles, path: &str) -> i64 {
    i64::try_from(files.content(path).len()).expect("len")
}

/// Lines of two devices with every kind of change: put, note versions on both devices,
/// tags added and removed, anchors, trash and restore, purge with an anchor that another
/// device computes later, and a change of another type.
pub(super) fn library() -> FakeFiles {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let mut mac = Writer::new(2);
    let (a, b, c) = (annotation(1), annotation(2), annotation(3));
    let put = |n: ObjectId, nm| {
        change(
            Op::Put,
            ObjectType::Annotation,
            n,
            Some(annotation_data(n, doc(), nm)),
        )
    };
    ipad.write(&files, put(a, Some("nm-1")), NOV);
    mac.write(&files, put(b, None), NOV + 1);
    mac.write(&files, put(c, None), NOV + 2);

    let note = |text: &str| {
        let mut note = change(
            Op::Patch,
            ObjectType::Annotation,
            a,
            Some(object(json!({ "body": body(text) }))),
        );
        note.base = Some(Vec::new());
        note
    };
    ipad.write(&files, note("Erste"), NOV + 10);
    mac.write(&files, note("Zweite"), NOV + 11);

    let tag = |op, data| change(op, ObjectType::Annotation, a, Some(object(data)));
    ipad.write(
        &files,
        tag(Op::Add, json!({ "value": "wichtig" })),
        NOV + 12,
    );
    let added = mac.write(&files, tag(Op::Add, json!({ "value": "frage" })), NOV + 13);
    mac.write(
        &files,
        tag(Op::Remove, json!({ "value": "frage", "adds": [added.hlc] })),
        NOV + 14,
    );

    let anchor = |annotation, sha| {
        let (anchor, data) = anchor_data(annotation, sha);
        change(Op::Put, ObjectType::Anchor, anchor, Some(data))
    };
    ipad.write(&files, anchor(a, SHA), NOV + 15);
    mac.write(&files, anchor(c, SHA), NOV + 16);

    let bare = |op, n| change(op, ObjectType::Annotation, n, None);
    ipad.write(&files, bare(Op::Del, b), NOV + 20);
    mac.write(&files, bare(Op::Restore, b), NOV + 21);
    ipad.write(&files, bare(Op::Del, b), NOV + 22);
    ipad.write(&files, bare(Op::Del, c), NOV + 30);
    ipad.write(&files, bare(Op::Purge, c), NOV + 31);
    // The Mac anchors the purged annotation in a new file version, before it has read
    // the purge.
    mac.write(&files, anchor(c, SHA2), NOV + 32);

    mac.write(
        &files,
        change(
            Op::Patch,
            ObjectType::Device,
            device(2).to_urn(),
            Some(object(json!({ "name": "Mac" }))),
        ),
        NOV + 40,
    );
    files
}

const LIBRARY_LINES: usize = 17;

/// The library with the logs listed in the opposite order.
struct Reversed<'a>(&'a FakeFiles);

impl LibraryFiles for Reversed<'_> {
    fn list(&self) -> Result<Vec<FileEntry>, FileError> {
        let mut entries = self.0.list()?;
        entries.reverse();
        Ok(entries)
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        self.0.read_from(path, offset)
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.0.append(path, data)
    }

    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        self.0.create_new(path, data)
    }

    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.0.replace(path, data)
    }

    fn remove(&self, path: &str) -> Result<bool, FileError> {
        self.0.remove(path)
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        self.0.start_download(path)
    }
}

fn open(folder: &Folder) -> LocalState {
    LocalState::open(folder.path(), Some(LIB)).expect("open")
}

#[test]
fn the_state_of_a_library_with_two_devices() {
    let files = library();
    let folder = Folder::new("state-two-devices");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!(refreshed.lines, LIBRARY_LINES);
    assert_eq!(refreshed.latest.len(), 2);
    assert_eq!(refreshed.latest[&device(1)].millis, NOV + 31);
    assert_eq!(refreshed.latest[&device(2)].millis, NOV + 40);

    let (a, b, c) = (annotation(1), annotation(2), annotation(3));
    let live = state.annotations(doc()).expect("annotations");
    assert_eq!(live.iter().map(ObjectState::id).collect::<Vec<_>>(), [a]);
    let first = &live[0];
    assert_eq!(first.tags(), ["wichtig"]);
    assert_eq!(first.other_versions().len(), 1);
    assert_eq!(
        state
            .find_by_pdf_nm(doc(), "nm-1")
            .expect("nm")
            .iter()
            .map(ObjectState::id)
            .collect::<Vec<_>>(),
        [a]
    );

    let anchors = state.anchors(doc()).expect("anchors");
    assert_eq!(
        anchors.iter().map(ObjectState::id).collect::<Vec<_>>(),
        [Anchor::id_for(a, SHA)]
    );
    // Both anchors of the purged annotation are gone, also the one written later.
    for sha in [SHA, SHA2] {
        let anchor = Anchor::id_for(c, sha);
        assert_eq!(
            state.object(&ObjectType::Anchor, anchor).expect("anchor"),
            None
        );
        assert_eq!(
            status_of(&state, &ObjectType::Anchor, anchor).as_deref(),
            Some(PURGED)
        );
    }
    let tombstone = state
        .object(&ObjectType::Annotation, c)
        .expect("c")
        .expect("tombstone");
    assert!(matches!(tombstone.status(), ObjectStatus::Purged { at } if at.millis == NOV + 31));

    let trash = state.trash(None).expect("trash");
    assert_eq!(trash.len(), 1);
    assert_eq!((trash[0].id, trash[0].since.millis), (b, NOV + 22));
    assert_eq!(trash[0].doc, Some(doc()));
    assert!(
        state
            .object(&ObjectType::Device, device(2).to_urn())
            .expect("device")
            .is_some()
    );
}

#[test]
fn a_deleted_cache_is_built_again_identically() {
    let files = library();
    let folder = Folder::new("state-rebuild");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    let expected = (rows(&state), positions(&state));
    assert_eq!(expected.0.len(), 7);
    assert_eq!(expected.1.len(), 2);
    drop(state);

    for reversed in [false, true] {
        fs::remove_dir_all(folder.path()).expect("delete the cache");
        let mut state = open(&folder);
        assert!(rows(&state).is_empty());
        let refreshed = if reversed {
            state.refresh(&Reversed(&files), None, NOV)
        } else {
            state.refresh(&files, None, NOV)
        }
        .expect("refresh");
        assert_eq!(refreshed.lines, LIBRARY_LINES);
        assert_eq!((rows(&state), positions(&state)), expected, "{reversed}");
    }
}

#[test]
fn reopening_reads_only_new_lines() {
    let files = library();
    let folder = Folder::new("state-reopen");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    drop(state);
    let mut state = open(&folder);
    assert_eq!(rows(&state).len(), 7);
    assert_eq!(state.refresh(&files, None, NOV).expect("again").lines, 0);
    Writer {
        device: device(2),
        seq: 12,
    }
    .write(
        &files,
        change(Op::Restore, ObjectType::Annotation, annotation(2), None),
        NOV + 50,
    );
    let refreshed = state.refresh(&files, None, NOV).expect("new line");
    assert_eq!((refreshed.lines, refreshed.changed), (1, 1));
    assert_eq!(state.annotations(doc()).expect("live").len(), 2);
}

#[test]
fn another_library_version_or_file_builds_the_cache_again() {
    let files = library();
    let folder = Folder::new("state-mismatch");
    let path = folder.path().join(STATE_FILE);
    let filled = |library: Option<&str>| {
        let mut state = LocalState::open(folder.path(), library).expect("open");
        state.refresh(&files, None, NOV).expect("refresh");
        assert_eq!(rows(&state).len(), 7);
    };
    let empty = |library: Option<&str>| {
        let state = LocalState::open(folder.path(), library).expect("open");
        assert!(rows(&state).is_empty());
        assert!(positions(&state).is_empty());
    };

    filled(Some(LIB));
    empty(Some("01937b00-0000-7000-8000-0000000000bb"));
    filled(None);
    empty(Some(LIB));
    filled(Some(LIB));
    empty(None);

    filled(Some(LIB));
    {
        let conn = Connection::open(&path).expect("raw");
        conn.pragma_update(None, "user_version", STATE_SCHEMA + 1)
            .expect("version");
    }
    empty(Some(LIB));

    filled(Some(LIB));
    {
        let conn = Connection::open(&path).expect("raw");
        conn.execute_batch("DROP TABLE objects").expect("drop");
    }
    empty(Some(LIB));

    filled(Some(LIB));
    fs::write(
        &path,
        b"kein SQLite, nur Text, der lang genug fuer einen Kopf ist",
    )
    .expect("garbage");
    empty(Some(LIB));
}

/// A local state built again for another library keeps the id before it, also across a
/// rebuild for a new version of the tables; the first id has none (#255).
#[test]
fn a_state_built_for_another_library_keeps_the_one_before() {
    let folder = Folder::new("state-previous");
    let path = folder.path().join(STATE_FILE);
    let other = "01937b00-0000-7000-8000-0000000000bb";
    let previous = |library: Option<&str>| {
        LocalState::open(folder.path(), library)
            .expect("open")
            .previous_library()
            .expect("read")
    };
    assert_eq!(previous(Some(LIB)), None);
    assert_eq!(previous(Some(LIB)), None, "same library, no rebuild");
    assert_eq!(previous(Some(other)), Some(LIB.to_owned()));
    {
        let conn = Connection::open(&path).expect("raw");
        conn.pragma_update(None, "user_version", STATE_SCHEMA + 1)
            .expect("version");
    }
    assert_eq!(
        previous(Some(other)),
        Some(LIB.to_owned()),
        "kept across a new schema"
    );
    assert_eq!(previous(None), Some(other.to_owned()));
    // Back to that id: the one before would be itself, so none is kept.
    assert_eq!(previous(Some(other)), None);
}

#[cfg(unix)]
#[test]
fn a_cache_folder_without_write_access_is_an_error() {
    use std::os::unix::fs::PermissionsExt;

    let folder = Folder::new("state-read-only");
    fs::create_dir_all(folder.path()).expect("folder");
    fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o500)).expect("chmod");
    // As root (in a container) the rights do not hold; nothing to test then.
    if fs::write(folder.path().join("probe"), b"").is_ok() {
        return;
    }
    let result = LocalState::open(folder.path(), Some(LIB));
    fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700)).expect("chmod back");
    assert!(matches!(result, Err(StoreError::Cache(_))), "{result:?}");
}

#[test]
fn a_half_line_is_read_once_it_is_complete() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    ipad.write(
        &files,
        change(
            Op::Put,
            ObjectType::Annotation,
            a,
            Some(annotation_data(a, doc(), None)),
        ),
        NOV,
    );
    let path = log_path(device(1), &month_of(NOV));
    let first = file_len(&files, &path);
    let del = ipad
        .line(change(Op::Del, ObjectType::Annotation, a, None), NOV + 1)
        .encode();
    let (head, tail) = del.split_at(40);
    files.add(&path, head.as_bytes());

    let folder = Folder::new("state-half");
    let mut state = open(&folder);
    assert_eq!(state.refresh(&files, None, NOV).expect("refresh").lines, 1);
    assert_eq!(positions(&state), [(path.clone(), first)]);

    files.add(&path, format!("{tail}\n").as_bytes());
    assert_eq!(state.refresh(&files, None, NOV).expect("complete").lines, 1);
    assert_eq!(state.trash(None).expect("trash").len(), 1);
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
}

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;

fn put(n: ObjectId) -> Change {
    change(
        Op::Put,
        ObjectType::Annotation,
        n,
        Some(annotation_data(n, doc(), None)),
    )
}

fn del(n: ObjectId) -> Change {
    change(Op::Del, ObjectType::Annotation, n, None)
}

/// Path, position and reason of every line in quarantine, by path and position.
fn quarantine_of(state: &LocalState) -> Vec<(String, i64, QuarantineReason)> {
    let mut entries: Vec<_> = state
        .quarantine()
        .expect("quarantine")
        .into_iter()
        .map(|entry| {
            (
                entry.path,
                i64::try_from(entry.offset).expect("offset"),
                entry.reason,
            )
        })
        .collect();
    entries.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    entries
}

/// A line of `writer` whose checksum no longer fits, as a sync service may leave it.
fn broken(writer: &mut Writer, change: Change, millis: u64) -> String {
    writer
        .line(change, millis)
        .encode()
        .replace("\"del\"", "\"Del\"")
}

#[test]
fn a_broken_line_before_a_gap_is_damaged_and_reading_goes_on() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let before = file_len(&files, &path);
    // The line with seq 2 is broken for good: the next line has seq 3.
    let line = broken(&mut ipad, del(a), NOV + 1);
    files.add(&path, format!("{line}\n").as_bytes());
    ipad.write(&files, del(a), NOV + 2);

    let folder = Folder::new("state-damaged");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!((refreshed.lines, refreshed.quarantined), (2, 1));
    assert!(refreshed.waiting.is_empty());
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), before, QuarantineReason::Damaged)]
    );
    assert_eq!(state.trash(None).expect("trash").len(), 1);
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
    let entry = &state.quarantine().expect("quarantine")[0];
    assert_eq!(entry.since, NOV);
    assert_eq!(state.refresh(&files, None, NOV).expect("again").lines, 0);
}

#[test]
fn new_quarantine_lists_what_this_pass_put_there() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let before = file_len(&files, &path);
    let line = broken(&mut ipad, del(a), NOV + 1);
    files.add(&path, format!("{line}\n").as_bytes());
    ipad.write(&files, del(a), NOV + 2);

    let folder = Folder::new("state-new-quarantine");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!(
        refreshed.new_quarantine,
        [QuarantineEntry {
            path: path.clone(),
            offset: u64::try_from(before).expect("offset"),
            reason: QuarantineReason::Damaged,
            since: NOV,
        }]
    );
    // Known lines are not new again.
    let again = state.refresh(&files, None, NOV + 1).expect("again");
    assert!(again.new_quarantine.is_empty());
}

#[test]
fn positions_know_the_first_number_and_the_latest_time() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.seq = 6;
    ipad.write(&files, put(annotation(1)), NOV + 5);
    ipad.write(&files, put(annotation(2)), NOV + 3);
    let folder = Folder::new("state-first-latest");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV + 10).expect("refresh");
    let known = state.log_positions().expect("positions");
    assert_eq!(known.len(), 1);
    assert_eq!(
        (known[0].first_seq, known[0].last_seq, known[0].latest),
        (Some(7), Some(8), Some(NOV + 5))
    );
    // Reading on keeps the first number and moves the time.
    ipad.write(&files, put(annotation(3)), NOV + 9);
    state.refresh(&files, None, NOV + 10).expect("refresh");
    let known = state.log_positions().expect("positions");
    assert_eq!(
        (known[0].first_seq, known[0].last_seq, known[0].latest),
        (Some(7), Some(9), Some(NOV + 9))
    );
    // A shorter version with other lines is read from the start, the values with it.
    let mut other = Writer::new(1);
    other.seq = 2;
    files.put(&path, b"");
    other.write(&files, put(annotation(4)), NOV + 1);
    state.refresh(&files, None, NOV + 10).expect("refresh");
    let known = state.log_positions().expect("positions");
    assert_eq!(
        (known[0].first_seq, known[0].last_seq, known[0].latest),
        (Some(3), Some(3), Some(NOV + 1))
    );
}

#[test]
fn a_piece_of_a_crash_in_a_foreign_log_is_a_rest() {
    let files = FakeFiles::default();
    let mut own = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    own.write(&files, put(a), NOV);
    // A write broke off after 30 bytes; the store closed the piece with a line end and
    // wrote the line again with the same number.
    let path = log_path(device(1), &month_of(NOV));
    let piece = own.line(put(b), NOV + 1).encode();
    files.add(&path, format!("{}\n", &piece[..30]).as_bytes());
    let at = file_len(&files, &path) - 31;
    own.seq -= 1;
    own.write(&files, put(b), NOV + 2);

    let folder = Folder::new("state-rest");
    let mut state = open(&folder);
    let refreshed = state
        .refresh(&files, Some(device(2)), NOV)
        .expect("refresh");
    assert_eq!(refreshed.lines, 2);
    assert_eq!(state.annotations(doc()).expect("live").len(), 2);
    assert_eq!(quarantine_of(&state), [(path, at, QuarantineReason::Rest)]);
}

#[test]
fn a_broken_last_line_waits_a_day() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let at = file_len(&files, &path);
    let line = broken(&mut ipad, del(a), NOV + 1);
    files.add(&path, format!("{line}\n").as_bytes());

    let folder = Folder::new("state-wait");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!(refreshed.lines, 1);
    assert_eq!(refreshed.waiting, vec![path.clone()]);
    assert!(quarantine_of(&state).is_empty());
    assert_eq!(positions(&state), [(path.clone(), at)]);

    // A day from the first look, not from the last one.
    let refreshed = state.refresh(&files, None, NOV + DAY - 1).expect("later");
    assert_eq!(refreshed.waiting, vec![path.clone()]);
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("a day");
    assert!(refreshed.waiting.is_empty());
    assert_eq!(refreshed.quarantined, 1);
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Damaged)]
    );
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);

    // The lines behind it are read.
    ipad.write(&files, del(a), NOV + DAY);
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("behind");
    assert_eq!((refreshed.lines, refreshed.quarantined), (1, 0));
    assert_eq!(state.trash(None).expect("trash").len(), 1);
}

#[test]
fn a_broken_last_line_is_read_once_the_sync_service_brings_it_whole() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let whole = files.content(&path);
    let line = ipad.line(del(a), NOV + 1).encode();
    files.add(
        &path,
        format!("{}\n", line.replace("\"del\"", "\"Del\"")).as_bytes(),
    );

    let folder = Folder::new("state-wait-whole");
    let mut state = open(&folder);
    assert_eq!(
        state
            .refresh(&files, None, NOV)
            .expect("refresh")
            .waiting
            .len(),
        1
    );
    files.put(&path, format!("{whole}{line}\n").as_bytes());
    let refreshed = state.refresh(&files, None, NOV + HOUR).expect("whole");
    assert_eq!((refreshed.lines, refreshed.waiting.len()), (1, 0));
    assert_eq!(state.trash(None).expect("trash").len(), 1);
    assert!(quarantine_of(&state).is_empty());
}

#[test]
fn a_piece_without_a_line_end_goes_into_quarantine_and_out_again_when_complete() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let at = file_len(&files, &path);
    let line = ipad.line(del(a), NOV + 1).encode();
    let (head, tail) = line.split_at(40);
    files.add(&path, head.as_bytes());

    let folder = Folder::new("state-piece");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!(refreshed.waiting, vec![path.clone()]);
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("a day");
    assert!(refreshed.waiting.is_empty());
    assert_eq!(refreshed.quarantined, 1);
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Damaged)]
    );
    // The position stays in front of the piece.
    assert_eq!(positions(&state), [(path.clone(), at)]);
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("again");
    assert_eq!((refreshed.quarantined, refreshed.waiting.len()), (0, 0));

    // It grows, still without a line end: one entry for the place.
    files.add(&path, &tail.as_bytes()[..5]);
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("grown");
    assert_eq!((refreshed.quarantined, refreshed.waiting.len()), (1, 0));
    assert_eq!(quarantine_of(&state).len(), 1);

    files.add(&path, format!("{}\n", &tail[5..]).as_bytes());
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("complete");
    assert_eq!(refreshed.lines, 1);
    assert!(quarantine_of(&state).is_empty());
    assert_eq!(state.trash(None).expect("trash").len(), 1);
}

#[test]
fn a_crash_piece_in_quarantine_becomes_a_rest_once_the_device_writes_on() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let at = file_len(&files, &path);
    // The iPad crashed in the middle of a line and stays away for two days.
    let line = ipad.line(put(b), NOV + 1).encode();
    files.add(&path, &line.as_bytes()[..30]);
    let folder = Folder::new("state-crash-rest");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    state.refresh(&files, None, NOV + DAY).expect("a day");
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Damaged)]
    );

    // Back again, it closes the piece on opening; the entry stays as it is.
    files.add(&path, b"\n");
    let refreshed = state.refresh(&files, None, NOV + 2 * DAY).expect("closed");
    assert_eq!((refreshed.lines, refreshed.quarantined), (0, 0));
    assert!(refreshed.waiting.is_empty());
    assert_eq!(state.quarantine().expect("quarantine")[0].since, NOV + DAY);

    // With its next change it writes the line again with the same number: nothing is
    // missing, the piece was the rest of the crash.
    ipad.seq -= 1;
    ipad.write(&files, put(b), NOV + 2 * DAY);
    let refreshed = state.refresh(&files, None, NOV + 2 * DAY).expect("back");
    assert_eq!((refreshed.lines, refreshed.quarantined), (1, 0));
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Rest)]
    );
    assert_eq!(state.annotations(doc()).expect("live").len(), 2);
}

#[test]
fn a_crash_piece_closed_and_continued_in_one_go_is_a_rest() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let at = file_len(&files, &path);
    let line = ipad.line(put(b), NOV + 1).encode();
    files.add(&path, &line.as_bytes()[..30]);
    let folder = Folder::new("state-crash-rest-at-once");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    state.refresh(&files, None, NOV + DAY).expect("a day");

    files.add(&path, b"\n");
    ipad.seq -= 1;
    ipad.write(&files, put(b), NOV + 2 * DAY);
    let refreshed = state.refresh(&files, None, NOV + 2 * DAY).expect("back");
    assert_eq!((refreshed.lines, refreshed.quarantined), (1, 0));
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Rest)]
    );
}

#[test]
fn a_whole_line_without_its_line_end_is_read_once_the_end_comes() {
    // Once with a time near the clock, once with a time far ahead.
    for ahead in [0, 3 * DAY] {
        let files = FakeFiles::default();
        let mut ipad = Writer::new(1);
        let a = annotation(1);
        let path = log_path(device(1), &month_of(NOV));
        ipad.write(&files, put(a), NOV);
        let at = file_len(&files, &path);
        // The iPad crashed right before the line end and stays away for days.
        let line = ipad.line(del(a), NOV + 1 + ahead).encode();
        files.add(&path, line.as_bytes());
        let folder = Folder::new("state-whole-line");
        let mut state = open(&folder);
        state.refresh(&files, None, NOV).expect("refresh");
        state.refresh(&files, None, NOV + DAY).expect("a day");
        assert_eq!(
            quarantine_of(&state),
            [(path.clone(), at, QuarantineReason::Damaged)]
        );

        files.add(&path, b"\n");
        state
            .refresh(&files, None, NOV + 2 * DAY)
            .expect("line end");
        if ahead == 0 {
            assert!(quarantine_of(&state).is_empty());
            assert_eq!(state.trash(None).expect("trash").len(), 1);
        } else {
            assert_eq!(
                quarantine_of(&state),
                [(path.clone(), at, QuarantineReason::Future)]
            );
            assert!(state.trash(None).expect("trash").is_empty());
            state.refresh(&files, None, NOV + 3 * DAY).expect("due");
            assert!(quarantine_of(&state).is_empty());
            assert_eq!(state.trash(None).expect("trash").len(), 1);
        }
    }
}

#[test]
fn a_line_far_ahead_takes_over_the_entry_of_its_piece_in_another_log() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    // The log lacks the line end of a line far ahead; after a day the piece is damaged.
    let line = ipad.line(del(a), NOV + 3 * DAY).encode();
    let whole = files.content(&path);
    files.add(&path, line.as_bytes());
    let folder = Folder::new("state-take-over");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    state.refresh(&files, None, NOV + DAY).expect("a day");
    assert_eq!(quarantine_of(&state).len(), 1);

    // A conflict copy holds the same line whole: it waits for its time instead.
    let copy = format!("{LOG_FOLDER}{}/2026-11 (Konflikt).jsonl", device(1));
    files.put(&copy, format!("{whole}{line}\n").as_bytes());
    state.refresh(&files, None, NOV + DAY).expect("copy");
    let at = i64::try_from(whole.len()).expect("len");
    assert_eq!(
        quarantine_of(&state),
        [(copy.clone(), at, QuarantineReason::Future)]
    );
    state.refresh(&files, None, NOV + 2 * DAY).expect("due");
    assert_eq!(state.trash(None).expect("trash").len(), 1);
    // The piece in the log itself still lacks its line end and is listed again.
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Damaged)]
    );
}

#[test]
fn only_the_last_line_waits() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let mut starts = Vec::new();
    for n in 0..3 {
        starts.push(file_len(&files, &path));
        let line = broken(&mut ipad, del(a), NOV + 1 + n);
        files.add(&path, format!("{line}\n").as_bytes());
    }
    // And a piece without a line end behind them.
    let piece = file_len(&files, &path);
    files.add(&path, b"{\"v\":1,\"seq\":5");

    let folder = Folder::new("state-last-waits");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    // The first two lines have a line behind them; the third is the last one.
    assert_eq!(refreshed.quarantined, 2);
    assert_eq!(refreshed.waiting, vec![path.clone()]);
    assert_eq!(positions(&state), [(path.clone(), starts[2])]);

    // After a day the last line goes into quarantine; the piece behind it may be a line
    // in transfer and waits a day of its own.
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("a day");
    assert_eq!(refreshed.waiting, vec![path.clone()]);
    assert_eq!(refreshed.quarantined, 1);
    let refreshed = state
        .refresh(&files, None, NOV + 2 * DAY)
        .expect("two days");
    assert!(refreshed.waiting.is_empty());
    assert_eq!(refreshed.quarantined, 1);
    assert_eq!(
        quarantine_of(&state),
        [
            (path.clone(), starts[0], QuarantineReason::Damaged),
            (path.clone(), starts[1], QuarantineReason::Damaged),
            (path.clone(), starts[2], QuarantineReason::Damaged),
            (path.clone(), piece, QuarantineReason::Damaged),
        ]
    );
    assert_eq!(positions(&state), [(path.clone(), piece)]);
}

#[test]
fn waiting_starts_again_when_the_piece_is_gone() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let whole = files.content(&path);
    files.add(&path, b"{\"v\":1,\"seq\":2");
    let folder = Folder::new("state-wait-gone");
    let mut state = open(&folder);
    assert_eq!(
        state
            .refresh(&files, None, NOV)
            .expect("refresh")
            .waiting
            .len(),
        1
    );

    // The sync service brings the older version that ends before the piece.
    files.put(&path, whole.as_bytes());
    assert!(
        state
            .refresh(&files, None, NOV + HOUR)
            .expect("older")
            .waiting
            .is_empty()
    );

    // Days later a new line is in transfer at the same place: it waits a day of its own.
    let line = ipad.line(put(b), NOV + 3 * DAY).encode();
    files.add(&path, &line.as_bytes()[..30]);
    let refreshed = state
        .refresh(&files, None, NOV + 3 * DAY)
        .expect("new piece");
    assert_eq!(refreshed.waiting, vec![path.clone()]);
    assert_eq!(refreshed.quarantined, 0);
}

#[test]
fn lines_against_the_format_go_into_quarantine() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let first = file_len(&files, &path);
    // The checksum fits, but `seq` 0 is against the format.
    let mut line = ipad.line(del(a), NOV + 1);
    line.seq = 0;
    files.add(&path, format!("{}\n", line.encode()).as_bytes());
    let second = file_len(&files, &path);
    // A broken line right behind it: its number is unknown, so it counts as damaged.
    let line = broken(&mut ipad, del(a), NOV + 2);
    files.add(&path, format!("{line}\n").as_bytes());
    ipad.write(&files, put(b), NOV + 3);

    let folder = Folder::new("state-format");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!((refreshed.lines, refreshed.quarantined), (2, 2));
    assert_eq!(
        quarantine_of(&state),
        [
            (path.clone(), first, QuarantineReason::Format),
            (path.clone(), second, QuarantineReason::Damaged),
        ]
    );
    assert_eq!(state.annotations(doc()).expect("live").len(), 2);
}

#[test]
fn a_line_of_a_newer_version_waits_in_quarantine_for_the_app() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let at = file_len(&files, &path);
    let current = ipad.line(del(a), NOV + 1);
    let mut newer = current.clone();
    newer.v = annotate_model::FORMAT_VERSION + 1;
    files.add(&path, format!("{}\n", newer.encode()).as_bytes());
    ipad.write(&files, put(b), NOV + 2);

    let folder = Folder::new("state-newer");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!((refreshed.lines, refreshed.quarantined), (2, 1));
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Newer)]
    );
    assert!(state.trash(None).expect("trash").is_empty());
    assert_eq!(state.refresh(&files, None, NOV).expect("again").lines, 0);

    // An app that reads the version takes the line from the quarantine: here the stored
    // text is put back to the current version.
    state
        .conn
        .execute("UPDATE quarantine SET line = ?1", [current.encode()])
        .expect("newer app");
    let refreshed = state.refresh(&files, None, NOV).expect("newer app");
    assert_eq!(refreshed.lines, 1);
    assert!(quarantine_of(&state).is_empty());
    assert_eq!(state.trash(None).expect("trash").len(), 1);
}

#[test]
fn a_line_far_ahead_waits_in_quarantine_for_its_time() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let at = file_len(&files, &path);
    // The iPad clock stood two days ahead for one line.
    ipad.write(&files, del(a), NOV + 2 * DAY);
    ipad.write(&files, put(b), NOV + 2);

    let folder = Folder::new("state-future");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!((refreshed.lines, refreshed.quarantined), (2, 1));
    assert_eq!(refreshed.latest[&device(1)].millis, NOV + 2);
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), at, QuarantineReason::Future)]
    );
    assert!(state.trash(None).expect("trash").is_empty());
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);

    // A day ahead of the clock is near enough.
    let refreshed = state.refresh(&files, None, NOV + DAY - 1).expect("not yet");
    assert_eq!(refreshed.lines, 0);
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("due");
    assert_eq!(refreshed.lines, 1);
    assert_eq!(refreshed.latest[&device(1)].millis, NOV + 2 * DAY);
    assert!(quarantine_of(&state).is_empty());
    assert_eq!(state.trash(None).expect("trash").len(), 1);
}

#[test]
fn a_line_far_ahead_against_the_format_is_listed_once_due_except_an_own_one() {
    for own in [None, Some(device(1))] {
        let files = FakeFiles::default();
        let mut ipad = Writer::new(1);
        let a = annotation(1);
        let mut line = ipad.line(put(a), NOV + 2 * DAY);
        line.data = Some(object(json!({ "farbe": "gelb" })));
        let path = log_path(device(1), &month_of(NOV));
        files.add(&path, format!("{}\n", line.encode()).as_bytes());
        let folder = Folder::new("state-future-format");
        let mut state = open(&folder);
        state.refresh(&files, own, NOV).expect("refresh");
        assert_eq!(
            quarantine_of(&state),
            [(path.clone(), 0, QuarantineReason::Future)]
        );
        let refreshed = state.refresh(&files, own, NOV + DAY).expect("due");
        assert_eq!((refreshed.lines, refreshed.changed), (1, 0));
        let expected = if own.is_some() {
            Vec::new()
        } else {
            vec![(path.clone(), 0, QuarantineReason::Format)]
        };
        assert_eq!(quarantine_of(&state), expected);
    }
}

#[test]
fn a_shorter_log_does_not_wait_again_for_a_line_in_quarantine() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    let line = broken(&mut ipad, del(a), NOV + 1);
    files.add(&path, format!("{line}\n").as_bytes());
    let folder = Folder::new("state-shorter-quarantine");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    state.refresh(&files, None, NOV + DAY).expect("a day");
    ipad.write(&files, put(b), NOV + DAY);
    state.refresh(&files, None, NOV + DAY).expect("behind");
    assert_eq!(quarantine_of(&state).len(), 1);

    // The sync service brings an older version: up to the broken line.
    let content = files.content(&path);
    let shorter: String = content
        .lines()
        .take(2)
        .map(|line| format!("{line}\n"))
        .collect();
    files.put(&path, shorter.as_bytes());
    let refreshed = state.refresh(&files, None, NOV + DAY).expect("shorter");
    assert_eq!(refreshed.lines, 1);
    assert!(refreshed.waiting.is_empty());
    assert_eq!(refreshed.quarantined, 0);
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
}

#[test]
fn conflict_copies_are_read_also_of_the_own_log() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b, c) = (annotation(1), annotation(2), annotation(3));
    let path = log_path(device(1), &month_of(NOV));
    ipad.write(&files, put(a), NOV);
    // The sync service kept a version with another line as a copy of each log.
    let copy = format!("{LOG_FOLDER}{}/2026-11 (Konflikt).jsonl", device(1));
    let mut theirs = files.content(&path);
    theirs.push_str(&format!("{}\n", ipad.line(put(b), NOV + 1).encode()));
    files.put(&copy, theirs.as_bytes());

    let mut own = Writer::new(2);
    own.write(&files, put(c), NOV + 2);
    let own_copy = format!(
        "{LOG_FOLDER}{}/2026-11.sync-conflict-20261120-140705-ABCDEFG.jsonl",
        device(2)
    );
    let mut copied = files.content(&log_path(device(2), &month_of(NOV)));
    copied.push_str(&format!("{}\n", own.line(del(c), NOV + 3).encode()));
    // A piece at the end of the own copy waits like in a foreign log.
    copied.push_str("{\"v\":1");
    files.put(&own_copy, copied.as_bytes());
    // A hidden file of a sync service is no log.
    files.put(
        &format!("{LOG_FOLDER}{}/.2026-11.jsonl", device(1)),
        b"kein Log",
    );

    let folder = Folder::new("state-copies");
    let mut state = open(&folder);
    let refreshed = state
        .refresh(&files, Some(device(2)), NOV)
        .expect("refresh");
    // One line in each log, two in each copy.
    assert_eq!(refreshed.lines, 6);
    assert_eq!(refreshed.waiting, vec![own_copy.clone()]);
    assert_eq!(state.annotations(doc()).expect("live").len(), 2);
    assert_eq!(state.trash(None).expect("trash").len(), 1);
    // Nothing is written or deleted.
    assert!(files.exists(&copy));
    assert!(files.exists(&own_copy));
    assert_eq!(files.with(|fake| fake.appends), 2);
}

#[test]
fn an_evicted_log_is_asked_for_again_after_it_was_there() {
    let files = library();
    let path = log_path(device(2), &month_of(NOV));
    files.set_state(&path, FileState::NotDownloaded);
    let folder = Folder::new("state-evicted-again");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    state.refresh(&files, None, NOV).expect("asked once");
    assert_eq!(files.with(|fake| fake.downloads.len()), 1);
    files.set_state(&path, FileState::Local);
    state.refresh(&files, None, NOV).expect("there");
    files.set_state(&path, FileState::NotDownloaded);
    state.refresh(&files, None, NOV).expect("evicted again");
    state.refresh(&files, None, NOV).expect("asked again once");
    assert_eq!(files.with(|fake| fake.downloads.len()), 2);
}

#[test]
fn a_line_against_the_format_is_read_but_not_applied() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let mut line = ipad.line(
        change(
            Op::Put,
            ObjectType::Annotation,
            a,
            Some(annotation_data(a, doc(), None)),
        ),
        NOV,
    );
    line.data = Some(object(json!({ "farbe": "gelb" })));
    let path = log_path(device(1), &month_of(NOV));
    files.add(&path, format!("{}\n", line.encode()).as_bytes());

    let folder = Folder::new("state-against-format");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!((refreshed.lines, refreshed.changed), (1, 0));
    // A line that is not applied does not move the clock.
    assert!(refreshed.latest.is_empty());
    assert!(rows(&state).is_empty());
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
    // It is listed in the quarantine, once.
    assert_eq!(refreshed.quarantined, 1);
    assert_eq!(
        quarantine_of(&state),
        [(path.clone(), 0, QuarantineReason::Format)]
    );
    set_position(&state.conn, &path, LogPosition::default()).expect("from the start");
    assert_eq!(
        state.refresh(&files, None, NOV).expect("again").quarantined,
        0
    );
    assert_eq!(quarantine_of(&state).len(), 1);
}

#[test]
fn a_shorter_log_is_read_from_the_start() {
    let files = library();
    let folder = Folder::new("state-shorter");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    let expected = rows(&state);

    // The sync service brings an older version of the iPad log: only its first line.
    let path = log_path(device(1), &month_of(NOV));
    let first = files
        .content(&path)
        .lines()
        .next()
        .expect("line")
        .to_owned()
        + "\n";
    files.put(&path, first.as_bytes());
    let refreshed = state.refresh(&files, None, NOV).expect("shorter");
    assert_eq!((refreshed.lines, refreshed.changed), (1, 0));
    assert_eq!(rows(&state), expected);
    assert!(positions(&state).contains(&(path.clone(), file_len(&files, &path))));
}

#[test]
fn an_evicted_log_is_asked_for_once_and_read_when_it_is_there() {
    let files = library();
    let path = log_path(device(2), &month_of(NOV));
    files.set_state(&path, FileState::NotDownloaded);
    let folder = Folder::new("state-evicted");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!(refreshed.lines, 8);
    assert_eq!(refreshed.evicted, vec![path.clone()]);
    state.refresh(&files, None, NOV).expect("again");
    assert_eq!(
        files.with(|fake| fake.downloads.clone()),
        vec![path.clone()]
    );

    // Once per process, also for a store opened again.
    drop(state);
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("reopened");
    assert_eq!(files.with(|fake| fake.downloads.len()), 1);

    files.set_state(&path, FileState::Local);
    assert_eq!(state.refresh(&files, None, NOV).expect("local").lines, 9);
    assert_eq!(state.annotations(doc()).expect("live").len(), 1);
}

#[test]
fn a_log_that_is_gone_loses_its_position_but_not_its_objects() {
    let files = library();
    let folder = Folder::new("state-gone");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    let expected = rows(&state);
    let path = log_path(device(2), &month_of(NOV));
    files.with(|fake| fake.files.remove(&path));
    assert_eq!(state.refresh(&files, None, NOV).expect("gone").lines, 0);
    assert_eq!(positions(&state).len(), 1);
    assert_eq!(rows(&state), expected);
}

#[test]
fn record_moves_the_position_only_from_the_start_of_its_line() {
    let files = FakeFiles::default();
    let mut own = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
    let folder = Folder::new("state-record");
    let mut state = open(&folder);
    let appended = |line: LogLine| Appended {
        line,
        path: path.clone(),
        end: files.content(&path).len() as u64,
    };

    let put = own.write(
        &files,
        change(
            Op::Put,
            ObjectType::Annotation,
            a,
            Some(annotation_data(a, doc(), None)),
        ),
        NOV,
    );
    let recorded = state.record(&appended(put)).expect("record");
    assert_eq!(
        recorded.map(|object| object.status()),
        Some(ObjectStatus::Live)
    );
    let after_put = file_len(&files, &path);
    assert_eq!(positions(&state), [(path.clone(), after_put)]);

    // A line in between that the local state has not seen.
    own.write(
        &files,
        change(
            Op::Patch,
            ObjectType::Annotation,
            a,
            Some(object(
                json!({ "aa:style": { "kind": "highlight", "color": "#00ff00" } }),
            )),
        ),
        NOV + 1,
    );
    let del = own.write(
        &files,
        change(Op::Del, ObjectType::Annotation, a, None),
        NOV + 2,
    );
    state.record(&appended(del)).expect("record with gap");
    assert_eq!(positions(&state), [(path.clone(), after_put)]);
    assert_eq!(state.trash(None).expect("trash").len(), 1);

    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!((refreshed.lines, refreshed.changed), (2, 1));
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
}

#[test]
fn a_long_log_is_read_in_blocks() {
    let files = FakeFiles::default();
    let mut mac = Writer::new(2);
    let count = 2 * BLOCK_LINES + 201;
    for n in 0..count {
        mac.write(
            &files,
            change(
                Op::Patch,
                ObjectType::Device,
                device(2).to_urn(),
                Some(object(json!({ "name": format!("Mac {n}") }))),
            ),
            NOV + n as u64,
        );
    }
    let path = log_path(device(2), &month_of(NOV));
    let folder = Folder::new("state-blocks");
    let mut state = open(&folder);
    let mut pass = Refresh::new(None, NOV);
    assert!(!state.refresh_step(&files, &mut pass).expect("first"));
    assert_eq!(pass.result.lines, BLOCK_LINES);
    let after_first = positions(&state);
    assert_eq!(after_first.len(), 1);
    assert!(after_first[0].1 > 0);

    // The position moved between two blocks: the pass reads from there.
    set_position(&state.conn, &path, LogPosition::default()).expect("move");
    assert!(!state.refresh_step(&files, &mut pass).expect("second"));
    assert!(!state.refresh_step(&files, &mut pass).expect("third"));
    assert!(state.refresh_step(&files, &mut pass).expect("last"));
    assert_eq!(pass.result.lines, BLOCK_LINES + count);
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
    let name = state
        .object(&ObjectType::Device, device(2).to_urn())
        .expect("device")
        .and_then(|object| object.fields())
        .and_then(|fields| fields.get("name").cloned());
    assert_eq!(name, Some(json!(format!("Mac {}", count - 1))));
}

#[test]
fn anchors_follow_their_annotation() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let (anchor, data) = anchor_data(a, SHA);
    let folder = Folder::new("state-anchors");
    let mut state = open(&folder);
    let mut step = |state: &mut LocalState, op, t, id, data, millis| {
        ipad.write(&files, change(op, t, id, data), millis);
        state.refresh(&files, None, NOV).expect("refresh");
    };
    step(
        &mut state,
        Op::Put,
        ObjectType::Annotation,
        a,
        Some(annotation_data(a, doc(), None)),
        NOV,
    );
    step(
        &mut state,
        Op::Put,
        ObjectType::Anchor,
        anchor,
        Some(data),
        NOV + 1,
    );
    let listed = |state: &LocalState| state.anchors(doc()).expect("anchors").len();
    assert_eq!(listed(&state), 1);
    assert!(state.anchors(id(OTHER_DOC)).expect("other").is_empty());

    step(
        &mut state,
        Op::Del,
        ObjectType::Annotation,
        a,
        None,
        NOV + 2,
    );
    assert_eq!(listed(&state), 0);
    step(
        &mut state,
        Op::Restore,
        ObjectType::Annotation,
        a,
        None,
        NOV + 3,
    );
    assert_eq!(listed(&state), 1);

    step(
        &mut state,
        Op::Purge,
        ObjectType::Annotation,
        a,
        None,
        NOV + 4,
    );
    assert_eq!(listed(&state), 0);
    assert_eq!(
        state.object(&ObjectType::Anchor, anchor).expect("anchor"),
        None
    );
    // Later lines of the anchor change nothing.
    step(
        &mut state,
        Op::Restore,
        ObjectType::Anchor,
        anchor,
        None,
        NOV + 5,
    );
    let (late, data) = anchor_data(a, SHA2);
    step(
        &mut state,
        Op::Put,
        ObjectType::Anchor,
        late,
        Some(data),
        NOV + 6,
    );
    assert_eq!(state.object(&ObjectType::Anchor, late).expect("late"), None);
    let anchors: Vec<Row> = rows(&state)
        .into_iter()
        .filter(|row| row.0 == "anchor")
        .collect();
    assert_eq!(anchors.len(), 2);
    for row in anchors {
        assert_eq!(row.3, PURGED);
        assert_eq!(row.5, Some(a.to_string()));
        assert_eq!((row.2, row.7), (None, None));
    }
}

#[test]
fn the_trash_lists_the_latest_deletion_first() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let (a, b, other) = (annotation(1), annotation(2), annotation(3));
    for (n, target) in [(a, doc()), (b, doc()), (other, id(OTHER_DOC))] {
        let mut put = change(
            Op::Put,
            ObjectType::Annotation,
            n,
            Some(annotation_data(n, target, None)),
        );
        put.doc = Some(target);
        ipad.write(&files, put, NOV);
    }
    let node = id("urn:uuid:01937c22-0000-7000-8000-000000000001");
    ipad.write(
        &files,
        change(
            Op::Put,
            ObjectType::Node,
            node,
            Some(object(json!({ "x": 1 }))),
        ),
        NOV,
    );
    for (n, target, millis) in [
        (b, doc(), NOV + 3),
        (a, doc(), NOV + 1),
        (other, id(OTHER_DOC), NOV + 2),
    ] {
        let mut del = change(Op::Del, ObjectType::Annotation, n, None);
        del.doc = Some(target);
        ipad.write(&files, del, millis);
    }
    ipad.write(
        &files,
        change(Op::Del, ObjectType::Node, node, None),
        NOV + 4,
    );

    let folder = Folder::new("state-trash");
    let mut state = open(&folder);
    state.refresh(&files, None, NOV).expect("refresh");
    let ids = |entries: Vec<TrashEntry>| entries.iter().map(|entry| entry.id).collect::<Vec<_>>();
    assert_eq!(ids(state.trash(None).expect("all")), [b, other, a]);
    assert_eq!(ids(state.trash(Some(doc())).expect("doc")), [b, a]);
    assert_eq!(ids(state.expired(NOV + 2).expect("expired")), [other, a]);
    assert_eq!(
        status_of(&state, &ObjectType::Node, node).as_deref(),
        Some(DELETED)
    );
    assert_eq!(DOC, doc().to_string());
}

/// Device 1 writes an annotation with its anchor and purges the annotation; device 2
/// purges the anchor on its own, at a time in between.
fn purged_anchor_library() -> FakeFiles {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let (anchor, data) = anchor_data(a, SHA);
    ipad.write(
        &files,
        change(
            Op::Put,
            ObjectType::Annotation,
            a,
            Some(annotation_data(a, doc(), None)),
        ),
        NOV,
    );
    ipad.write(
        &files,
        change(Op::Put, ObjectType::Anchor, anchor, Some(data)),
        NOV + 1,
    );
    ipad.write(
        &files,
        change(Op::Purge, ObjectType::Annotation, a, None),
        NOV + 3,
    );
    Writer::new(2).write(
        &files,
        change(Op::Purge, ObjectType::Anchor, anchor, None),
        NOV + 2,
    );
    files
}

#[test]
fn an_anchor_purged_on_its_own_follows_its_annotation_in_any_order() {
    let files = purged_anchor_library();
    let folder = Folder::new("state-anchor-tombstone");
    let mut expected = None;
    for reversed in [false, true] {
        let _ = fs::remove_dir_all(folder.path());
        let mut state = open(&folder);
        if reversed {
            state.refresh(&Reversed(&files), None, NOV)
        } else {
            state.refresh(&files, None, NOV)
        }
        .expect("refresh");
        let anchor = Anchor::id_for(annotation(1), SHA);
        assert_eq!(
            state.object(&ObjectType::Anchor, anchor).expect("anchor"),
            None
        );
        let found = rows(&state);
        match &expected {
            None => expected = Some(found),
            Some(expected) => assert_eq!(&found, expected),
        }
    }
}

#[test]
fn a_closed_piece_in_the_own_log_is_passed_over() {
    let files = FakeFiles::default();
    let mut own = Writer::new(1);
    let (a, b) = (annotation(1), annotation(2));
    own.write(&files, put(a), NOV);
    // A write broke off after 30 bytes; the store closed the piece with a line end and
    // wrote the line again with the same number.
    let path = log_path(device(1), &month_of(NOV));
    let piece = own.line(put(b), NOV + 1).encode();
    files.add(&path, format!("{}\n", &piece[..30]).as_bytes());
    own.seq -= 1;
    own.write(&files, put(b), NOV + 2);

    let folder = Folder::new("state-own-piece");
    let mut state = open(&folder);
    assert_eq!(
        state
            .refresh(&files, Some(device(1)), NOV)
            .expect("own")
            .lines,
        2
    );
    assert_eq!(state.annotations(doc()).expect("live").len(), 2);
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
    // In the own log a piece is no entry.
    assert!(quarantine_of(&state).is_empty());
}

#[test]
fn a_log_that_cannot_be_read_does_not_stop_the_others() {
    let files = library();
    let path = log_path(device(1), &month_of(NOV));
    files.with(|fake| {
        fake.read_errors
            .insert(path.clone(), FileError::Io("gesperrt".into()))
    });
    let folder = Folder::new("state-unreadable");
    let mut state = open(&folder);
    let refreshed = state.refresh(&files, None, NOV).expect("refresh");
    assert_eq!(refreshed.lines, 9);
    assert_eq!(
        refreshed.unreadable,
        vec![(path.clone(), FileError::Io("gesperrt".into()))]
    );

    files.with(|fake| fake.read_errors.clear());
    let refreshed = state.refresh(&files, None, NOV).expect("again");
    assert_eq!((refreshed.lines, refreshed.unreadable.len()), (8, 0));
}
