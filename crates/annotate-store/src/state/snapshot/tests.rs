use annotate_model::{FORMAT_VERSION, ObjectType, Op};
use serde_json::json;

use super::*;
use crate::clock::{DAY_MS, date_of, month_of};
use crate::log::log_path;
use crate::state::tests::{library, rows};
use crate::testing::lines::{Writer, annotation, annotation_data, change, device, doc, object};
use crate::testing::{FakeFiles, Folder};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const LIB: &str = "01937b00-0000-7000-8000-0000000000aa";
const OTHER_LIB: &str = "01937b00-0000-7000-8000-0000000000bb";

fn open(folder: &Folder, library: &str) -> LocalState {
    LocalState::open(folder.path(), Some(library)).expect("open")
}

fn quarantine_reasons(state: &LocalState) -> Vec<QuarantineReason> {
    let mut reasons: Vec<QuarantineReason> = state
        .quarantine()
        .expect("quarantine")
        .into_iter()
        .map(|entry| entry.reason)
        .collect();
    reasons.sort_by_key(|reason| reason.as_str());
    reasons
}

/// The library of the state tests plus, on a third device, a line of a newer format
/// version and a line two days ahead: both wait in quarantine.
fn library_with_waiting_lines() -> FakeFiles {
    let files = library();
    let mut phone = Writer::new(3);
    let a = annotation(1);
    phone.write(
        &files,
        change(
            Op::Patch,
            ObjectType::Annotation,
            a,
            Some(object(
                json!({ "aa:style": { "kind": "highlight", "color": "#0A84FF" } }),
            )),
        ),
        NOV + 50,
    );
    let mut newer = phone.line(change(Op::Del, ObjectType::Annotation, a, None), NOV + 51);
    newer.v = FORMAT_VERSION + 1;
    files.add(
        &log_path(device(3), &month_of(NOV)),
        format!("{}\n", newer.encode()).as_bytes(),
    );
    phone.write(
        &files,
        change(Op::Del, ObjectType::Annotation, annotation(2), None),
        NOV + 2 * DAY_MS,
    );
    files
}

fn snapshot_of(state: &mut LocalState, device: DeviceId, written: u64) -> Vec<u8> {
    state
        .export_snapshot(device, written)
        .expect("export")
        .finish()
        .expect("finish")
}

#[test]
fn a_compacted_state_and_the_rest_of_the_logs_give_the_state_of_all_logs() {
    let files = library_with_waiting_lines();
    let writer_folder = Folder::new("snapshot-writer");
    let mut writer = open(&writer_folder, LIB);
    writer.refresh(&files, None, NOV).expect("refresh");
    assert_eq!(
        quarantine_reasons(&writer),
        [QuarantineReason::Future, QuarantineReason::Newer]
    );
    let bytes = snapshot_of(&mut writer, device(2), NOV);

    // Lines that come after the compacted state.
    let mut mac = Writer::new(4);
    mac.write(
        &files,
        change(
            Op::Put,
            ObjectType::Annotation,
            annotation(5),
            Some(annotation_data(annotation(5), doc(), None)),
        ),
        NOV + 100,
    );

    let new_folder = Folder::new("snapshot-new");
    let mut new = open(&new_folder, LIB);
    let times = new
        .import_snapshot(&bytes, device(2), &date_of(NOV))
        .expect("import");
    assert!(times.contains_key(&device(1)) && times.contains_key(&device(2)));
    let refreshed = new.refresh(&files, None, NOV).expect("rest");
    assert_eq!(
        refreshed.lines, 1,
        "only the line after the compacted state"
    );

    let all_folder = Folder::new("snapshot-all");
    let mut all = open(&all_folder, LIB);
    all.refresh(&files, None, NOV).expect("all logs");
    assert_eq!(rows(&new), rows(&all));
    assert_eq!(quarantine_reasons(&new), quarantine_reasons(&all));
    assert_eq!(
        new.log_positions().expect("positions"),
        all.log_positions().expect("positions")
    );

    // Two days later the line ahead is due on both.
    let later = NOV + 2 * DAY_MS;
    new.refresh(&files, None, later).expect("later");
    all.refresh(&files, None, later).expect("later");
    assert_eq!(quarantine_reasons(&new), [QuarantineReason::Newer]);
    assert_eq!(rows(&new), rows(&all));
}

