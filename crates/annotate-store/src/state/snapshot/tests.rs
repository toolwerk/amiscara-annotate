use annotate_model::{FORMAT_VERSION, ObjectType, Op};
use serde_json::json;

use super::*;
use crate::clock::{DAY_MS, date_of, month_of};
use crate::log::{Change, log_path};
use crate::state::tests::{library, rows};
use crate::testing::lines::{Writer, annotation, annotation_data, change, device, doc, object};
use crate::testing::{FakeFiles, Folder};
use annotate_model::document::hex;
use sha2::{Digest, Sha256};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const LIB: &str = "01937b00-0000-7000-8000-0000000000aa";
const OTHER_LIB: &str = "01937b00-0000-7000-8000-0000000000bb";
/// The wall clock of the device that takes over plus 24 hours.
const HORIZON: u64 = NOV + DAY_MS;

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
    let imported = new
        .import_snapshot(&bytes, device(2), &date_of(NOV), HORIZON)
        .expect("import");
    assert!(imported.times.contains_key(&device(1)) && imported.times.contains_key(&device(2)));
    assert_eq!(imported.objects, rows(&writer).len());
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

    let unusable = |result: Result<Imported, SnapshotError>| {
        assert!(
            matches!(result, Err(SnapshotError::Unusable(_))),
            "{result:?}"
        );
    };
    // Not empty.
    unusable(writer.import_snapshot(&bytes, device(2), "2026-11-20", HORIZON));
    // Another library.
    let other_folder = Folder::new("snapshot-only-other");
    let mut other = open(&other_folder, OTHER_LIB);
    unusable(other.import_snapshot(&bytes, device(2), "2026-11-20", HORIZON));
    assert!(other.is_empty().expect("empty"));
    // Named after another device.
    let named_folder = Folder::new("snapshot-only-named");
    let mut named = open(&named_folder, LIB);
    unusable(named.import_snapshot(&bytes, device(3), "2026-11-20", HORIZON));
    // Without a library id.
    let none_folder = Folder::new("snapshot-only-none");
    let mut none = LocalState::open(none_folder.path(), None).expect("open");
    unusable(none.import_snapshot(&bytes, device(2), "2026-11-20", HORIZON));
    // A broken file leaves the state empty.
    unusable(named.import_snapshot(&bytes[..bytes.len() / 2], device(2), "2026-11-20", HORIZON));
    assert!(named.is_empty().expect("empty"));

    named
        .import_snapshot(&bytes, device(2), "2026-11-20", HORIZON)
        .expect("import");
    assert!(!named.is_empty().expect("filled"));
    assert_eq!(rows(&named), rows(&writer));
    // Taken over today: no compacted state of its own before tomorrow, and then only
    // after it has read something.
    assert_eq!(named.snapshot_due("2026-11-20").expect("due"), None);
    assert_eq!(named.snapshot_due("2026-11-21").expect("due"), None);
    Writer::new(5).write(
        &files,
        change(
            Op::Put,
            ObjectType::Annotation,
            annotation(6),
            Some(annotation_data(annotation(6), doc(), None)),
        ),
        NOV + DAY_MS,
    );
    named.refresh(&files, None, NOV + DAY_MS).expect("refresh");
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
    new.import_snapshot(&bytes, device(2), "2026-11-20", HORIZON)
        .expect("import");
    assert_eq!(rows(&new), rows(&writer));
    assert_eq!(
        new.documents().expect("docs"),
        writer.documents().expect("docs")
    );
}

/// A compacted state of the library with `edit` applied to its text, packed again with a
/// right end line.
fn edited(bytes: &[u8], edit: impl FnOnce(&mut Vec<String>)) -> Vec<u8> {
    use std::io::Read as _;
    let mut text = String::new();
    ruzstd::decoding::StreamingDecoder::new(bytes)
        .expect("zstd")
        .read_to_string(&mut text)
        .expect("read");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    lines.pop();
    edit(&mut lines);
    let mut body = String::new();
    for line in &lines {
        body.push_str(line);
        body.push('\n');
    }
    let end = format!(
        "{{\"end\":{},\"sha256\":\"{}\"}}\n",
        lines.len() - 1,
        hex(&Sha256::digest(body.as_bytes()))
    );
    ruzstd::encoding::compress_to_vec(
        (body + &end).as_bytes(),
        ruzstd::encoding::CompressionLevel::Fastest,
    )
}

