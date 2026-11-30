//! Table tests of the merge rules of data concept 6.3. Every case applies its lines in
//! every order and expects the same state each time.
//!
//! The cases for connections on the canvas (`edge`) and reviews follow with their types
//! in #62 and #67, the documents of a study project as a set in #60.

use annotate_model::readpos::latest;
use annotate_model::{
    DeviceId, Hlc, LogLine, MergeError, ObjectId, ObjectState, ObjectStatus, ObjectType, Op,
    ReadPos,
};
use serde_json::{Map, Value, json};

const ANNOTATION: &str = "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f";
const DOC: &str = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b";
const NODE: &str = "urn:uuid:01937c22-0000-7000-8000-000000000001";

fn device(n: u8) -> DeviceId {
    format!("01937b00-0000-7000-8000-0000000000{n:02x}")
        .parse()
        .expect("device")
}

/// Time `millis` on device `n`.
fn at(millis: u64, n: u8) -> Hlc {
    Hlc {
        millis,
        counter: 0,
        device: device(n),
    }
}

fn id(text: &str) -> ObjectId {
    text.parse().expect("id")
}

fn line(op: Op, t: ObjectType, object: &str, hlc: Hlc, data: Option<Value>) -> LogLine {
    let doc = matches!(
        t,
        ObjectType::Annotation | ObjectType::Anchor | ObjectType::Readpos
    )
    .then(|| id(DOC));
    LogLine {
        v: 1,
        seq: 1,
        op,
        t,
        id: id(object),
        doc,
        hlc,
        base: None,
        data: data.map(|value| match value {
            Value::Object(map) => map,
            other => panic!("data is no object: {other}"),
        }),
        extra: Map::new(),
    }
}

/// A line on the annotation.
fn ann(op: Op, hlc: Hlc, data: Option<Value>) -> LogLine {
    line(op, ObjectType::Annotation, ANNOTATION, hlc, data)
}

fn put(hlc: Hlc, data: Value) -> LogLine {
    ann(Op::Put, hlc, Some(data))
}

fn patch(hlc: Hlc, data: Value) -> LogLine {
    ann(Op::Patch, hlc, Some(data))
}

fn op(op: Op, hlc: Hlc) -> LogLine {
    ann(op, hlc, None)
}

fn add(hlc: Hlc, tag: &str) -> LogLine {
    ann(Op::Add, hlc, Some(json!({ "value": tag })))
}

fn remove(hlc: Hlc, tag: &str, adds: &[Hlc]) -> LogLine {
    ann(Op::Remove, hlc, Some(json!({ "value": tag, "adds": adds })))
}

/// A note change that names the versions it replaces.
fn note(hlc: Hlc, text: &str, base: &[Hlc]) -> LogLine {
    let mut line = patch(hlc, json!({ "body": body(text) }));
    line.base = Some(base.to_vec());
    line
}

fn body(text: &str) -> Value {
    json!([{ "type": "TextualBody", "format": "text/markdown", "purpose": "commenting", "value": text }])
}

/// A valid annotation as `data` of a `put`.
fn annotation(color: &str, tags: &[&str], text: Option<&str>) -> Value {
    let mut data = json!({
        "@context": ["http://www.w3.org/ns/anno.jsonld", { "aa": "https://staude.net/ns/amiscara-annotate/v1#" }],
        "id": ANNOTATION,
        "type": "Annotation",
        "motivation": "highlighting",
        "created": "2026-11-20T14:03:11Z",
        "creator": { "type": "Person", "aa:device": "urn:uuid:01937b00-0000-7000-8000-000000000001" },
        "target": { "source": DOC, "selector": [{ "type": "FragmentSelector", "value": "page=12" }] },
        "aa:style": { "kind": "highlight", "color": color },
    });
    if !tags.is_empty() {
        data["aa:tags"] = json!(tags);
    }
    if let Some(text) = text {
        data["body"] = body(text);
    }
    data
}

fn style(color: &str) -> Value {
    json!({ "kind": "highlight", "color": color })
}

/// Calls `visit` with every order of `items` (Heap's algorithm).
fn permutations<T: Clone>(items: &[T], visit: &mut dyn FnMut(&[T])) {
    fn heap<T>(k: usize, items: &mut [T], visit: &mut dyn FnMut(&[T])) {
        if k <= 1 {
            visit(items);
            return;
        }
        heap(k - 1, items, visit);
        for i in 0..k - 1 {
            if k.is_multiple_of(2) {
                items.swap(i, k - 1);
            } else {
                items.swap(0, k - 1);
            }
            heap(k - 1, items, visit);
        }
    }
    let mut items = items.to_vec();
    heap(items.len(), &mut items, visit);
}

