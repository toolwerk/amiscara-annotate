//! Property tests of the merge (data concept 6.3): random changes of up to four
//! simulated devices, applied in any order, twice or with gaps, give the same state. The
//! first scenario changes an annotation, the second a document (`alias`, `versions`).
//!
//! 256 cases per property; `PROPTEST_CASES` sets another number. A failing case is
//! shrunk to the smallest list of lines that still fails.

use annotate_model::{DeviceId, Hlc, LogLine, ObjectId, ObjectState, ObjectType, Op};
use proptest::collection::vec;
use proptest::prelude::*;
use serde_json::{Map, Value, json};

const ANNOTATION: &str = "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f";
const DOC: &str = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b";
const TAGS: [&str; 4] = ["klausur", "statistik", "varianz", "später"];
const COLORS: [&str; 3] = ["#FFD60A", "#34C759", "#FF3B30"];
const NOTES: [&str; 3] = ["Erste", "Zweite", "Dritte"];

/// One change before it gets its time. References (`base`, `adds`) name other changes
/// of the same scenario: mostly one that fits (a version of the note, an addition of the
/// same tag), sometimes any (see [`REFS`]).
#[derive(Debug, Clone)]
enum Change {
    Put {
        color: usize,
        tags: Vec<usize>,
        note: Option<usize>,
    },
    Color(Option<usize>),
    Modified(Option<u8>),
    Tags(Option<Vec<usize>>),
    Note(Option<usize>, Vec<usize>),
    Add(usize),
    Remove(usize, Vec<usize>),
    Del,
    Restore,
    Purge,
}

/// References from 0 to 11 pick a change that fits, from 12 on any change.
const REFS: usize = 16;
const FITTING: usize = 12;

fn change() -> impl Strategy<Value = Change> {
    let refs = || vec(0..REFS, 0..3);
    // `purge` is rare: after it every order trivially gives the same tombstone.
    prop_oneof![
        6 => (0..COLORS.len(), vec(0..TAGS.len(), 0..3), proptest::option::of(0..NOTES.len()))
            .prop_map(|(color, tags, note)| Change::Put { color, tags, note }),
        4 => proptest::option::of(0..COLORS.len()).prop_map(Change::Color),
        2 => proptest::option::of(0..3_u8).prop_map(Change::Modified),
        3 => proptest::option::of(vec(0..TAGS.len(), 0..3)).prop_map(Change::Tags),
        7 => (proptest::option::of(0..NOTES.len()), refs()).prop_map(|(note, base)| Change::Note(note, base)),
        7 => (0..TAGS.len()).prop_map(Change::Add),
        7 => (0..TAGS.len(), refs()).prop_map(|(tag, adds)| Change::Remove(tag, adds)),
        3 => Just(Change::Del),
        3 => Just(Change::Restore),
        1 => Just(Change::Purge),
    ]
}

/// Whether a change adds `tag`, alone or with the tags as a whole.
fn adds_tag(change: &Change, tag: usize) -> bool {
    match change {
        Change::Add(added) => *added == tag,
        Change::Put { tags, .. } | Change::Tags(Some(tags)) => tags.contains(&tag),
        _ => false,
    }
}

/// Whether a change sets the note.
fn sets_note(change: &Change) -> bool {
    matches!(change, Change::Put { note: Some(_), .. } | Change::Note(..))
}

fn device(n: u8) -> DeviceId {
    format!("01937b00-0000-7000-8000-0000000000{n:02x}")
        .parse()
        .expect("device")
}

fn id(text: &str) -> ObjectId {
    text.parse().expect("id")
}

fn tag_list(tags: &[usize]) -> Value {
    let mut list: Vec<&str> = tags.iter().map(|&tag| TAGS[tag]).collect();
    list.sort_unstable();
    list.dedup();
    json!(list)
}

fn body(note: usize) -> Value {
    json!([{ "type": "TextualBody", "value": NOTES[note] }])
}