#[test]
fn a_compacted_state_that_a_log_could_not_bring_is_not_taken_over() {
    let files = library();
    Writer::new(5).write(
        &files,
        change(
            Op::Put,
            ObjectType::Document,
            doc(),
            Some(object(json!({
                "path": "Statistik/Skript.pdf",
                "sha256": crate::testing::lines::SHA,
                "size": 1234,
                "pages": 3
            }))),
        ),
        NOV,
    );
    let writer_folder = Folder::new("snapshot-hostile-writer");
    let mut writer = open(&writer_folder, LIB);
    writer.refresh(&files, None, NOV).expect("refresh");
    let bytes = snapshot_of(&mut writer, device(2), NOV);
    let try_import = |bytes: &[u8], horizon: u64| {
        let folder = Folder::new("snapshot-hostile");
        let mut state = open(&folder, LIB);
        let result = state.import_snapshot(bytes, device(2), "2026-11-20", horizon);
        assert!(state.is_empty().expect("empty") || result.is_ok());
        result
    };
    assert!(try_import(&bytes, HORIZON).is_ok());

    // A time more than 24 hours ahead of the device that takes it over: its line would
    // wait in quarantine.
    assert!(matches!(
        try_import(&bytes, NOV - DAY_MS),
        Err(SnapshotError::Unusable(detail)) if detail.ends_with("more than 24 hours ahead")
    ));

    // A document path out of the library, which no log line could bring.
    let outside = edited(&bytes, |lines| {
        let doc = lines
            .iter_mut()
            .find(|line| line.starts_with("{\"t\":\"document\""))
            .expect("a document");
        let path = doc.find("\"path\":{\"hlc\":").expect("path field");
        let value = doc[path..].find("\"value\":\"").expect("value") + path + 9;
        doc.insert_str(value, "../../");
    });
    assert!(matches!(
        try_import(&outside, HORIZON),
        Err(SnapshotError::Unusable(detail)) if detail.starts_with("document")
    ));

    // Deferred lines a log could not have left waiting: in no log, longer than a line,
    // not a line at all.
    let deferred = |path: &str, line: &str| {
        let entry =
            json!({ "deferred": "newer", "path": path, "offset": 0, "since": NOV, "line": line })
                .to_string();
        edited(&bytes, |lines| lines.push(entry))
    };
    let log = log_path(device(1), &month_of(NOV));
    let mut newer_line = Writer::new(1).line(
        change(Op::Del, ObjectType::Annotation, annotation(1), None),
        NOV,
    );
    newer_line.v = FORMAT_VERSION + 1;
    assert!(try_import(&deferred(&log, &newer_line.encode()), HORIZON).is_ok());
    for (path, line) in [
        ("Amiscara Annotate/devices/x.jsonl", newer_line.encode()),
        (log.as_str(), "a".repeat(2 * 1024 * 1024)),
        (log.as_str(), "no line".to_owned()),
    ] {
        assert!(matches!(
            try_import(&deferred(path, &line), HORIZON),
            Err(SnapshotError::Unusable(_))
        ));
    }
}