/// The state after all lines, the same in every order.
fn merged(lines: &[LogLine]) -> ObjectState {
    let (t, object) = (lines[0].t.clone(), lines[0].id);
    let mut first: Option<ObjectState> = None;
    permutations(lines, &mut |order| {
        let mut state = ObjectState::new(t.clone(), object);
        for line in order {
            state.apply(line).expect("apply");
        }
        match &first {
            None => first = Some(state),
            Some(expected) => assert_eq!(&state, expected, "order {order:#?}"),
        }
    });
    first.expect("lines")
}

fn field(state: &ObjectState, key: &str) -> Option<Value> {
    state.fields().expect("fields").get(key).cloned()
}

#[test]
fn put_sets_all_fields_and_later_fields_stay() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("alt"))),
        patch(at(5, 2), json!({ "aa:style": style("#FF3B30") })),
        patch(at(20, 2), json!({ "modified": "2026-11-20T14:05:00Z" })),
    ]);
    assert_eq!(state.status(), ObjectStatus::Live);
    // The earlier patch loses against the put, the later field stays.
    assert_eq!(field(&state, "aa:style"), Some(style("#FFD60A")));
    assert_eq!(
        field(&state, "modified"),
        Some(json!("2026-11-20T14:05:00Z"))
    );
    let read = state.annotation().expect("annotation");
    assert_eq!(read.style.color.as_deref(), Some("#FFD60A"));
}

#[test]
fn put_removes_fields_of_earlier_lines_it_does_not_name() {
    let state = merged(&[
        patch(
            at(5, 2),
            json!({ "aa:pdf": { "nm": "aa-1", "origin": "app" } }),
        ),
        put(at(10, 1), annotation("#FFD60A", &[], None)),
    ]);
    assert_eq!(field(&state, "aa:pdf"), None);
}

#[test]
fn patch_wins_per_field_and_null_removes() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Notiz"))),
        patch(at(20, 1), json!({ "aa:style": style("#34C759") })),
        patch(
            at(15, 2),
            json!({ "aa:style": style("#FF3B30"), "modified": "2026-11-20T14:05:00Z" }),
        ),
        patch(at(30, 2), json!({ "body": null })),
    ]);
    assert_eq!(field(&state, "aa:style"), Some(style("#34C759")));
    assert_eq!(
        field(&state, "modified"),
        Some(json!("2026-11-20T14:05:00Z"))
    );
    assert_eq!(field(&state, "body"), None);
}

#[test]
fn field_time_names_the_line_that_set_a_field_last() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], None)),
        patch(at(20, 2), json!({ "aa:style": style("#34C759") })),
        patch(
            at(15, 3),
            json!({ "aa:style": style("#FF453A"), "body": null }),
        ),
    ]);
    assert_eq!(state.field_time("aa:style"), Some(at(20, 2)));
    // A removed field still has its time; a field no line named has none.
    assert_eq!(state.field_time("body"), Some(at(15, 3)));
    assert_eq!(state.field_time("aa:geometry"), None);
    let mut purged = state.clone();
    purged
        .apply(&op(Op::Purge, at(30, 1)))
        .expect("purge applies");
    assert_eq!(purged.field_time("aa:style"), None);
}

#[test]
fn style_is_one_field() {
    // Color on one device, opacity on the other: one change wins as a whole.
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], None)),
        patch(
            at(20, 1),
            json!({ "aa:style": { "kind": "highlight", "color": "#34C759" } }),
        ),
        patch(
            at(21, 2),
            json!({ "aa:style": { "kind": "highlight", "color": "#FFD60A", "opacity": 0.4 } }),
        ),
    ]);
    assert_eq!(
        field(&state, "aa:style"),
        Some(json!({ "kind": "highlight", "color": "#FFD60A", "opacity": 0.4 }))
    );
}

#[test]
fn same_time_keeps_the_larger_json_text() {
    let state = merged(&[
        patch(at(20, 1), json!({ "aa:style": style("#000001") })),
        patch(at(20, 1), json!({ "aa:style": style("#000002") })),
        patch(at(20, 1), json!({ "modified": null })),
        patch(at(20, 1), json!({ "modified": "2026-11-20T14:05:00Z" })),
    ]);
    assert_eq!(field(&state, "aa:style"), Some(style("#000002")));
    assert_eq!(
        field(&state, "modified"),
        Some(json!("2026-11-20T14:05:00Z"))
    );
}

