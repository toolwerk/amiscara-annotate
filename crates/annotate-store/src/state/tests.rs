use std::fs;

use annotate_model::Anchor;
use serde_json::json;

use super::*;
use crate::clock::month_of;
use crate::files::FileEntry;
use crate::log::log_path;
use crate::testing::lines::{
    DOC, OTHER_DOC, SHA, SHA2, Writer, anchor_data, annotation, annotation_data, body, change,
    device, doc, id, object,
};
use crate::testing::{FakeFiles, Folder};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const LIB: &str = "01937b00-0000-7000-8000-0000000000aa";

type Row = (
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
fn rows(state: &LocalState) -> Vec<Row> {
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

fn positions(state: &LocalState) -> Vec<(String, i64)> {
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
fn library() -> FakeFiles {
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
    let refreshed = state.refresh(&files, None).expect("refresh");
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
    state.refresh(&files, None).expect("refresh");
    let expected = (rows(&state), positions(&state));
    assert_eq!(expected.0.len(), 7);
    assert_eq!(expected.1.len(), 2);
    drop(state);

    for reversed in [false, true] {
        fs::remove_dir_all(folder.path()).expect("delete the cache");
        let mut state = open(&folder);
        assert!(rows(&state).is_empty());
        let refreshed = if reversed {
            state.refresh(&Reversed(&files), None)
        } else {
            state.refresh(&files, None)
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
    state.refresh(&files, None).expect("refresh");
    drop(state);
    let mut state = open(&folder);
    assert_eq!(rows(&state).len(), 7);
    assert_eq!(state.refresh(&files, None).expect("again").lines, 0);
    Writer {
        device: device(2),
        seq: 12,
    }
    .write(
        &files,
        change(Op::Restore, ObjectType::Annotation, annotation(2), None),
        NOV + 50,
    );
    let refreshed = state.refresh(&files, None).expect("new line");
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
        state.refresh(&files, None).expect("refresh");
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
    assert_eq!(state.refresh(&files, None).expect("refresh").lines, 1);
    assert_eq!(positions(&state), [(path.clone(), first)]);

    files.add(&path, format!("{tail}\n").as_bytes());
    assert_eq!(state.refresh(&files, None).expect("complete").lines, 1);
    assert_eq!(state.trash(None).expect("trash").len(), 1);
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
}

#[test]
fn reading_stops_before_an_invalid_line() {
    let files = FakeFiles::default();
    let mut ipad = Writer::new(1);
    let a = annotation(1);
    let path = log_path(device(1), &month_of(NOV));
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
    let before = file_len(&files, &path);
    let broken = ipad
        .line(change(Op::Del, ObjectType::Annotation, a, None), NOV + 1)
        .encode()
        .replace("\"del\"", "\"Del\"");
    files.add(&path, format!("{broken}\n").as_bytes());
    ipad.write(
        &files,
        change(Op::Del, ObjectType::Annotation, a, None),
        NOV + 2,
    );

    let folder = Folder::new("state-invalid");
    let mut state = open(&folder);
    assert_eq!(state.refresh(&files, None).expect("refresh").lines, 1);
    assert_eq!(positions(&state), [(path.clone(), before)]);
    assert!(state.trash(None).expect("trash").is_empty());
    assert_eq!(state.refresh(&files, None).expect("again").lines, 0);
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
    let refreshed = state.refresh(&files, None).expect("refresh");
    assert_eq!((refreshed.lines, refreshed.changed), (1, 0));
    // A line that is not applied does not move the clock.
    assert!(refreshed.latest.is_empty());
    assert!(rows(&state).is_empty());
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);
}

#[test]
fn a_shorter_log_is_read_from_the_start() {
    let files = library();
    let folder = Folder::new("state-shorter");
    let mut state = open(&folder);
    state.refresh(&files, None).expect("refresh");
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
    let refreshed = state.refresh(&files, None).expect("shorter");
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
    let refreshed = state.refresh(&files, None).expect("refresh");
    assert_eq!(refreshed.lines, 8);
    assert_eq!(refreshed.evicted, vec![path.clone()]);
    state.refresh(&files, None).expect("again");
    assert_eq!(
        files.with(|fake| fake.downloads.clone()),
        vec![path.clone()]
    );

    // Once per process, also for a store opened again.
    drop(state);
    let mut state = open(&folder);
    state.refresh(&files, None).expect("reopened");
    assert_eq!(files.with(|fake| fake.downloads.len()), 1);

    files.set_state(&path, FileState::Local);
    assert_eq!(state.refresh(&files, None).expect("local").lines, 9);
    assert_eq!(state.annotations(doc()).expect("live").len(), 1);
}

#[test]
fn a_log_that_is_gone_loses_its_position_but_not_its_objects() {
    let files = library();
    let folder = Folder::new("state-gone");
    let mut state = open(&folder);
    state.refresh(&files, None).expect("refresh");
    let expected = rows(&state);
    let path = log_path(device(2), &month_of(NOV));
    files.with(|fake| fake.files.remove(&path));
    assert_eq!(state.refresh(&files, None).expect("gone").lines, 0);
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

    let refreshed = state.refresh(&files, None).expect("refresh");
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
    let mut pass = Refresh::new(None, u64::MAX);
    assert!(!state.refresh_step(&files, &mut pass).expect("first"));
    assert_eq!(pass.result.lines, BLOCK_LINES);
    let after_first = positions(&state);
    assert_eq!(after_first.len(), 1);
    assert!(after_first[0].1 > 0);

    // The position moved between two blocks: the pass reads from there.
    set_position(&state.conn, &path, 0).expect("move");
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
        state.refresh(&files, None).expect("refresh");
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
    state.refresh(&files, None).expect("refresh");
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
            state.refresh(&Reversed(&files), None)
        } else {
            state.refresh(&files, None)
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
    let put = |n| {
        change(
            Op::Put,
            ObjectType::Annotation,
            n,
            Some(annotation_data(n, doc(), None)),
        )
    };
    own.write(&files, put(a), NOV);
    // A write broke off after 30 bytes; the store closed the piece with a line end.
    let path = log_path(device(1), &month_of(NOV));
    let piece = own.line(put(b), NOV + 1).encode();
    files.add(&path, format!("{}\n", &piece[..30]).as_bytes());
    own.write(&files, put(b), NOV + 2);

    let folder = Folder::new("state-own-piece");
    let mut state = open(&folder);
    assert_eq!(
        state.refresh(&files, Some(device(1))).expect("own").lines,
        2
    );
    assert_eq!(state.annotations(doc()).expect("live").len(), 2);
    assert_eq!(positions(&state), [(path.clone(), file_len(&files, &path))]);

    // Read as the log of another device, the piece stops the reading (#33).
    let _ = fs::remove_dir_all(folder.path());
    let mut state = open(&folder);
    assert_eq!(
        state
            .refresh(&files, Some(device(2)))
            .expect("foreign")
            .lines,
        1
    );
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
    let refreshed = state.refresh(&files, None).expect("refresh");
    assert_eq!(refreshed.lines, 9);
    assert_eq!(
        refreshed.unreadable,
        vec![(path.clone(), FileError::Io("gesperrt".into()))]
    );

    files.with(|fake| fake.read_errors.clear());
    let refreshed = state.refresh(&files, None).expect("again");
    assert_eq!((refreshed.lines, refreshed.unreadable.len()), (8, 0));
}