#[test]
fn a_compacted_state_with_fields_no_line_could_set_is_not_taken_over() {
    let files = library();
    let writer_folder = Folder::new("snapshot-fields-writer");
    let mut writer = open(&writer_folder, LIB);
    writer.refresh(&files, None, NOV).expect("refresh");
    let bytes = snapshot_of(&mut writer, device(2), NOV);
    let take = |bytes: &[u8]| {
        let folder = Folder::new("snapshot-fields");
        let mut state = open(&folder, LIB);
        state.import_snapshot(bytes, device(2), "2026-11-20", HORIZON)
    };
    let a = annotation(1).to_string();
    let line_of = |lines: &mut Vec<String>, start: &str| -> usize {
        lines
            .iter()
            .position(|line| line.starts_with(start))
            .expect("line")
    };

    // An annotation whose fields name another id.
    let other_id = edited(&bytes, |lines| {
        let at = line_of(lines, &format!("{{\"t\":\"annotation\",\"id\":\"{a}\""));
        let marker = "\"id\":{\"hlc\":";
        let field = lines[at].find(marker).expect("id field");
        let value = lines[at][field..].find(&a).expect("value") + field;
        lines[at].replace_range(value..value + a.len(), &annotation(4).to_string());
    });
    assert!(
        matches!(take(&other_id), Err(SnapshotError::Unusable(detail)) if detail.contains("differ"))
    );

    // A note version longer than a line could set.
    let long_note = edited(&bytes, |lines| {
        let at = line_of(lines, &format!("{{\"t\":\"annotation\",\"id\":\"{a}\""));
        let text = "x".repeat(100_001);
        lines[at] = lines[at].replacen("\"value\":\"Erste\"", &format!("\"value\":\"{text}\""), 1);
    });
    assert!(matches!(take(&long_note), Err(SnapshotError::Unusable(_))));

    // An anchor whose parent is another annotation.
    let parent = edited(&bytes, |lines| {
        let at = line_of(lines, "{\"t\":\"anchor\"");
        let marker = format!("\"parent\":\"{a}\"");
        assert!(lines[at].contains(&marker), "{}", lines[at]);
        lines[at] = lines[at].replacen(&marker, &format!("\"parent\":\"{}\"", annotation(2)), 1);
    });
    assert!(
        matches!(take(&parent), Err(SnapshotError::Unusable(detail)) if detail.contains("differ"))
    );

    // A position with a latest time far ahead.
    let ahead = edited(&bytes, |lines| {
        lines[0] = lines[0].replacen("\"latest\":", "\"latest\":9", 1);
    });
    assert!(
        matches!(take(&ahead), Err(SnapshotError::Unusable(detail)) if detail.contains("ahead"))
    );

    // Deferred lines as reading a log leaves them: a line of the current version as
    // `newer` (an older device wrote it), a line against the rules as `future`.
    let log = log_path(device(1), &month_of(NOV));
    let mut against = Writer::new(1).line(
        change(Op::Del, ObjectType::Annotation, annotation(1), None),
        NOV + 2 * DAY_MS,
    );
    against.data = Some(object(json!({ "x": 1 })));
    for (reason, line) in [
        (
            "newer",
            Writer::new(1)
                .line(
                    change(Op::Del, ObjectType::Annotation, annotation(1), None),
                    NOV,
                )
                .encode(),
        ),
        ("future", against.encode()),
    ] {
        let entry =
            json!({ "deferred": reason, "path": log, "offset": 0, "since": NOV, "line": line })
                .to_string();
        let bytes = edited(&bytes, |lines| lines.push(entry));
        assert!(take(&bytes).is_ok(), "{reason}");
    }
}