#[test]
fn patch_before_put_waits_for_the_put() {
    let lines = [
        patch(at(20, 2), json!({ "aa:style": style("#34C759") })),
        put(at(10, 1), annotation("#FFD60A", &[], None)),
    ];
    let mut early = ObjectState::new(ObjectType::Annotation, id(ANNOTATION));
    early.apply(&lines[0]).expect("patch");
    assert_eq!(early.status(), ObjectStatus::Incomplete);
    assert_eq!(early.annotation(), None);
    let state = merged(&lines);
    assert_eq!(state.status(), ObjectStatus::Live);
    assert_eq!(field(&state, "aa:style"), Some(style("#34C759")));
}

#[test]
fn different_tags_on_two_devices_both_stay() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &["klausur"], None)),
        add(at(20, 1), "statistik"),
        add(at(21, 2), "varianz"),
    ]);
    assert_eq!(state.tags(), ["klausur", "statistik", "varianz"]);
    assert_eq!(
        field(&state, "aa:tags"),
        Some(json!(["klausur", "statistik", "varianz"]))
    );
    let read = state.annotation().expect("annotation");
    assert_eq!(
        read.tags,
        Some(vec!["klausur".into(), "statistik".into(), "varianz".into()])
    );
}

#[test]
fn removing_a_tag_keeps_the_same_tag_added_elsewhere_at_the_same_time() {
    let state = merged(&[
        add(at(20, 1), "statistik"),
        add(at(21, 2), "statistik"),
        // Device 1 removes the tag it has seen; device 2's add stays.
        remove(at(30, 1), "statistik", &[at(20, 1)]),
    ]);
    assert_eq!(state.tags(), ["statistik"]);

    let gone = merged(&[
        add(at(20, 1), "statistik"),
        add(at(21, 2), "statistik"),
        remove(at(30, 1), "statistik", &[at(20, 1), at(21, 2)]),
    ]);
    assert!(gone.tags().is_empty());
    assert_eq!(field(&gone, "aa:tags"), None);
}

#[test]
fn tag_adds_name_the_live_additions_of_a_tag() {
    let cases: [(&str, Vec<LogLine>, &str, Vec<Hlc>); 5] = [
        (
            "no tag",
            vec![put(at(10, 1), annotation("#FFD60A", &[], None))],
            "statistik",
            vec![],
        ),
        (
            "set by the put",
            vec![put(at(10, 1), annotation("#FFD60A", &["klausur"], None))],
            "klausur",
            vec![at(10, 1)],
        ),
        (
            "two devices, earliest first",
            vec![
                add(at(21, 2), "statistik"),
                add(at(20, 1), "statistik"),
                add(at(22, 1), "varianz"),
            ],
            "statistik",
            vec![at(20, 1), at(21, 2)],
        ),
        (
            "one removed",
            vec![
                add(at(20, 1), "statistik"),
                add(at(21, 2), "statistik"),
                remove(at(30, 1), "statistik", &[at(20, 1)]),
            ],
            "statistik",
            vec![at(21, 2)],
        ),
        (
            "below the tags as a whole",
            vec![
                add(at(15, 2), "alt"),
                patch(at(20, 1), json!({ "aa:tags": ["neu"] })),
            ],
            "alt",
            vec![],
        ),
    ];
    for (name, lines, tag, expected) in cases {
        assert_eq!(merged(&lines).tag_adds(tag), expected, "{name}");
    }
}

#[test]
fn remove_before_add_stays_removed() {
    let lines = [
        remove(at(30, 1), "statistik", &[at(20, 2)]),
        add(at(20, 2), "statistik"),
    ];
    let mut state = ObjectState::new(ObjectType::Annotation, id(ANNOTATION));
    assert!(state.apply(&lines[0]).expect("remove"));
    assert!(!state.apply(&lines[1]).expect("add"), "add already removed");
    assert!(merged(&lines).tags().is_empty());
}

#[test]
fn remove_names_only_elements_of_its_tag() {
    let state = merged(&[
        add(at(20, 1), "statistik"),
        remove(at(30, 1), "varianz", &[at(20, 1)]),
    ]);
    assert_eq!(state.tags(), ["statistik"]);
}

#[test]
fn tags_as_a_whole_replace_all_earlier_ones() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &["klausur"], None)),
        add(at(15, 2), "alt"),
        patch(at(20, 1), json!({ "aa:tags": ["neu", "klausur"] })),
        add(at(25, 2), "später"),
    ]);
    assert_eq!(state.tags(), ["klausur", "neu", "später"]);

    let cleared = merged(&[
        add(at(15, 2), "alt"),
        patch(at(20, 1), json!({ "aa:tags": null })),
    ]);
    assert!(cleared.tags().is_empty());

    // A put without aa:tags sets no tags as a whole.
    let put_clears = merged(&[
        add(at(5, 2), "alt"),
        put(at(10, 1), annotation("#FFD60A", &[], None)),
    ]);
    assert!(put_clears.tags().is_empty());
}