/// Lines of one annotation from up to four devices. Each line has its own time: the
/// counter is the index, the milliseconds and the device are random, so the order of
/// times differs from the order of the list.
fn scenario() -> impl Strategy<Value = Vec<LogLine>> {
    vec((change(), 0..6_u64, 0..4_u8), 1..12).prop_map(|changes| {
        let times: Vec<Hlc> = changes
            .iter()
            .enumerate()
            .map(|(index, (_, millis, dev))| Hlc {
                millis: *millis,
                counter: u32::try_from(index).expect("index"),
                device: device(*dev),
            })
            .collect();
        // A reference to a change that fits, else to any change.
        let time = |reference: &usize, fits: &dyn Fn(&Change) -> bool| {
            let fitting: Vec<usize> = (0..changes.len())
                .filter(|&index| fits(&changes[index].0))
                .collect();
            if *reference < FITTING && !fitting.is_empty() {
                times[fitting[reference % fitting.len()]]
            } else {
                times[reference % times.len()]
            }
        };
        changes
            .iter()
            .zip(&times)
            .map(|((change, _, _), &hlc)| {
                let (op, data, base) = match change {
                    Change::Put { color, tags, note } => {
                        let mut data = json!({
                            "id": ANNOTATION,
                            "type": "Annotation",
                            "aa:style": { "kind": "highlight", "color": COLORS[*color] },
                        });
                        if !tags.is_empty() {
                            data["aa:tags"] = tag_list(tags);
                        }
                        if let Some(note) = note {
                            data["body"] = body(*note);
                        }
                        (Op::Put, Some(data), None)
                    }
                    Change::Color(color) => (
                        Op::Patch,
                        Some(json!({ "aa:style": color.map(|color| json!({ "kind": "highlight", "color": COLORS[color] })) })),
                        None,
                    ),
                    Change::Modified(minute) => (
                        Op::Patch,
                        Some(json!({ "modified": minute.map(|m| format!("2026-11-20T14:0{m}:00Z")) })),
                        None,
                    ),
                    Change::Tags(tags) => (
                        Op::Patch,
                        Some(json!({ "aa:tags": tags.as_ref().map(|tags| tag_list(tags)) })),
                        None,
                    ),
                    Change::Note(note, base) => (
                        Op::Patch,
                        Some(json!({ "body": note.map(body) })),
                        Some(base.iter().map(|r| time(r, &sets_note)).collect()),
                    ),
                    Change::Add(tag) => (Op::Add, Some(json!({ "value": TAGS[*tag] })), None),
                    Change::Remove(tag, adds) => {
                        let adds: Vec<Hlc> = adds
                            .iter()
                            .map(|r| time(r, &|change| adds_tag(change, *tag)))
                            .collect();
                        (
                            Op::Remove,
                            Some(json!({ "value": TAGS[*tag], "adds": adds })),
                            None,
                        )
                    }
                    Change::Del => (Op::Del, None, None),
                    Change::Restore => (Op::Restore, None, None),
                    Change::Purge => (Op::Purge, None, None),
                };
                LogLine {
                    v: 1,
                    seq: 1,
                    op,
                    t: ObjectType::Annotation,
                    id: id(ANNOTATION),
                    doc: Some(id(DOC)),
                    hlc,
                    base,
                    data: data.map(|data| match data {
                        Value::Object(map) => map,
                        _ => Map::new(),
                    }),
                    extra: Map::new(),
                }
            })
            .collect()
    })
}

fn empty() -> ObjectState {
    ObjectState::new(ObjectType::Annotation, id(ANNOTATION))
}

fn state<'a>(lines: impl IntoIterator<Item = &'a LogLine>) -> ObjectState {
    let mut state = empty();
    for line in lines {
        state.apply(line).expect("apply");
    }
    state
}

fn joined(a: &ObjectState, b: &ObjectState) -> ObjectState {
    let mut out = a.clone();
    out.join(b).expect("join");
    out
}

