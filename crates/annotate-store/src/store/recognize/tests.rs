//! Every case of data concept 4: known, renamed and moved, copy, new version, a PDF id
//! shared by templates, missing, and two ids for one file.

use std::sync::Arc;

use annotate_model::{Anchor, ObjectId, ObjectStatus, ObjectType, Op};
use serde_json::{Value, json};

use crate::clock::{WallClock, month_of};
use crate::device::DeviceIdentity;
use crate::documents::{DocumentFacts, MissingDocument, Recognition};
use crate::files::{FileEntry, FileState, LibraryFiles};
use crate::log::{Change, log_path};
use crate::store::LibraryStore;
use crate::testing::lines::{SHA, SHA2, Writer, anchor_data, annotation_data, object};
use crate::testing::{FakeFiles, Folder, ManualClock};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const SHA3: &str = "3f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const FINGERPRINT: &str = "4f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const EMBEDDED: &str = "urn:uuid:01937c1d-0000-7000-8000-0000000000e0";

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

    fn own_lines(&self) -> usize {
        let path = log_path(self.identity.id(), &month_of(self.clock.now_ms()));
        if self.files.exists(&path) {
            self.files.content(&path).lines().count()
        } else {
            0
        }
    }
}

fn facts(path: &str, sha256: &str) -> DocumentFacts {
    DocumentFacts {
        path: path.to_owned(),
        sha256: sha256.to_owned(),
        size: 4096,
        pages: 3,
        pdfid: None,
        fingerprint: None,
        embedded: None,
        content_base: None,
    }
}

fn entry(path: &str) -> FileEntry {
    FileEntry {
        path: path.to_owned(),
        size: 4096,
        modified: 0,
        state: FileState::Local,
    }
}

fn listing(paths: &[&str]) -> Vec<FileEntry> {
    paths.iter().map(|path| entry(path)).collect()
}

fn id(text: &str) -> ObjectId {
    text.parse().expect("id")
}

/// Annotation `n` of `doc`, written by the store.
fn annotate(store: &LibraryStore, doc: ObjectId, n: u8) -> ObjectId {
    let annotation = id(&format!(
        "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e{n:02x}"
    ));
    let mut data = annotation_data(annotation, doc, None);
    data.insert("aa:tags".into(), json!(["klausur"]));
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

fn anchor(store: &LibraryStore, doc: ObjectId, annotation: ObjectId, sha: &str) {
    let (anchor, data) = anchor_data(annotation, sha);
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
}

fn path_of(store: &LibraryStore, doc: ObjectId) -> String {
    store.document(doc).expect("query").expect("live").path
}

#[test]
fn a_registered_document_is_known_at_its_path() {
    let setup = Setup::new("doc-known");
    let store = setup.open();
    let doc = store
        .register(&facts("Statistik/Übung.pdf", SHA))
        .expect("register");
    let row = store.document(doc).expect("query").expect("live");
    assert_eq!(row.versions, [SHA]);
    assert_eq!(row.alias, None);
    let lines = setup.own_lines();
    // The same name in another Unicode form is the same path, and nothing is written.
    let decomposed = "Statistik/U\u{308}bung.pdf";
    assert_eq!(
        store
            .recognize(&facts(decomposed, SHA), &listing(&[decomposed]))
            .expect("recognize"),
        Recognition::Known { doc }
    );
    assert_eq!(setup.own_lines(), lines);
    // Another file at another path is unknown.
    assert_eq!(
        store
            .recognize(
                &facts("b.pdf", SHA2),
                &listing(&["Statistik/Übung.pdf", "b.pdf"])
            )
            .expect("recognize"),
        Recognition::Unknown
    );
}

#[test]
fn renaming_and_moving_keep_the_annotations() {
    let setup = Setup::new("doc-moved");
    let store = setup.open();
    let doc = store.register(&facts("a.pdf", SHA)).expect("register");
    let annotation = annotate(&store, doc, 1);

    // Renamed.
    let found = store
        .recognize(&facts("b.pdf", SHA), &listing(&["b.pdf"]))
        .expect("renamed");
    assert_eq!(
        found,
        Recognition::Moved {
            doc,
            from: "a.pdf".into(),
            new_version: false
        }
    );
    assert_eq!(path_of(&store, doc), "b.pdf");
    // Moved into a folder: still the same document with the same annotation.
    let found = store
        .recognize(&facts("Kurs/b.pdf", SHA), &listing(&["Kurs/b.pdf"]))
        .expect("moved");
    assert!(matches!(found, Recognition::Moved { doc: d, .. } if d == doc));
    assert_eq!(path_of(&store, doc), "Kurs/b.pdf");
    let annotations = store.annotations(doc).expect("annotations");
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].id(), annotation);
    // From now on it is known there.
    assert_eq!(
        store
            .recognize(&facts("Kurs/b.pdf", SHA), &listing(&["Kurs/b.pdf"]))
            .expect("known"),
        Recognition::Known { doc }
    );
    // Another store on the same library reads the new path from the log.
    drop(store);
    let again = setup.open();
    assert_eq!(path_of(&again, doc), "Kurs/b.pdf");
}

#[test]
fn a_second_file_while_the_original_is_there_is_a_copy() {
    let setup = Setup::new("doc-copy");
    let store = setup.open();
    let doc = store.register(&facts("a.pdf", SHA)).expect("register");
    let lines = setup.own_lines();
    for copy in ["a Kopie.pdf", "a (Konflikt).pdf", "andere/a.pdf"] {
        let found = store
            .recognize(&facts(copy, SHA), &listing(&["a.pdf", copy]))
            .expect("copy");
        assert_eq!(found, Recognition::Copy { original: doc }, "{copy}");
    }
    // Ignoring a copy stores nothing, and the original keeps its path.
    assert_eq!(setup.own_lines(), lines);
    assert_eq!(path_of(&store, doc), "a.pdf");
}