#[test]
fn tags_are_ordered_by_the_time_they_were_first_added() {
    let state = merged(&[
        add(at(30, 1), "a"),
        add(at(10, 2), "c"),
        add(at(20, 1), "b"),
        add(at(40, 2), "c"),
    ]);
    assert_eq!(state.tags(), ["c", "b", "a"]);
}

#[test]
fn del_against_later_patch_stays_deleted() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], None)),
        op(Op::Del, at(20, 1)),
        patch(at(30, 2), json!({ "aa:style": style("#34C759") })),
    ]);
    assert_eq!(state.status(), ObjectStatus::Deleted { since: at(20, 1) });
    // The patch changes the fields in the trash.
    assert_eq!(field(&state, "aa:style"), Some(style("#34C759")));
    assert!(state.annotation().is_some());
}

#[test]
fn restore_after_del_restores_restore_before_del_does_not() {
    let restored = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], None)),
        op(Op::Del, at(20, 1)),
        op(Op::Restore, at(30, 2)),
    ]);
    assert_eq!(restored.status(), ObjectStatus::Live);

    let deleted = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], None)),
        op(Op::Restore, at(15, 2)),
        op(Op::Del, at(20, 1)),
    ]);
    assert_eq!(deleted.status(), ObjectStatus::Deleted { since: at(20, 1) });

    // Deleted again after the restore.
    let again = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], None)),
        op(Op::Del, at(20, 1)),
        op(Op::Restore, at(30, 2)),
        op(Op::Del, at(40, 1)),
    ]);
    assert_eq!(again.status(), ObjectStatus::Deleted { since: at(40, 1) });
}

#[test]
fn purge_ignores_earlier_and_later_lines() {
    let state = merged(&[
        put(
            at(10, 1),
            annotation("#FFD60A", &["klausur"], Some("Notiz")),
        ),
        add(at(15, 2), "statistik"),
        op(Op::Purge, at(20, 1)),
        patch(at(30, 2), json!({ "aa:style": style("#34C759") })),
        op(Op::Restore, at(40, 2)),
    ]);
    assert_eq!(state.status(), ObjectStatus::Purged { at: at(20, 1) });
    assert_eq!(state.fields(), None);
    assert!(state.tags().is_empty());
    assert_eq!(state.annotation(), None);
    assert_eq!(state.doc(), None);
    assert!(state.other_versions().is_empty());

    // Only an earlier purge still changes the tombstone; a device long offline brings
    // nothing back.
    let mut tombstone = state.clone();
    assert!(
        !tombstone
            .apply(&put(at(5, 3), annotation("#FFD60A", &[], None)))
            .expect("put")
    );
    assert!(!tombstone.apply(&op(Op::Purge, at(25, 2))).expect("purge"));
    // Also a line without the content the merge needs is ignored.
    assert_eq!(tombstone.apply(&ann(Op::Add, at(26, 2), None)), Ok(false));
    assert!(tombstone.apply(&op(Op::Purge, at(18, 2))).expect("purge"));
    assert_eq!(tombstone.status(), ObjectStatus::Purged { at: at(18, 2) });

    // A purged state empties the other one when joined.
    let mut live = merged(&[put(at(10, 1), annotation("#FFD60A", &[], None))]);
    assert!(live.join(&state).expect("join"));
    assert_eq!(live, state);
}

#[test]
fn note_changed_on_two_devices_offers_the_other_version() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        note(at(20, 1), "Mac", &[at(10, 1)]),
        note(at(25, 2), "iPad", &[at(10, 1)]),
    ]);
    // The later version is valid, the earlier one is offered.
    assert_eq!(field(&state, "body"), Some(body("iPad")));
    assert_eq!(state.other_versions(), [(at(20, 1), Some(body("Mac")))]);
}

#[test]
fn note_versions_without_base_are_replaced_by_later_ones_of_the_same_device() {
    // Lines written before base existed: only later versions of the same device replace.
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        patch(at(20, 1), json!({ "body": body("Zweite") })),
        patch(at(25, 2), json!({ "body": body("iPad") })),
    ]);
    assert_eq!(state.other_versions(), [(at(20, 1), Some(body("Zweite")))]);

    let one_device = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        patch(at(20, 1), json!({ "body": body("Zweite") })),
        patch(at(30, 1), json!({ "body": body("Dritte") })),
    ]);
    assert!(one_device.other_versions().is_empty());
}