#[test]
fn every_rule_of_a_usable_compacted_state_has_its_reason() {
    let files = library();
    Writer::new(5).write(
        &files,
        change(
            Op::Put,
            ObjectType::Document,
            doc(),
            Some(object(json!({
                "path": "Statistik/Skript.pdf",
                "sha256": crate::testing::lines::SHA,
                "size": 1234,
                "pages": 3
            }))),
        ),
        NOV,
    );
    let writer_folder = Folder::new("snapshot-reasons-writer");
    let mut writer = open(&writer_folder, LIB);
    writer.refresh(&files, None, NOV).expect("refresh");
    let bytes = snapshot_of(&mut writer, device(2), NOV);
    let reason = |bytes: &[u8]| -> String {
        let folder = Folder::new("snapshot-reasons");
        let mut state = open(&folder, LIB);
        match state.import_snapshot(bytes, device(2), "2026-11-20", HORIZON) {
            Err(SnapshotError::Unusable(detail)) => {
                assert!(state.is_empty().expect("empty"), "{detail}");
                detail
            }
            other => panic!("usable: {other:?}"),
        }
    };
    let header = |from: &str, to: &str| {
        let (from, to) = (from.to_owned(), to.to_owned());
        edited(&bytes, move |lines| {
            lines[0] = lines[0].replacen(&from, &to, 1)
        })
    };
    assert_eq!(
        reason(&header("{\"v\":1,", "{\"v\":2,")),
        "format version 2"
    );
    let schema = format!("\"schema\":{STATE_SCHEMA},");
    assert_eq!(
        reason(&header(
            &schema,
            &format!("\"schema\":{},", STATE_SCHEMA + 1)
        )),
        format!("schema {}", STATE_SCHEMA + 1)
    );
    let no_logs = edited(&bytes, |lines| {
        let start = lines[0].find("\"logs\":[").expect("logs");
        lines[0].replace_range(start.., "\"logs\":[]}");
    });
    assert_eq!(reason(&no_logs), "no log read");

    let in_line = |start: &'static str, from: String, to: String| {
        edited(&bytes, move |lines| {
            let line = lines
                .iter_mut()
                .find(|line| line.starts_with(start) && line.contains(&from))
                .expect("line");
            *line = line.replacen(&from, &to, 1);
        })
    };
    let sha = crate::testing::lines::SHA;
    // An anchor whose file version does not give its id.
    let anchor = in_line(
        "{\"t\":\"anchor\"",
        format!("\"value\":\"{sha}\""),
        format!("\"value\":\"{}\"", "0".repeat(64)),
    );
    assert!(reason(&anchor).ends_with("id or annotation differ from the fields"));
    // A known version of a document that is no SHA-256.
    let version = in_line(
        "{\"t\":\"document\"",
        "\"elements\":[]".to_owned(),
        "\"elements\":[[\"no-sha\",[1795183625000,0,\"01937b00-0000-7000-8000-000000000005\"]]]"
            .to_owned(),
    );
    let detail = reason(&version);
    assert!(
        detail.starts_with("document") && detail.contains("sha"),
        "{detail}"
    );
    // A document path that a patch could not set either.
    let path = in_line(
        "{\"t\":\"document\"",
        "\"value\":\"Statistik/Skript.pdf\"".to_owned(),
        "\"value\":\"/Statistik/Skript.pdf\"".to_owned(),
    );
    assert!(reason(&path).starts_with("document"));
    // An anchor without state whose annotation lives.
    let orphan = edited(&bytes, |lines| {
        lines.push(format!(
            "{{\"t\":\"anchor\",\"id\":\"{}\",\"parent\":\"{}\",\"state\":null}}",
            annotation(8),
            annotation(1)
        ));
    });
    assert_eq!(
        reason(&orphan),
        "anchor without state whose annotation is not purged"
    );
}

#[test]
fn a_compacted_state_with_a_reading_position_against_the_rules_is_not_taken_over() {
    let files = library();
    let position = annotate_model::ReadPos::id_for(doc(), device(5));
    Writer::new(5).write(
        &files,
        Change {
            op: Op::Put,
            t: ObjectType::Readpos,
            id: position,
            doc: Some(doc()),
            base: None,
            data: Some(object(
                json!({ "page": 47, "offset": 0.25, "view": "continuous" }),
            )),
        },
        NOV,
    );
    // Only a `patch` (no `put`): checked as a patch.
    let patched = annotate_model::ReadPos::id_for(doc(), device(6));
    Writer::new(6).write(
        &files,
        Change {
            op: Op::Patch,
            t: ObjectType::Readpos,
            id: patched,
            doc: Some(doc()),
            base: None,
            data: Some(object(json!({ "page": 9 }))),
        },
        NOV,
    );
    let writer_folder = Folder::new("snapshot-readpos-writer");
    let mut writer = open(&writer_folder, LIB);
    writer.refresh(&files, None, NOV).expect("refresh");
    let bytes = snapshot_of(&mut writer, device(2), NOV);
    let take = |bytes: &[u8]| {
        let folder = Folder::new("snapshot-readpos");
        let mut state = open(&folder, LIB);
        state.import_snapshot(bytes, device(2), "2026-11-20", HORIZON)
    };
    assert!(take(&bytes).is_ok());
    for (object, from, to) in [
        (position, "47", "0"),
        (position, "0.25", "7"),
        (patched, "9", "0"),
    ] {
        let start = format!("{{\"t\":\"readpos\",\"id\":\"{object}\"");
        let broken = edited(&bytes, |lines| {
            let at = lines
                .iter()
                .position(|line| line.starts_with(&start))
                .expect("reading position");
            let marker = format!("\"value\":{from}");
            assert!(lines[at].contains(&marker), "{}", lines[at]);
            lines[at] = lines[at].replacen(&marker, &format!("\"value\":{to}"), 1);
        });
        assert!(
            matches!(take(&broken), Err(SnapshotError::Unusable(detail)) if detail.contains("reading position")),
            "{from} to {to}"
        );
    }
}