#[test]
fn a_copy_taken_over_gets_its_own_id_and_copies_of_the_annotations() {
    let setup = Setup::new("doc-adopt");
    let store = setup.open();
    let doc = store.register(&facts("a.pdf", SHA)).expect("register");
    let first = annotate(&store, doc, 1);
    let second = annotate(&store, doc, 2);
    let trashed = annotate(&store, doc, 3);
    store
        .delete(ObjectType::Annotation, trashed, Some(doc))
        .expect("delete");
    anchor(&store, doc, first, SHA);
    anchor(&store, doc, second, SHA2);

    let copy = store.adopt_copy(doc, &facts("b.pdf", SHA)).expect("adopt");
    assert_ne!(copy, doc);
    assert_eq!(path_of(&store, copy), "b.pdf");
    let copied = store.annotations(copy).expect("annotations");
    assert_eq!(copied.len(), 2, "the annotation in the trash stays behind");
    for annotation in &copied {
        assert!(![first, second, trashed].contains(&annotation.id()));
        assert_eq!(annotation.doc(), Some(copy));
        let fields = annotation.fields().expect("fields");
        assert_eq!(fields["id"], Value::from(annotation.id().to_string()));
        assert_eq!(fields["target"]["source"], Value::from(copy.to_string()));
        assert_eq!(annotation.tags(), ["klausur"]);
        assert!(annotation.annotation().is_some(), "valid annotation");
    }
    // Only the anchor of the same file version comes along, under its new id.
    let anchors = store.anchors(copy).expect("anchors");
    assert_eq!(anchors.len(), 1);
    let fields = anchors[0].fields().expect("fields");
    let parent = id(fields["annotation"].as_str().expect("parent"));
    assert!(copied.iter().any(|annotation| annotation.id() == parent));
    assert_eq!(anchors[0].id(), Anchor::id_for(parent, SHA));
    // The original is untouched, and both files are known at their paths now.
    assert_eq!(store.annotations(doc).expect("original").len(), 2);
    assert_eq!(store.anchors(doc).expect("original").len(), 2);
    let both = listing(&["a.pdf", "b.pdf"]);
    assert_eq!(
        store.recognize(&facts("b.pdf", SHA), &both).expect("copy"),
        Recognition::Known { doc: copy }
    );
    assert_eq!(
        store
            .recognize(&facts("a.pdf", SHA), &both)
            .expect("original"),
        Recognition::Known { doc }
    );
    // Moving the original afterwards finds the original, not the copy.
    let found = store
        .recognize(&facts("c.pdf", SHA), &listing(&["b.pdf", "c.pdf"]))
        .expect("moved");
    assert!(matches!(found, Recognition::Moved { doc: d, .. } if d == doc));
    // The refresh does not join them: the paths differ.
    assert_eq!(store.refresh().expect("refresh").joined, 0);
}

#[test]
fn another_hash_with_the_same_pdf_id_or_fingerprint_is_a_new_version() {
    let setup = Setup::new("doc-version");
    let store = setup.open();
    let mut by_id = facts("a.pdf", SHA);
    by_id.pdfid = Some("a1b2c3d400e5f6".into());
    let doc = store.register(&by_id).expect("register");
    let mut by_text = facts("t.pdf", SHA2);
    by_text.fingerprint = Some(FINGERPRINT.into());
    let text_doc = store.register(&by_text).expect("register");
    let lines = setup.own_lines();
    let all = listing(&["a.pdf", "t.pdf"]);

    let mut changed = by_id.clone();
    changed.sha256 = SHA3.into();
    assert_eq!(
        store.recognize(&changed, &all).expect("pdf id"),
        Recognition::NewVersion { doc }
    );
    let mut changed = by_text.clone();
    changed.sha256 = SHA3.into();
    assert_eq!(
        store.recognize(&changed, &all).expect("fingerprint"),
        Recognition::NewVersion { doc: text_doc }
    );
    // Moved and changed: still a new version, nothing is written before anchoring again.
    changed.path = "neu.pdf".into();
    assert_eq!(
        store
            .recognize(&changed, &listing(&["a.pdf", "neu.pdf"]))
            .expect("moved"),
        Recognition::NewVersion { doc: text_doc }
    );
    // Changed and saved under another name while the original is there: a copy.
    assert_eq!(
        store
            .recognize(&changed, &listing(&["a.pdf", "t.pdf", "neu.pdf"]))
            .expect("copy"),
        Recognition::Copy { original: text_doc }
    );
    assert_eq!(setup.own_lines(), lines);
    assert_eq!(path_of(&store, text_doc), "t.pdf");
}

#[test]
fn versions_the_app_wrote_count_as_known() {
    let setup = Setup::new("doc-versions");
    let store = setup.open();
    let doc = store.register(&facts("a.pdf", SHA)).expect("register");
    // Embedding wrote a new version of the file (#45) and noted it.
    store
        .write(Change {
            op: Op::Add,
            t: ObjectType::Document,
            id: doc,
            doc: None,
            base: None,
            data: Some(object(json!({ "value": SHA2 }))),
        })
        .expect("version");
    assert_eq!(
        store
            .recognize(&facts("a.pdf", SHA2), &listing(&["a.pdf"]))
            .expect("known"),
        Recognition::Known { doc }
    );
    // Renamed in that version: moved, and the store takes over the hash as the current one.
    assert!(matches!(
        store
            .recognize(&facts("b.pdf", SHA2), &listing(&["b.pdf"]))
            .expect("moved"),
        Recognition::Moved {
            new_version: false,
            ..
        }
    ));
    let row = store.document(doc).expect("query").expect("live");
    assert_eq!((row.path.as_str(), row.sha256.as_str()), ("b.pdf", SHA2));
    assert_eq!(row.versions, [SHA2, SHA]);
}