#[test]
fn note_versions_named_in_base_and_dropped_ones_are_not_offered() {
    // Sequential edits on two devices name the version they saw.
    let sequential = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        note(at(20, 2), "iPad", &[at(10, 1)]),
        note(at(30, 1), "Mac", &[at(20, 2)]),
    ]);
    assert!(sequential.other_versions().is_empty());

    // Dropping the other version on the device of the valid one: a patch with the
    // valid text that names both. Only base replaces the version of the other device.
    let edits = [
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        note(at(20, 1), "Mac", &[at(10, 1)]),
        note(at(25, 2), "iPad", &[at(10, 1)]),
    ];
    let mut lines = edits.to_vec();
    lines.push(note(at(40, 2), "iPad", &[at(20, 1), at(25, 2)]));
    let dropped = merged(&lines);
    assert!(dropped.other_versions().is_empty());
    assert_eq!(field(&dropped, "body"), Some(body("iPad")));
    let mut lines = edits.to_vec();
    lines.push(note(at(40, 2), "iPad", &[at(25, 2)]));
    let kept = merged(&lines);
    assert_eq!(kept.other_versions(), [(at(20, 1), Some(body("Mac")))]);

    // Removing the note on one device while the other edits: the empty note is a
    // version too.
    let removed = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        patch(at(20, 1), json!({ "body": null })),
        note(at(25, 2), "iPad", &[at(10, 1)]),
    ]);
    assert_eq!(removed.other_versions(), [(at(20, 1), None)]);

    // Equal text is no other version.
    let equal = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        note(at(20, 1), "Gleich", &[at(10, 1)]),
        note(at(25, 2), "Gleich", &[at(10, 1)]),
    ]);
    assert!(equal.other_versions().is_empty());
}

#[test]
fn a_later_put_replaces_the_versions_before_it() {
    let state = merged(&[
        note(at(20, 1), "Mac", &[]),
        note(at(25, 2), "iPad", &[]),
        put(at(30, 3), annotation("#FFD60A", &[], Some("Neu"))),
    ]);
    assert!(state.other_versions().is_empty());
    assert_eq!(field(&state, "body"), Some(body("Neu")));
}

#[test]
fn position_on_the_canvas_is_one_field() {
    let node = |op, hlc, data| line(op, ObjectType::Node, NODE, hlc, Some(data));
    let state = merged(&[
        node(
            Op::Put,
            at(10, 1),
            json!({ "position": { "x": 0, "y": 0, "w": 100, "h": 50 } }),
        ),
        node(
            Op::Patch,
            at(20, 1),
            json!({ "position": { "x": 40, "y": 0, "w": 100, "h": 50 } }),
        ),
        node(
            Op::Patch,
            at(21, 2),
            json!({ "position": { "x": 0, "y": 80, "w": 100, "h": 50 } }),
        ),
    ]);
    // Not x from one device and y from the other.
    assert_eq!(
        field(&state, "position"),
        Some(json!({ "x": 0, "y": 80, "w": 100, "h": 50 }))
    );
}

/// Three document ids, `DOC_1` the smallest.
const DOC_1: &str = "urn:uuid:01937c1d-0000-7000-8000-000000000001";
const DOC_2: &str = "urn:uuid:01937c1d-0000-7000-8000-000000000002";
const DOC_3: &str = "urn:uuid:01937c1d-0000-7000-8000-000000000003";
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

/// A line on the document `DOC_3`.
fn document(op: Op, hlc: Hlc, data: Option<Value>) -> LogLine {
    line(op, ObjectType::Document, DOC_3, hlc, data)
}

fn document_data(path: &str) -> Value {
    json!({ "path": path, "sha256": SHA_A, "size": 1200, "pages": 3, "versions": [SHA_A] })
}