/// Lines and the same lines in another order, some of them twice.
fn reordered() -> impl Strategy<Value = (Vec<LogLine>, Vec<LogLine>)> {
    scenario()
        .prop_flat_map(|lines| {
            let len = lines.len();
            (Just(lines), vec(0..len, 0..4))
        })
        .prop_flat_map(|(lines, twice)| {
            let mut order = lines.clone();
            order.extend(twice.iter().map(|&index| lines[index].clone()));
            (Just(lines), Just(order).prop_shuffle())
        })
}

/// Lines and a mask that picks some of them.
fn with_mask() -> impl Strategy<Value = (Vec<LogLine>, Vec<bool>)> {
    scenario().prop_flat_map(|lines| {
        let len = lines.len();
        (Just(lines), vec(any::<bool>(), len))
    })
}

/// Lines and for each a group from 0 to 2.
fn in_groups() -> impl Strategy<Value = (Vec<LogLine>, Vec<usize>)> {
    scenario().prop_flat_map(|lines| {
        let len = lines.len();
        (Just(lines), vec(0..3_usize, len))
    })
}

/// Document ids from small to large; the document is the largest, so every other one is
/// a valid `alias`.
const DOCUMENTS: [&str; 4] = [
    "urn:uuid:01937c1d-0000-7000-8000-000000000001",
    "urn:uuid:01937c1d-0000-7000-8000-000000000002",
    "urn:uuid:01937c1d-0000-7000-8000-000000000003",
    "urn:uuid:01937c1d-0000-7000-8000-000000000009",
];
const PATHS: [&str; 3] = ["a.pdf", "b/a.pdf", "c.pdf"];
const SHAS: [&str; 3] = [
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
];

/// One change of a document before it gets its time.
#[derive(Debug, Clone)]
enum DocumentChange {
    Put {
        path: usize,
        versions: Vec<usize>,
        alias: Option<usize>,
    },
    Path(usize),
    Alias(Option<usize>),
    Versions(Option<Vec<usize>>),
    Add(usize),
    Remove(usize, Vec<usize>),
    Del,
    Restore,
    Purge,
}

fn document_change() -> impl Strategy<Value = DocumentChange> {
    let alias = || proptest::option::of(0..DOCUMENTS.len() - 1);
    prop_oneof![
        4 => (0..PATHS.len(), vec(0..SHAS.len(), 0..3), alias())
            .prop_map(|(path, versions, alias)| DocumentChange::Put { path, versions, alias }),
        3 => (0..PATHS.len()).prop_map(DocumentChange::Path),
        6 => alias().prop_map(DocumentChange::Alias),
        2 => proptest::option::of(vec(0..SHAS.len(), 0..3)).prop_map(DocumentChange::Versions),
        5 => (0..SHAS.len()).prop_map(DocumentChange::Add),
        5 => (0..SHAS.len(), vec(0..REFS, 0..3)).prop_map(|(sha, adds)| DocumentChange::Remove(sha, adds)),
        2 => Just(DocumentChange::Del),
        2 => Just(DocumentChange::Restore),
        1 => Just(DocumentChange::Purge),
    ]
}

fn sha_list(versions: &[usize]) -> Value {
    let mut list: Vec<&str> = versions.iter().map(|&sha| SHAS[sha]).collect();
    list.sort_unstable();
    list.dedup();
    json!(list)
}

/// Whether a document change adds the version `sha`.
fn adds_version(change: &DocumentChange, sha: usize) -> bool {
    match change {
        DocumentChange::Add(added) => *added == sha,
        DocumentChange::Put { versions, .. } | DocumentChange::Versions(Some(versions)) => {
            versions.contains(&sha)
        }
        _ => false,
    }
}