#[test]
fn a_pdf_id_shared_by_templates_asks_unless_the_fingerprint_decides() {
    let setup = Setup::new("doc-template");
    let store = setup.open();
    let template = |path: &str, sha: &str, fingerprint: &str| {
        let mut facts = facts(path, sha);
        facts.pdfid = Some("0011".into());
        facts.fingerprint = Some(fingerprint.into());
        facts
    };
    let one = store
        .register(&template("Blatt 1.pdf", SHA, FINGERPRINT))
        .expect("one");
    let two = store
        .register(&template("Blatt 2.pdf", SHA2, &"5".repeat(64)))
        .expect("two");
    let all = listing(&["Blatt 1.pdf", "Blatt 2.pdf", "Blatt 3.pdf"]);
    let mut third = template("Blatt 3.pdf", SHA3, &"6".repeat(64));
    let mut candidates = vec![one, two];
    candidates.sort();
    assert_eq!(
        store.recognize(&third, &all).expect("ambiguous"),
        Recognition::Ambiguous { candidates }
    );
    third.fingerprint = None;
    assert!(matches!(
        store.recognize(&third, &all).expect("ambiguous"),
        Recognition::Ambiguous { .. }
    ));
    // A changed "Blatt 1" at its path: the fingerprint decides.
    let changed = template("Blatt 1.pdf", SHA3, FINGERPRINT);
    assert_eq!(
        store.recognize(&changed, &all).expect("decided"),
        Recognition::NewVersion { doc: one }
    );
}

#[test]
fn of_several_documents_the_one_at_the_path_counts() {
    let setup = Setup::new("doc-at-path");
    let store = setup.open();
    let template = |path: &str, sha: &str, fingerprint: &str| {
        let mut facts = facts(path, sha);
        facts.pdfid = Some("0011".into());
        facts.fingerprint = Some(fingerprint.into());
        facts
    };
    let one = store
        .register(&template("Blatt 1.pdf", SHA, FINGERPRINT))
        .expect("one");
    store
        .register(&template("Blatt 2.pdf", SHA2, &"5".repeat(64)))
        .expect("two");
    let all = listing(&["Blatt 1.pdf", "Blatt 2.pdf"]);
    let lines = setup.own_lines();
    // A changed "Blatt 1" with another fingerprint at its path: by PDF id the place decides.
    let changed = template("Blatt 1.pdf", SHA3, &"6".repeat(64));
    assert_eq!(
        store.recognize(&changed, &all).expect("pdf id"),
        Recognition::NewVersion { doc: one }
    );
    // The same by fingerprint alone, without a PDF id.
    let mut by_fingerprint = changed.clone();
    by_fingerprint.pdfid = None;
    by_fingerprint.fingerprint = Some(FINGERPRINT.into());
    store
        .register(&{
            let mut other = facts("Blatt 4.pdf", &"7".repeat(64));
            other.fingerprint = Some(FINGERPRINT.into());
            other
        })
        .expect("same fingerprint");
    assert_eq!(
        store
            .recognize(&by_fingerprint, &listing(&["Blatt 1.pdf", "Blatt 4.pdf"]))
            .expect("fingerprint"),
        Recognition::NewVersion { doc: one }
    );
    // At a third path it still asks; nothing is written.
    let elsewhere = template("Blatt 3.pdf", SHA3, &"6".repeat(64));
    assert!(matches!(
        store.recognize(&elsewhere, &all).expect("ambiguous"),
        Recognition::Ambiguous { .. }
    ));
    assert_eq!(setup.own_lines(), lines + 1);
}

#[test]
fn two_documents_at_the_path_stay_ambiguous() {
    let setup = Setup::new("doc-two-at-path");
    let store = setup.open();
    let template = |sha: &str, fingerprint: &str| {
        let mut facts = facts("Blatt.pdf", sha);
        facts.pdfid = Some("0011".into());
        facts.fingerprint = Some(fingerprint.into());
        facts
    };
    let one = store.register(&template(SHA, FINGERPRINT)).expect("one");
    let two = store
        .register(&template(SHA2, &"5".repeat(64)))
        .expect("two");
    let mut candidates = vec![one, two];
    candidates.sort();
    assert_eq!(
        store
            .recognize(&template(SHA3, &"6".repeat(64)), &listing(&["Blatt.pdf"]))
            .expect("ambiguous"),
        Recognition::Ambiguous { candidates }
    );
}

#[test]
fn a_single_file_is_recognized_by_its_content_not_its_name() {
    let setup = Setup::new("doc-single");
    let store = setup.open();
    let doc = store.register(&facts("Skript.pdf", SHA)).expect("register");
    assert_eq!(
        store
            .recognize_single(&facts("Skript.pdf", SHA))
            .expect("known"),
        Recognition::Known { doc }
    );
    // Renamed: without a listing it moved, never a copy.
    assert_eq!(
        store
            .recognize_single(&facts("Skript (1).pdf", SHA))
            .expect("renamed"),
        Recognition::Moved {
            doc,
            from: "Skript.pdf".into(),
            new_version: false
        }
    );
    assert_eq!(path_of(&store, doc), "Skript (1).pdf");
    // Another file of the same name is no new version of it.
    assert_eq!(
        store
            .recognize_single(&facts("Skript (1).pdf", SHA2))
            .expect("other file"),
        Recognition::Unknown
    );
    // Of two single documents from one template, neither the name nor the PDF id decides:
    // a third sheet is unknown, not ambiguous.
    let template = |path: &str, sha: &str, fingerprint: &str| {
        let mut facts = facts(path, sha);
        facts.pdfid = Some("0011".into());
        facts.fingerprint = Some(fingerprint.into());
        facts
    };
    store
        .register(&template("Blatt.pdf", SHA3, FINGERPRINT))
        .expect("first week");
    store
        .register(&template("Blatt (1).pdf", &"7".repeat(64), &"5".repeat(64)))
        .expect("second week");
    assert_eq!(
        store
            .recognize_single(&template("Blatt.pdf", &"8".repeat(64), &"6".repeat(64)))
            .expect("third week"),
        Recognition::Unknown
    );
    // A changed file with an embedded id under the name of another document is still its
    // own document.
    let mut embedded = facts("Brief.pdf", &"9".repeat(64));
    embedded.embedded = Some(id(EMBEDDED));
    let own = store.register(&embedded).expect("embedded");
    let mut changed = facts("Blatt.pdf", &"a".repeat(64));
    changed.embedded = Some(id(EMBEDDED));
    assert!(matches!(
        store.recognize_single(&changed).expect("embedded"),
        Recognition::Moved { doc, new_version: true, .. } if doc == own
    ));
    // A library file there is a new version by its path alone.
    assert_eq!(
        store
            .recognize(
                &facts("Skript (1).pdf", SHA2),
                &listing(&["Skript (1).pdf"])
            )
            .expect("library"),
        Recognition::NewVersion { doc }
    );
}