#[test]
fn document_alias_keeps_the_smallest_id_whatever_the_time() {
    let lines = [
        document(Op::Put, at(5, 1), Some(document_data("a.pdf"))),
        // Two devices point the document to two other ids; the later points higher.
        document(Op::Patch, at(30, 2), Some(json!({ "alias": DOC_2 }))),
        document(Op::Patch, at(10, 1), Some(json!({ "alias": DOC_1 }))),
        // A later `put` and `null` do not remove it.
        document(Op::Put, at(50, 3), Some(document_data("b.pdf"))),
        document(Op::Patch, at(60, 3), Some(json!({ "alias": null }))),
    ];
    for line in &lines {
        line.validate().expect("valid line");
    }
    let state = merged(&lines);
    assert_eq!(state.alias(), Some(id(DOC_1)));
    assert_eq!(field(&state, "alias"), Some(Value::from(DOC_1)));
    assert_eq!(field(&state, "path"), Some(Value::from("b.pdf")));
    assert_eq!(state.status(), ObjectStatus::Live);

    // Joining the states of two devices gives the same id, in both directions.
    let mut first = merged(&lines[..2]);
    let second = merged(&lines[2..]);
    let mut back = second.clone();
    first.join(&second).expect("join");
    back.join(&merged(&lines[..2])).expect("join");
    assert_eq!(first, state);
    assert_eq!(back, state);

    // An alias to a larger id or to itself breaks the format and is not merged.
    for bad in [DOC_3, "urn:uuid:01937c1d-0000-7000-8000-000000000004"] {
        let wrong = document(Op::Patch, at(70, 1), Some(json!({ "alias": bad })));
        assert!(wrong.validate().is_err(), "{bad}");
        let mut copy = state.clone();
        assert!(matches!(copy.apply(&wrong), Err(MergeError::Invalid(_))));
        assert_eq!(copy, state);
    }
    // After `purge` the alias is gone with the rest.
    let mut purged = state;
    purged
        .apply(&document(Op::Purge, at(80, 1), None))
        .expect("purge");
    assert_eq!(purged.alias(), None);
}

#[test]
fn document_versions_of_two_devices_are_a_set() {
    let lines = [
        document(Op::Put, at(10, 1), Some(document_data("a.pdf"))),
        document(Op::Add, at(20, 1), Some(json!({ "value": SHA_B }))),
        document(Op::Add, at(20, 2), Some(json!({ "value": SHA_C }))),
        document(
            Op::Remove,
            at(25, 2),
            Some(json!({ "value": SHA_A, "adds": [at(10, 1)] })),
        ),
        // Renaming on a third device keeps the versions.
        document(Op::Patch, at(30, 3), Some(json!({ "path": "neu/a.pdf" }))),
    ];
    for line in &lines {
        line.validate().expect("valid line");
    }
    let state = merged(&lines);
    assert_eq!(state.tags(), [SHA_B, SHA_C]);
    assert_eq!(field(&state, "versions"), Some(json!([SHA_B, SHA_C])));
    assert_eq!(field(&state, "path"), Some(Value::from("neu/a.pdf")));
    assert_eq!(state.alias(), None);
    assert_eq!(field(&state, "alias"), None);

    // A version that is no SHA-256 breaks the format.
    let wrong = document(Op::Add, at(40, 1), Some(json!({ "value": "klausur" })));
    assert!(wrong.validate().is_err());
}

#[test]
fn lines_of_unknown_operations_and_types_are_not_applied() {
    let mut state = merged(&[put(at(10, 1), annotation("#FFD60A", &[], None))]);
    let before = state.clone();
    let moved = ann(
        Op::Other("move".into()),
        at(20, 1),
        Some(json!({ "page": 3 })),
    );
    assert_eq!(state.apply(&moved), Ok(false));

    let sketch_id = "urn:uuid:01937c20-1111-7222-8333-444455556666";
    let sketch_type = ObjectType::Other("sketch".into());
    let mut sketch = ObjectState::new(sketch_type.clone(), id(sketch_id));
    let sketch_line = line(Op::Put, sketch_type, sketch_id, at(20, 1), Some(json!({})));
    assert_eq!(sketch.apply(&sketch_line), Ok(false));
    assert_eq!(sketch.status(), ObjectStatus::Incomplete);

    // Sets of other types come with their type.
    let mut node = ObjectState::new(ObjectType::Node, id(NODE));
    let tag = line(
        Op::Add,
        ObjectType::Node,
        NODE,
        at(20, 1),
        Some(json!({ "value": "x" })),
    );
    assert_eq!(node.apply(&tag), Ok(false));
    assert_eq!(state, before);
}