#[test]
fn only_an_empty_state_of_the_same_library_takes_a_compacted_state_over() {
    let files = library();
    let writer_folder = Folder::new("snapshot-only-writer");
    let mut writer = open(&writer_folder, LIB);
    writer.refresh(&files, None, NOV).expect("refresh");
    let bytes = snapshot_of(&mut writer, device(2), NOV);

    let unusable = |result: Result<BTreeMap<DeviceId, Hlc>, SnapshotError>| {
        assert!(
            matches!(result, Err(SnapshotError::Unusable(_))),
            "{result:?}"
        );
    };
    // Not empty.
    unusable(writer.import_snapshot(&bytes, device(2), "2026-11-20"));
    // Another library.
    let other_folder = Folder::new("snapshot-only-other");
    let mut other = open(&other_folder, OTHER_LIB);
    unusable(other.import_snapshot(&bytes, device(2), "2026-11-20"));
    assert!(other.is_empty().expect("empty"));
    // Named after another device.
    let named_folder = Folder::new("snapshot-only-named");
    let mut named = open(&named_folder, LIB);
    unusable(named.import_snapshot(&bytes, device(3), "2026-11-20"));
    // Without a library id.
    let none_folder = Folder::new("snapshot-only-none");
    let mut none = LocalState::open(none_folder.path(), None).expect("open");
    unusable(none.import_snapshot(&bytes, device(2), "2026-11-20"));
    // A broken file leaves the state empty.
    unusable(named.import_snapshot(&bytes[..bytes.len() / 2], device(2), "2026-11-20"));
    assert!(named.is_empty().expect("empty"));

    named
        .import_snapshot(&bytes, device(2), "2026-11-20")
        .expect("import");
    assert!(!named.is_empty().expect("filled"));
    assert_eq!(rows(&named), rows(&writer));
    // Taken over today: no compacted state of its own before tomorrow.
    assert_eq!(named.snapshot_due("2026-11-20").expect("due"), None);
    assert!(named.snapshot_due("2026-11-21").expect("due").is_some());
}

#[test]
fn a_compacted_state_is_due_once_a_day_after_something_was_read() {
    let files = FakeFiles::default();
    let folder = Folder::new("snapshot-due");
    let mut state = open(&folder, LIB);
    // Nothing read yet.
    assert_eq!(state.snapshot_due("2026-11-20").expect("due"), None);

    let mut ipad = Writer::new(1);
    let put = |n: u8| {
        change(
            Op::Put,
            ObjectType::Annotation,
            annotation(n),
            Some(annotation_data(annotation(n), doc(), None)),
        )
    };
    ipad.write(&files, put(1), NOV);
    state.refresh(&files, None, NOV).expect("refresh");
    let mark = state.snapshot_due("2026-11-20").expect("due").expect("due");
    state
        .snapshot_written("2026-11-20", &mark)
        .expect("written");
    // Written today.
    assert_eq!(state.snapshot_due("2026-11-20").expect("due"), None);
    // Nothing new the next day.
    assert_eq!(state.snapshot_due("2026-11-21").expect("due"), None);
    ipad.write(&files, put(2), NOV + DAY_MS);
    state.refresh(&files, None, NOV + DAY_MS).expect("refresh");
    assert!(state.snapshot_due("2026-11-21").expect("due").is_some());
}

#[test]
fn an_anchor_purged_with_its_annotation_comes_over_without_state() {
    let files = library();
    let writer_folder = Folder::new("snapshot-anchor-writer");
    let mut writer = open(&writer_folder, LIB);
    writer.refresh(&files, None, NOV).expect("refresh");
    let purged_anchors = rows(&writer)
        .into_iter()
        .filter(|row| row.0 == "anchor" && row.3 == "purged" && row.7.is_none())
        .count();
    assert!(
        purged_anchors > 0,
        "the library has an anchor purged with its annotation"
    );
    let bytes = snapshot_of(&mut writer, device(2), NOV);
    let folder = Folder::new("snapshot-anchor-new");
    let mut new = open(&folder, LIB);
    new.import_snapshot(&bytes, device(2), "2026-11-20")
        .expect("import");
    assert_eq!(rows(&new), rows(&writer));
    assert_eq!(
        new.documents().expect("docs"),
        writer.documents().expect("docs")
    );
}