#[test]
fn a_single_file_needs_a_fitting_fingerprint_besides_the_pdf_id() {
    let sheet = |path: &str, sha: &str, fingerprint: Option<&str>| {
        let mut facts = facts(path, sha);
        facts.pdfid = Some("0011".into());
        facts.fingerprint = fingerprint.map(Into::into);
        facts
    };
    let setup = Setup::new("doc-single-pdfid");
    let store = setup.open();
    let week = store
        .register(&sheet("Blatt.pdf", SHA, Some(FINGERPRINT)))
        .expect("first week");
    // Another sheet from the same template: the PDF id alone does not make it a new version,
    // neither under the same name nor without a fingerprint.
    for (path, fingerprint) in [
        ("Blatt.pdf", Some("5".repeat(64))),
        ("Blatt (1).pdf", Some("5".repeat(64))),
        ("Blatt (1).pdf", None),
    ] {
        assert_eq!(
            store
                .recognize_single(&sheet(path, SHA2, fingerprint.as_deref()))
                .expect("other sheet"),
            Recognition::Unknown,
            "{path} {fingerprint:?}"
        );
    }
    assert_eq!(path_of(&store, week), "Blatt.pdf");
    // With a fitting fingerprint it stays the new version, under its name and renamed.
    assert_eq!(
        store
            .recognize_single(&sheet("Blatt.pdf", SHA2, Some(FINGERPRINT)))
            .expect("same name"),
        Recognition::NewVersion { doc: week }
    );
    assert_eq!(
        store
            .recognize_single(&sheet("Blatt (2).pdf", SHA3, Some(FINGERPRINT)))
            .expect("renamed"),
        Recognition::NewVersion { doc: week }
    );
    // A fingerprint of another document finds that one, as without a PDF id.
    let mut script = facts("Skript.pdf", &"7".repeat(64));
    script.fingerprint = Some("6".repeat(64));
    let other = store.register(&script).expect("other");
    assert_eq!(
        store
            .recognize_single(&sheet("Skript.pdf", &"9".repeat(64), Some(&"6".repeat(64))))
            .expect("fingerprint elsewhere"),
        Recognition::NewVersion { doc: other }
    );

    // In a library the PDF id of one document still decides, also with another fingerprint.
    let setup = Setup::new("doc-library-pdfid");
    let store = setup.open();
    let week = store
        .register(&sheet("Blatt.pdf", SHA, Some(FINGERPRINT)))
        .expect("first week");
    assert_eq!(
        store
            .recognize(
                &sheet("Blatt (1).pdf", SHA2, Some(&"5".repeat(64))),
                &listing(&["Blatt (1).pdf"])
            )
            .expect("library"),
        Recognition::NewVersion { doc: week }
    );
}

#[test]
fn a_single_file_of_several_documents_by_pdf_id_goes_by_its_fingerprint() {
    let sheet = |path: &str, sha: &str, fingerprint: &str| {
        let mut facts = facts(path, sha);
        facts.pdfid = Some("0011".into());
        facts.fingerprint = Some(fingerprint.into());
        facts
    };
    let setup = Setup::new("doc-single-pdfid-several");
    let store = setup.open();
    let first = store
        .register(&sheet("Blatt Woche 1.pdf", SHA, FINGERPRINT))
        .expect("first week");
    let second = store
        .register(&sheet("Blatt Woche 2.pdf", SHA2, &"5".repeat(64)))
        .expect("second week");
    // The fingerprint fits exactly one of them: its new version, whatever the name.
    assert_eq!(
        store
            .recognize_single(&sheet("Blatt.pdf", SHA3, &"5".repeat(64)))
            .expect("second again"),
        Recognition::NewVersion { doc: second }
    );
    assert_eq!(
        store
            .recognize_single(&sheet("Blatt Woche 2.pdf", &"7".repeat(64), FINGERPRINT))
            .expect("first again"),
        Recognition::NewVersion { doc: first }
    );
    // It fits none: unknown, not ambiguous among the sheets.
    assert_eq!(
        store
            .recognize_single(&sheet(
                "Blatt Woche 1.pdf",
                &"8".repeat(64),
                &"6".repeat(64)
            ))
            .expect("third week"),
        Recognition::Unknown
    );
    // It fits a third document without the PDF id: that one, as without a PDF id.
    let mut script = facts("Skript.pdf", &"9".repeat(64));
    script.fingerprint = Some("6".repeat(64));
    let third = store.register(&script).expect("third");
    assert_eq!(
        store
            .recognize_single(&sheet("Blatt.pdf", &"a".repeat(64), &"6".repeat(64)))
            .expect("fingerprint elsewhere"),
        Recognition::NewVersion { doc: third }
    );
    // It fits several documents: ambiguous among those, the PDF id does not narrow it.
    let mut twin = facts("Skript Kopie.pdf", &"b".repeat(64));
    twin.fingerprint = Some("6".repeat(64));
    let fourth = store.register(&twin).expect("fourth");
    let mut both = vec![third, fourth];
    both.sort();
    assert_eq!(
        store
            .recognize_single(&sheet("Blatt.pdf", &"c".repeat(64), &"6".repeat(64)))
            .expect("fingerprint twice"),
        Recognition::Ambiguous { candidates: both }
    );

    // In a library several documents by PDF id without a fitting fingerprint stay ambiguous.
    let setup = Setup::new("doc-library-pdfid-several");
    let store = setup.open();
    let first = store
        .register(&sheet("Blatt Woche 1.pdf", SHA, FINGERPRINT))
        .expect("first week");
    let second = store
        .register(&sheet("Blatt Woche 2.pdf", SHA2, &"5".repeat(64)))
        .expect("second week");
    let mut sheets = vec![first, second];
    sheets.sort();
    assert_eq!(
        store
            .recognize(
                &sheet("Blatt.pdf", SHA3, &"6".repeat(64)),
                &listing(&["Blatt.pdf"])
            )
            .expect("library"),
        Recognition::Ambiguous { candidates: sheets }
    );
}