/// Lines of one document from up to four devices, timed like [`scenario`].
fn document_scenario() -> impl Strategy<Value = Vec<LogLine>> {
    vec((document_change(), 0..6_u64, 0..4_u8), 1..12).prop_map(|changes| {
        let times: Vec<Hlc> = changes
            .iter()
            .enumerate()
            .map(|(index, (_, millis, dev))| Hlc {
                millis: *millis,
                counter: u32::try_from(index).expect("index"),
                device: device(*dev),
            })
            .collect();
        let added = |reference: &usize, sha: usize| {
            let fitting: Vec<usize> = (0..changes.len())
                .filter(|&index| adds_version(&changes[index].0, sha))
                .collect();
            if *reference < FITTING && !fitting.is_empty() {
                times[fitting[reference % fitting.len()]]
            } else {
                times[reference % times.len()]
            }
        };
        let document = DOCUMENTS[DOCUMENTS.len() - 1];
        changes
            .iter()
            .zip(&times)
            .map(|((change, _, _), &hlc)| {
                let (op, data) = match change {
                    DocumentChange::Put { path, versions, alias } => {
                        let mut data = json!({ "path": PATHS[*path], "sha256": SHAS[0], "size": 10, "pages": 1 });
                        if !versions.is_empty() {
                            data["versions"] = sha_list(versions);
                        }
                        if let Some(alias) = alias {
                            data["alias"] = Value::from(DOCUMENTS[*alias]);
                        }
                        (Op::Put, Some(data))
                    }
                    DocumentChange::Path(path) => (Op::Patch, Some(json!({ "path": PATHS[*path] }))),
                    DocumentChange::Alias(alias) => (
                        Op::Patch,
                        Some(json!({ "alias": alias.map(|alias| DOCUMENTS[alias]) })),
                    ),
                    DocumentChange::Versions(versions) => (
                        Op::Patch,
                        Some(json!({ "versions": versions.as_ref().map(|list| sha_list(list)) })),
                    ),
                    DocumentChange::Add(sha) => (Op::Add, Some(json!({ "value": SHAS[*sha] }))),
                    DocumentChange::Remove(sha, adds) => {
                        let adds: Vec<Hlc> = adds.iter().map(|r| added(r, *sha)).collect();
                        (Op::Remove, Some(json!({ "value": SHAS[*sha], "adds": adds })))
                    }
                    DocumentChange::Del => (Op::Del, None),
                    DocumentChange::Restore => (Op::Restore, None),
                    DocumentChange::Purge => (Op::Purge, None),
                };
                let line = LogLine {
                    v: 1,
                    seq: 1,
                    op,
                    t: ObjectType::Document,
                    id: id(document),
                    doc: None,
                    hlc,
                    base: None,
                    data: data.map(|data| match data {
                        Value::Object(map) => map,
                        _ => Map::new(),
                    }),
                    extra: Map::new(),
                };
                line.validate().expect("valid document line");
                line
            })
            .collect()
    })
}

fn document_state<'a>(lines: impl IntoIterator<Item = &'a LogLine>) -> ObjectState {
    let mut state = ObjectState::new(ObjectType::Document, id(DOCUMENTS[DOCUMENTS.len() - 1]));
    for line in lines {
        state.apply(line).expect("apply");
    }
    state
}

/// Document lines, the same lines in another order with some twice, and a group per line.
fn document_cases() -> impl Strategy<Value = (Vec<LogLine>, Vec<LogLine>, Vec<usize>)> {
    document_scenario()
        .prop_flat_map(|lines| {
            let len = lines.len();
            (Just(lines), vec(0..len, 0..4), vec(0..3_usize, len))
        })
        .prop_flat_map(|(lines, twice, groups)| {
            let mut order = lines.clone();
            order.extend(twice.iter().map(|&index| lines[index].clone()));
            (Just(lines), Just(order).prop_shuffle(), Just(groups))
        })
}