#[test]
fn wrong_object_and_missing_content_leave_the_state_unchanged() {
    let mut state = merged(&[put(at(10, 1), annotation("#FFD60A", &["klausur"], None))]);
    let before = state.clone();
    let other = line(Op::Del, ObjectType::Annotation, NODE, at(20, 1), None);
    assert_eq!(
        state.apply(&other),
        Err(MergeError::WrongObject {
            t: ObjectType::Annotation,
            id: id(NODE)
        })
    );
    let anchor = line(Op::Del, ObjectType::Anchor, ANNOTATION, at(20, 1), None);
    assert!(matches!(
        state.apply(&anchor),
        Err(MergeError::WrongObject { .. })
    ));
    let node = ObjectState::new(ObjectType::Node, id(NODE));
    assert!(matches!(
        state.join(&node),
        Err(MergeError::WrongObject { .. })
    ));
    for bad in [
        ann(Op::Add, at(20, 1), Some(json!({ "value": "" }))),
        ann(Op::Add, at(20, 1), None),
        ann(Op::Remove, at(20, 1), Some(json!({ "value": "klausur" }))),
        ann(
            Op::Remove,
            at(20, 1),
            Some(json!({ "value": "klausur", "adds": [1] })),
        ),
        ann(Op::Put, at(20, 1), None),
        patch(
            at(20, 1),
            json!({ "aa:style": style("#34C759"), "aa:tags": "klausur" }),
        ),
    ] {
        assert!(
            matches!(state.apply(&bad), Err(MergeError::Invalid(_))),
            "{bad:?}"
        );
        assert_eq!(state, before);
    }
}

#[test]
fn reading_a_line_twice_changes_nothing() {
    let lines = [
        put(
            at(10, 1),
            annotation("#FFD60A", &["klausur"], Some("Notiz")),
        ),
        add(at(20, 2), "statistik"),
        op(Op::Del, at(30, 1)),
    ];
    let mut state = ObjectState::new(ObjectType::Annotation, id(ANNOTATION));
    for line in &lines {
        assert!(state.apply(line).expect("first"));
    }
    for line in &lines {
        assert!(!state.apply(line).expect("again"));
    }
}

#[test]
fn state_survives_writing_and_reading() {
    let state = merged(&[
        put(
            at(10, 1),
            annotation("#FFD60A", &["klausur"], Some("Erste")),
        ),
        add(at(15, 2), "statistik"),
        remove(at(16, 2), "klausur", &[at(10, 1)]),
        note(at(20, 1), "Mac", &[at(10, 1)]),
        note(at(25, 2), "iPad", &[at(10, 1)]),
        op(Op::Del, at(30, 1)),
    ]);
    let text = serde_json::to_string(&state).expect("write");
    let back: ObjectState = serde_json::from_str(&text).expect("read");
    assert_eq!(back, state);
    assert_eq!(state.doc(), Some(id(DOC)));
}

#[test]
fn a_tag_set_as_a_whole_is_removed_by_the_time_of_its_line() {
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &["klausur"], None)),
        patch(at(20, 2), json!({ "aa:tags": ["statistik"] })),
        remove(at(30, 1), "statistik", &[at(20, 2)]),
        remove(at(31, 3), "klausur", &[at(10, 1)]),
    ]);
    assert!(state.tags().is_empty());

    // The time of an add of another line does not remove it.
    let kept = merged(&[
        put(at(10, 1), annotation("#FFD60A", &["klausur"], None)),
        remove(at(30, 1), "klausur", &[at(11, 1)]),
    ]);
    assert_eq!(kept.tags(), ["klausur"]);
}

#[test]
fn an_earlier_version_arriving_after_a_replaced_later_one_stays_replaced() {
    // Device 2 changed the note twice; its later version is already replaced by device
    // 1. The earlier version of device 2 that arrives last must not come back.
    let state = merged(&[
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        note(at(20, 2), "iPad alt", &[at(10, 1)]),
        note(at(25, 2), "iPad neu", &[at(10, 1)]),
        note(at(30, 1), "Mac", &[at(25, 2)]),
    ]);
    assert!(state.other_versions().is_empty());
    assert_eq!(field(&state, "body"), Some(body("Mac")));
}

#[test]
fn hidden_versions_with_the_valid_text_do_not_come_back_after_the_next_edit() {
    // The Mac drops its own version, keeping the text of the iPad: two versions with
    // the same text, one hidden.
    let mut lines = vec![
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        note(at(20, 1), "Mac", &[at(10, 1)]),
        note(at(25, 2), "iPad", &[at(10, 1)]),
    ];
    let seen = merged(&lines);
    let mut base = seen.base();
    assert_eq!(base, [at(25, 2)]);
    base.extend(seen.other_versions().iter().map(|(hlc, _)| *hlc));
    lines.push(note(at(30, 1), "iPad", &base));
    let dropped = merged(&lines);
    assert!(dropped.other_versions().is_empty());
    assert_eq!(dropped.base(), [at(30, 1)]);

    // Equal text on two devices: both are named, the next edit leaves nothing behind.
    let mut equal = vec![
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        note(at(20, 1), "Gleich", &[at(10, 1)]),
        note(at(25, 2), "Gleich", &[at(10, 1)]),
    ];
    let seen = merged(&equal);
    assert_eq!(seen.base(), [at(25, 2), at(20, 1)]);
    assert_eq!(
        seen.note_versions(),
        [
            (at(25, 2), Some(body("Gleich"))),
            (at(20, 1), Some(body("Gleich")))
        ]
    );
    equal.push(note(at(30, 3), "Neu", &seen.base()));
    assert!(merged(&equal).other_versions().is_empty());

    // Naming only the valid version brings the hidden one back.
    equal.pop();
    equal.push(note(at(30, 3), "Neu", &[at(25, 2)]));
    assert_eq!(
        merged(&equal).other_versions(),
        [(at(20, 1), Some(body("Gleich")))]
    );
}