#[test]
fn the_embedded_id_finds_the_document_first() {
    let setup = Setup::new("doc-embedded");
    let store = setup.open();
    let mut embedded = facts("a.pdf", SHA);
    embedded.embedded = Some(id(EMBEDDED));
    let doc = store.register(&embedded).expect("register");
    assert_eq!(doc, id(EMBEDDED), "the embedded id is taken over");
    // A second registration with the same embedded id gets an id of its own.
    let mut other = facts("x.pdf", SHA3);
    other.embedded = Some(id(EMBEDDED));
    let second = store.register(&other).expect("second");
    assert_ne!(second, doc);

    // Changed by another program and moved: found by the embedded id, a new version.
    let mut changed = embedded.clone();
    changed.sha256 = SHA2.into();
    changed.path = "b.pdf".into();
    assert_eq!(
        store
            .recognize(&changed, &listing(&["b.pdf", "x.pdf"]))
            .expect("moved"),
        Recognition::Moved {
            doc,
            from: "a.pdf".into(),
            new_version: true
        }
    );
    // At its path, changed again: a new version; at its path unchanged: known.
    changed.sha256 = SHA3.into();
    assert_eq!(
        store
            .recognize(&changed, &listing(&["b.pdf"]))
            .expect("new"),
        Recognition::NewVersion { doc }
    );
    let mut same = embedded.clone();
    same.path = "b.pdf".into();
    assert_eq!(
        store.recognize(&same, &listing(&["b.pdf"])).expect("known"),
        Recognition::Known { doc }
    );
    // The second registration is known as itself at its path.
    assert_eq!(
        store
            .recognize(&other, &listing(&["b.pdf", "x.pdf"]))
            .expect("own"),
        Recognition::Known { doc: second }
    );
    // An embedded id the library does not know: the other steps decide.
    let mut foreign = facts("f.pdf", SHA3);
    foreign.embedded = Some(id("urn:uuid:01937c1d-0000-7000-8000-0000000000f0"));
    assert!(matches!(
        store.recognize(&foreign, &listing(&["f.pdf", "b.pdf", "x.pdf"])),
        Ok(Recognition::Copy { .. })
    ));
}

#[test]
fn an_embedded_version_of_a_known_one_is_known_before_its_lines_arrive() {
    let setup = Setup::new("doc-embedded-base");
    let store = setup.open();
    let mut original = facts("a.pdf", SHA);
    original.embedded = Some(id(EMBEDDED));
    let doc = store.register(&original).expect("register");
    let lines = setup.own_lines();
    // Another device embedded: the file came first, its lines did not.
    let mut embedded = original.clone();
    embedded.sha256 = SHA2.into();
    embedded.content_base = Some(SHA.into());
    assert_eq!(
        store
            .recognize(&embedded, &listing(&["a.pdf"]))
            .expect("known"),
        Recognition::Known { doc }
    );
    // Moved as well: a move, no new version.
    embedded.path = "b.pdf".into();
    assert_eq!(
        store
            .recognize(&embedded, &listing(&["b.pdf"]))
            .expect("moved"),
        Recognition::Moved {
            doc,
            from: "a.pdf".into(),
            new_version: false
        }
    );
    assert_eq!(setup.own_lines(), lines + 1, "only the new path");
    // A base no version had: a new version as before.
    embedded.sha256 = SHA3.into();
    embedded.content_base = Some(FINGERPRINT.into());
    assert_eq!(
        store
            .recognize(&embedded, &listing(&["b.pdf"]))
            .expect("new"),
        Recognition::NewVersion { doc }
    );
    // Without the mark (another program appended after the embedding): a new version.
    embedded.content_base = None;
    assert_eq!(
        store
            .recognize(&embedded, &listing(&["b.pdf"]))
            .expect("new"),
        Recognition::NewVersion { doc }
    );
}

#[test]
fn a_document_at_none_of_its_paths_is_missing_with_its_candidates() {
    let setup = Setup::new("doc-missing");
    let store = setup.open();
    let gone = store.register(&facts("weg.pdf", SHA)).expect("register");
    let annotation = annotate(&store, gone, 1);
    let here = store.register(&facts("da.pdf", SHA2)).expect("register");
    let evicted = store
        .register(&facts("Cloud/fern.pdf", SHA3))
        .expect("register");
    let mut files = listing(&["da.pdf", "Neu/weg.pdf", "Anders.PDF", "notiz.txt"]);
    files.push(FileEntry {
        size: 0,
        state: FileState::NotDownloaded,
        ..entry("Cloud/fern.pdf")
    });
    files.push(FileEntry {
        size: 4096,
        state: FileState::NotDownloaded,
        ..entry("Cloud/ausgelagert.pdf")
    });
    files.push(FileEntry {
        size: 10,
        ..entry("klein.pdf")
    });
    files.push(entry("Amiscara Annotate/assets/x.pdf"));
    let missing = store.missing(&files).expect("missing");
    assert_eq!(
        missing,
        [MissingDocument {
            doc: gone,
            path: "weg.pdf".into(),
            candidates: vec!["Anders.PDF".into(), "Neu/weg.pdf".into()],
        }]
    );
    let _ = (here, evicted);
    // The companion data stays.
    assert_eq!(store.annotations(gone).expect("annotations").len(), 1);
    assert_eq!(
        store
            .object(&ObjectType::Annotation, annotation)
            .expect("object")
            .map(|state| state.status()),
        Some(ObjectStatus::Live)
    );
    // Found again at a candidate, it is no longer missing.
    store
        .recognize(&facts("Neu/weg.pdf", SHA), &files)
        .expect("moved");
    assert!(store.missing(&files).expect("missing").is_empty());
}