proptest! {
    #[test]
    fn documents_merge_like_annotations((lines, order, groups) in document_cases()) {
        let all = document_state(&lines);
        prop_assert_eq!(&document_state(&order), &all);
        // The alias is the smallest a line named, as long as the document is not purged.
        let named = lines.iter().filter_map(|line| line.data.as_ref()?.get("alias")?.as_str().map(id)).min();
        if all.fields().is_some() {
            prop_assert_eq!(all.alias(), named);
        }
        let group = |n: usize| document_state(lines.iter().zip(&groups).filter(|(_, g)| **g == n).map(|(line, _)| line));
        let (a, b, c) = (group(0), group(1), group(2));
        prop_assert_eq!(joined(&a, &b), joined(&b, &a));
        prop_assert_eq!(joined(&joined(&a, &b), &c), joined(&a, &joined(&b, &c)));
        prop_assert_eq!(joined(&a, &a), a.clone());
        prop_assert_eq!(joined(&joined(&a, &b), &c), all.clone());
        for line in &lines {
            let mut applied = a.clone();
            applied.apply(line).expect("apply");
            prop_assert_eq!(applied, joined(&a, &document_state([line])));
        }
        let text = serde_json::to_string(&all).expect("write");
        let back: ObjectState = serde_json::from_str(&text).expect("read");
        prop_assert_eq!(back, all);
    }

    #[test]
    fn any_order_and_lines_read_twice_give_the_same_state((lines, order) in reordered()) {
        prop_assert_eq!(state(&order), state(&lines));
        let mut reversed = lines.clone();
        reversed.reverse();
        prop_assert_eq!(state(&reversed), state(&lines));
    }

    #[test]
    fn gaps_give_the_same_state_in_two_orders_and_fill_up_later((lines, mask) in with_mask()) {
        let picked: Vec<&LogLine> = lines.iter().zip(&mask).filter(|(_, keep)| **keep).map(|(line, _)| line).collect();
        let missing: Vec<&LogLine> = lines.iter().zip(&mask).filter(|(_, keep)| !**keep).map(|(line, _)| line).collect();
        let forward = state(picked.iter().copied());
        let backward = state(picked.iter().rev().copied());
        prop_assert_eq!(&forward, &backward);
        // The lines that arrive later fill the gaps.
        let mut later = forward;
        for line in missing {
            later.apply(line).expect("apply");
        }
        prop_assert_eq!(later, state(&lines));
    }

    #[test]
    fn join_is_commutative_associative_and_idempotent((lines, groups) in in_groups()) {
        let group = |n: usize| state(lines.iter().zip(&groups).filter(|(_, g)| **g == n).map(|(line, _)| line));
        let (a, b, c) = (group(0), group(1), group(2));
        prop_assert_eq!(joined(&a, &b), joined(&b, &a));
        prop_assert_eq!(joined(&joined(&a, &b), &c), joined(&a, &joined(&b, &c)));
        prop_assert_eq!(joined(&a, &a), a.clone());
        prop_assert_eq!(joined(&joined(&a, &b), &c), state(&lines));
        // Joining a state that is already contained changes nothing.
        let mut all = state(&lines);
        prop_assert!(!all.join(&b).expect("join"));
    }

    #[test]
    fn apply_is_join_with_the_state_of_the_one_line((lines, mask) in with_mask()) {
        let base = state(lines.iter().zip(&mask).filter(|(_, keep)| **keep).map(|(line, _)| line));
        for line in &lines {
            let mut applied = base.clone();
            let applied_changed = applied.apply(line).expect("apply");
            let mut one = empty();
            one.apply(line).expect("one line");
            let mut via_join = base.clone();
            let join_changed = via_join.join(&one).expect("join");
            prop_assert_eq!(&applied, &via_join);
            prop_assert_eq!(applied_changed, join_changed);
            prop_assert_eq!(applied_changed, applied != base);
        }
    }

    #[test]
    fn the_state_survives_writing_and_reading(lines in scenario()) {
        let merged = state(&lines);
        let text = serde_json::to_string(&merged).expect("write");
        let back: ObjectState = serde_json::from_str(&text).expect("read");
        prop_assert_eq!(back, merged);
    }
}