#[test]
fn latest_times_names_the_latest_time_per_device() {
    // A field set later by device 2, a tag of device 3 removed by device 4, a note of
    // device 1 and the trash of device 5: each device with its latest time the state
    // keeps.
    let mut lines = vec![
        put(at(10, 1), annotation("#FFD60A", &[], Some("Erste"))),
        patch(at(40, 2), json!({ "aa:style": style("#30D158") })),
        add(at(20, 3), "klausur"),
        remove(at(50, 4), "klausur", &[at(20, 3)]),
        note(at(30, 1), "Zweite", &[at(10, 1)]),
        op(Op::Del, at(60, 5)),
    ];
    let state = merged(&lines);
    let times = state.latest_times();
    assert_eq!(times.get(&device(1)), Some(&at(30, 1)));
    assert_eq!(times.get(&device(2)), Some(&at(40, 2)));
    assert_eq!(times.get(&device(3)), Some(&at(20, 3)));
    assert_eq!(times.get(&device(5)), Some(&at(60, 5)));
    // A `remove` keeps the times of the additions it names, not its own: no later
    // change has to win against it.
    assert_eq!(times.get(&device(4)), None);
    assert_eq!(times.len(), 4, "{times:?}");

    // After `purge` only the tombstone keeps its time.
    lines.push(op(Op::Purge, at(70, 6)));
    let purged = merged(&lines).latest_times();
    assert_eq!(purged.get(&device(6)), Some(&at(70, 6)));
    assert!(purged.values().all(|hlc| hlc.millis <= 70));

    assert!(
        ObjectState::new(ObjectType::Annotation, id(ANNOTATION))
            .latest_times()
            .is_empty()
    );
}

#[test]
fn readpos_counts_per_device_and_the_latest_is_shown() {
    // Each device writes its own object, always as a whole (data concept 6.3, `readpos`).
    let doc = id(DOC);
    let place = |page: u32| json!({ "page": page, "offset": 0.5, "view": "continuous" });
    let of = |n: u8, lines: &[(u64, u32)]| -> Vec<LogLine> {
        let object = ReadPos::id_for(doc, device(n)).to_string();
        lines
            .iter()
            .map(|(millis, page)| {
                line(
                    Op::Put,
                    ObjectType::Readpos,
                    &object,
                    at(*millis, n),
                    Some(place(*page)),
                )
            })
            .collect()
    };
    let page = |state: &ObjectState| ReadPos::of(state).map(|position| position.page);

    // The Mac reads on to page 47, the iPad leaves page 80 later, then goes back to 12.
    let mac = merged(&of(1, &[(10, 3), (20, 30), (30, 47)]));
    let ipad = merged(&of(2, &[(25, 80), (40, 12)]));
    assert_eq!(page(&mac), Some(47), "the last position of its own device");
    assert_eq!(page(&ipad), Some(12));
    assert_eq!(mac.doc(), Some(doc));

    // The latest over both is the iPad's, though it stands on an earlier page; in any
    // order of the states.
    let states = [mac.clone(), ipad.clone()];
    let shown = latest(&states).expect("latest");
    assert_eq!(shown.id(), ipad.id());
    assert_eq!(
        shown.field_time("page").map(|hlc| hlc.device),
        Some(device(2))
    );
    let reversed = [ipad.clone(), mac.clone()];
    assert_eq!(latest(&reversed).map(ObjectState::id), Some(ipad.id()));

    // A position in the trash does not count; without any there is none.
    let mut deleted = of(2, &[(25, 80), (40, 12)]);
    deleted.push(line(
        Op::Del,
        ObjectType::Readpos,
        &ipad.id().to_string(),
        at(50, 2),
        None,
    ));
    let trashed = merged(&deleted);
    let states = [mac.clone(), trashed];
    assert_eq!(latest(&states).map(ObjectState::id), Some(mac.id()));
    assert!(latest(&[] as &[ObjectState]).is_none());
}