#[test]
fn two_devices_taking_up_the_same_file_offline_end_in_one_group() {
    let setup = Setup::new("doc-join");
    let store = setup.open();
    let own = store.register(&facts("Skript.pdf", SHA)).expect("register");
    let own_annotation = annotate(&store, own, 1);
    // Another device took up the same file at the same path under its own id, smaller
    // than ours, and annotated it.
    let other = id("urn:uuid:01937c1d-0000-7000-8000-000000000001");
    assert!(other < own);
    let mut writer = Writer::new(2);
    let mut data = object(
        json!({ "path": "Skript.pdf", "sha256": SHA, "size": 4096, "pages": 3, "versions": [SHA] }),
    );
    writer.write(
        &*setup.files,
        Change {
            op: Op::Put,
            t: ObjectType::Document,
            id: other,
            doc: None,
            base: None,
            data: Some(data.clone()),
        },
        NOV + 10,
    );
    let other_annotation = id("urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4eff");
    writer.write(
        &*setup.files,
        Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id: other_annotation,
            doc: Some(other),
            base: None,
            data: Some(annotation_data(other_annotation, other, None)),
        },
        NOV + 11,
    );
    let refreshed = store.refresh().expect("refresh");
    assert_eq!((refreshed.joined, refreshed.join_error), (1, None));
    // The larger id points to the smaller one, which counts; both see all annotations.
    assert_eq!(
        store.document(own).expect("query").expect("live").alias,
        Some(other)
    );
    assert_eq!(store.canonical(own).expect("canonical"), other);
    for doc in [own, other] {
        let ids: Vec<ObjectId> = store
            .annotations(doc)
            .expect("annotations")
            .iter()
            .map(annotate_model::ObjectState::id)
            .collect();
        assert_eq!(ids, [own_annotation, other_annotation]);
    }
    assert_eq!(
        store
            .recognize(&facts("Skript.pdf", SHA), &listing(&["Skript.pdf"]))
            .expect("known"),
        Recognition::Known { doc: other }
    );
    assert_eq!(store.refresh().expect("again").joined, 0);

    // The other device writes the same change: nothing new happens.
    data.clear();
    data.insert("alias".into(), Value::from(other.to_string()));
    writer.write(
        &*setup.files,
        Change {
            op: Op::Patch,
            t: ObjectType::Document,
            id: own,
            doc: None,
            base: None,
            data: Some(data),
        },
        NOV + 20,
    );
    let refreshed = store.refresh().expect("after the other");
    assert_eq!(refreshed.joined, 0);
    assert_eq!(store.canonical(own).expect("canonical"), other);
}

#[test]
fn a_document_in_the_trash_is_neither_recognized_nor_missing() {
    let setup = Setup::new("doc-trash");
    let store = setup.open();
    let doc = store.register(&facts("a.pdf", SHA)).expect("register");
    store
        .delete(ObjectType::Document, doc, None)
        .expect("delete");
    assert_eq!(store.document(doc).expect("query"), None);
    assert_eq!(
        store
            .recognize(&facts("a.pdf", SHA), &listing(&["a.pdf"]))
            .expect("recognize"),
        Recognition::Unknown
    );
    assert!(store.missing(&[]).expect("missing").is_empty());
    store
        .restore(ObjectType::Document, doc, None)
        .expect("restore");
    assert_eq!(path_of(&store, doc), "a.pdf");
}

/// A store with its own document at `Skript.pdf` and the same file taken up offline by
/// device 2 under the smaller id it returns.
fn joined_pair(setup: &Setup, store: &LibraryStore) -> (ObjectId, ObjectId) {
    let own = store.register(&facts("Skript.pdf", SHA)).expect("register");
    let other = id("urn:uuid:01937c1d-0000-7000-8000-000000000001");
    Writer::new(2).write(
        &*setup.files,
        Change {
            op: Op::Put,
            t: ObjectType::Document,
            id: other,
            doc: None,
            base: None,
            data: Some(object(json!({ "path": "Skript.pdf", "sha256": SHA, "size": 4096, "pages": 3, "versions": [SHA] }))),
        },
        NOV + 10,
    );
    (own, other)
}

#[test]
fn a_group_lies_elsewhere_only_without_a_member_at_the_path() {
    let setup = Setup::new("doc-lies-elsewhere");
    let store = setup.open();
    let (own, other) = joined_pair(&setup, &store);
    store.refresh().expect("join");
    assert_eq!(store.canonical(own).expect("canonical"), other);
    // The member of device 2 is moved elsewhere: the group lies at two paths.
    Writer::new(2).write(
        &*setup.files,
        Change {
            op: Op::Patch,
            t: ObjectType::Document,
            id: other,
            doc: None,
            base: None,
            data: Some(object(json!({ "path": "Anders.pdf" }))),
        },
        NOV + 20,
    );
    store.refresh().expect("move");
    let both = listing(&["Skript.pdf", "Anders.pdf"]);
    // A member at the path of the file: a new version, even with the other one listed.
    assert!(
        !store
            .lies_elsewhere(own, "Skript.pdf", &both)
            .expect("here")
    );
    // No member at the path, one listed elsewhere: a copy.
    assert!(
        store
            .lies_elsewhere(own, "Neu.pdf", &both)
            .expect("elsewhere")
    );
    // No member listed at all: missing, so a new version.
    assert!(
        !store
            .lies_elsewhere(own, "Neu.pdf", &listing(&["Neu.pdf"]))
            .expect("missing")
    );
}

#[test]
fn joining_waits_while_a_log_is_missing() {
    let setup = Setup::new("doc-join-wait");
    let store = setup.open();
    let (own, other) = joined_pair(&setup, &store);
    // A third device's log is evicted: it could hold a new path of one of them.
    let third = Writer::new(3).write(
        &*setup.files,
        Change {
            op: Op::Del,
            t: ObjectType::Annotation,
            id: id("urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e77"),
            doc: Some(own),
            base: None,
            data: None,
        },
        NOV + 11,
    );
    let path = log_path(third.hlc.device, &month_of(NOV + 11));
    setup.files.set_state(&path, FileState::NotDownloaded);
    let refreshed = store.refresh().expect("refresh");
    assert_eq!(refreshed.evicted, std::slice::from_ref(&path));
    assert_eq!(refreshed.joined, 0);
    assert_eq!(store.canonical(own).expect("canonical"), own);
    setup.files.set_state(&path, FileState::Local);
    assert_eq!(store.refresh().expect("refresh").joined, 1);
    assert_eq!(store.canonical(own).expect("canonical"), other);
}

#[test]
fn a_move_reaches_every_document_of_the_group() {
    let setup = Setup::new("doc-join-move");
    let store = setup.open();
    let (own, other) = joined_pair(&setup, &store);
    assert_eq!(store.refresh().expect("refresh").joined, 1);
    let found = store
        .recognize(&facts("Neu/Skript.pdf", SHA), &listing(&["Neu/Skript.pdf"]))
        .expect("moved");
    assert_eq!(
        found,
        Recognition::Moved {
            doc: other,
            from: "Skript.pdf".into(),
            new_version: false
        }
    );
    assert_eq!(path_of(&store, own), "Neu/Skript.pdf");
    assert_eq!(path_of(&store, other), "Neu/Skript.pdf");
    // A copy put back at the old path is a copy, not the moved document.
    assert_eq!(
        store
            .recognize(
                &facts("Skript.pdf", SHA),
                &listing(&["Neu/Skript.pdf", "Skript.pdf"])
            )
            .expect("copy"),
        Recognition::Copy { original: other }
    );
}

#[test]
fn the_id_that_counts_is_live_when_the_smaller_one_went_to_the_trash() {
    let setup = Setup::new("doc-join-trash");
    let store = setup.open();
    let (own, other) = joined_pair(&setup, &store);
    let annotation = annotate(&store, own, 1);
    assert_eq!(store.refresh().expect("refresh").joined, 1);
    store
        .delete(ObjectType::Document, other, None)
        .expect("delete");
    assert_eq!(store.canonical(own).expect("canonical"), own);
    assert_eq!(store.canonical(other).expect("canonical"), own);
    assert_eq!(
        store
            .recognize(&facts("Skript.pdf", SHA), &listing(&["Skript.pdf"]))
            .expect("known"),
        Recognition::Known { doc: own }
    );
    let missing = store.missing(&[]).expect("missing");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].doc, own);
    assert_eq!(
        store.annotations(own).expect("annotations")[0].id(),
        annotation
    );
    // Nothing to join any more: the group still has its root.
    assert_eq!(store.refresh().expect("again").joined, 0);
}

#[test]
fn a_file_of_its_own_with_an_embedded_id_of_another_is_known_as_itself() {
    let setup = Setup::new("doc-embedded-own");
    let store = setup.open();
    let mut original = facts("a.pdf", SHA);
    original.embedded = Some(id(EMBEDDED));
    let doc = store.register(&original).expect("register");
    // The copy carries the same embedded id and is taken over as a document of its own.
    let mut copy = original.clone();
    copy.path = "x.pdf".into();
    let both = listing(&["a.pdf", "x.pdf"]);
    assert_eq!(
        store.recognize(&copy, &both).expect("copy"),
        Recognition::Copy { original: doc }
    );
    let adopted = store.adopt_copy(doc, &copy).expect("adopt");
    assert_eq!(
        store.recognize(&copy, &both).expect("own"),
        Recognition::Known { doc: adopted }
    );
    // Changed by another program at its path: a new version of the copy.
    let mut changed = copy.clone();
    changed.sha256 = SHA2.into();
    assert_eq!(
        store.recognize(&changed, &both).expect("changed"),
        Recognition::NewVersion { doc: adopted }
    );
    // Renamed: the copy moved, not another copy of the original.
    let mut renamed = copy.clone();
    renamed.path = "y.pdf".into();
    assert_eq!(
        store
            .recognize(&renamed, &listing(&["a.pdf", "y.pdf"]))
            .expect("renamed"),
        Recognition::Moved {
            doc: adopted,
            from: "x.pdf".into(),
            new_version: false
        }
    );
    // A third copy beside both is a copy of the embedded document.
    let mut third = copy.clone();
    third.path = "z.pdf".into();
    assert_eq!(
        store
            .recognize(&third, &listing(&["a.pdf", "y.pdf", "z.pdf"]))
            .expect("third"),
        Recognition::Copy { original: doc }
    );
    assert_eq!(
        store.recognize(&original, &both).expect("original"),
        Recognition::Known { doc }
    );
}

#[test]
fn a_copy_taken_over_stays_itself_when_the_original_is_gone() {
    let setup = Setup::new("doc-embedded-gone");
    let store = setup.open();
    let mut original = facts("a.pdf", SHA);
    original.embedded = Some(id(EMBEDDED));
    let doc = store.register(&original).expect("register");
    let mut copy = original.clone();
    copy.path = "x.pdf".into();
    let adopted = store.adopt_copy(doc, &copy).expect("adopt");
    // The original is deleted from the disk; the copy keeps its own id and path.
    let only_copy = listing(&["x.pdf"]);
    assert_eq!(
        store.recognize(&copy, &only_copy).expect("copy"),
        Recognition::Known { doc: adopted }
    );
    assert_eq!(path_of(&store, doc), "a.pdf");
    assert_eq!(store.refresh().expect("refresh").joined, 0);
    assert_eq!(store.canonical(adopted).expect("canonical"), adopted);
    // Changed at its path with the original gone: a new version of the copy.
    let mut changed = copy.clone();
    changed.sha256 = SHA2.into();
    assert_eq!(
        store.recognize(&changed, &only_copy).expect("changed"),
        Recognition::NewVersion { doc: adopted }
    );
    // The original's file shows up again elsewhere: it moved there.
    let mut back = original.clone();
    back.path = "neu/a.pdf".into();
    assert!(matches!(
        store
            .recognize(&back, &listing(&["x.pdf", "neu/a.pdf"]))
            .expect("moved"),
        Recognition::Moved { doc: d, .. } if d == doc
    ));
}

#[test]
fn an_unknown_file_at_the_path_of_a_document_is_a_new_version() {
    let setup = Setup::new("doc-path-only");
    let store = setup.open();
    let doc = store.register(&facts("Scan.pdf", SHA)).expect("register");
    let lines = setup.own_lines();
    // Rewritten by another program: new hash, no PDF id, no text.
    assert_eq!(
        store
            .recognize(&facts("Scan.pdf", SHA3), &listing(&["Scan.pdf"]))
            .expect("rewritten"),
        Recognition::NewVersion { doc }
    );
    assert_eq!(setup.own_lines(), lines, "nothing is written");
    assert!(
        store
            .missing(&listing(&["Scan.pdf"]))
            .expect("missing")
            .is_empty()
    );
}

#[test]
fn a_file_with_an_embedded_id_replacing_another_document_moved_there() {
    let setup = Setup::new("doc-embedded-replace");
    let store = setup.open();
    let mut embedded = facts("e.pdf", SHA);
    embedded.embedded = Some(id(EMBEDDED));
    let doc = store.register(&embedded).expect("register");
    let other = store.register(&facts("b.pdf", SHA2)).expect("other");
    // The file of the embedded document replaces b.pdf.
    let mut replacing = embedded.clone();
    replacing.path = "b.pdf".into();
    assert_eq!(
        store
            .recognize(&replacing, &listing(&["b.pdf"]))
            .expect("moved"),
        Recognition::Moved {
            doc,
            from: "e.pdf".into(),
            new_version: false
        }
    );
    assert_eq!(path_of(&store, doc), "b.pdf");
    assert_eq!(path_of(&store, other), "b.pdf");
    // Different hashes: the two are not joined.
    assert_eq!(store.refresh().expect("refresh").joined, 0);
}

#[test]
fn a_library_in_a_newer_format_finds_a_move_without_writing_it() {
    let setup = Setup::new("doc-moved-read-only");
    let store = setup.open();
    let doc = store.register(&facts("a.pdf", SHA)).expect("register");
    annotate(&store, doc, 1);
    let library = crate::read_library_id(&*setup.files)
        .expect("id")
        .expect("some");
    setup.files.put(
        crate::LIBRARY_FILE,
        format!("{{\"v\":2,\"id\":\"{library}\"}}\n").as_bytes(),
    );
    store.refresh().expect("refresh");
    let lines = setup.own_lines();
    for _ in 0..2 {
        assert_eq!(
            store
                .recognize(&facts("b.pdf", SHA), &listing(&["b.pdf"]))
                .expect("renamed"),
            Recognition::Moved {
                doc,
                from: "a.pdf".into(),
                new_version: false
            }
        );
    }
    assert_eq!(path_of(&store, doc), "a.pdf");
    assert_eq!(store.annotations(doc).expect("annotations").len(), 1);
    assert_eq!(setup.own_lines(), lines);
    assert!(matches!(
        store.register(&facts("c.pdf", SHA2)),
        Err(crate::StoreError::ReadOnly(2))
    ));
}

#[test]
fn reading_positions_of_a_joined_document_are_found_under_both_ids() {
    let setup = Setup::new("doc-join-readpos");
    let store = setup.open();
    let (own, other) = joined_pair(&setup, &store);
    let position =
        |page: u32| object(json!({ "page": page, "offset": 0.25, "view": "continuous" }));
    let mine = annotate_model::ReadPos::id_for(own, store.device().expect("device"));
    store
        .write(Change {
            op: Op::Put,
            t: ObjectType::Readpos,
            id: mine,
            doc: Some(own),
            base: None,
            data: Some(position(3)),
        })
        .expect("own position");
    let mut writer = Writer::new(2);
    let theirs = annotate_model::ReadPos::id_for(other, writer.device);
    writer.write(
        &*setup.files,
        Change {
            op: Op::Put,
            t: ObjectType::Readpos,
            id: theirs,
            doc: Some(other),
            base: None,
            data: Some(position(47)),
        },
        NOV + 20,
    );
    assert_eq!(store.refresh().expect("refresh").joined, 1);
    let mut expected = vec![mine, theirs];
    expected.sort();
    for doc in [own, other] {
        let ids: Vec<ObjectId> = store
            .readpos(doc)
            .expect("readpos")
            .iter()
            .map(annotate_model::ObjectState::id)
            .collect();
        assert_eq!(ids, expected);
    }

    // In the trash it is no longer found.
    store
        .delete(ObjectType::Readpos, mine, Some(own))
        .expect("delete");
    assert_eq!(store.readpos(other).expect("readpos").len(), 1);
}
