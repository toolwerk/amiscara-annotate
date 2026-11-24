//! Random test of reading the logs of other devices (#33): logs of up to three devices,
//! changed the way sync services and crashes change them (cut off, a byte flipped, a line
//! end put in, a line doubled, bytes taken out, a conflict copy, the end held back and
//! brought in pieces between the passes), read in passes with the clock going on by up to
//! 72 hours. Reading must never panic or fail, positions stay behind a line end, and a
//! state built again at the end equals the one read in passes.
//!
//! 256 cases per run; `PROPTEST_CASES` sets more.

use proptest::collection::vec;
use proptest::prelude::*;
use serde_json::json;

use super::tests::{positions, rows};
use super::*;
use crate::clock::month_of;
use crate::files::LOG_FOLDER;
use crate::log::{Change, log_path};
use crate::testing::lines::{Writer, annotation, annotation_data, change, device, doc, object};
use crate::testing::{FakeFiles, Folder};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const HOUR: u64 = 3_600_000;
const LIB: &str = "01937b00-0000-7000-8000-0000000000aa";

/// One change of one device.
#[derive(Debug, Clone)]
struct Step {
    device: u8,
    kind: u8,
    object: u8,
    /// Milliseconds after `NOV`, some far ahead.
    at: u64,
}

#[derive(Debug, Clone)]
enum Mutation {
    Cut {
        file: usize,
        at: usize,
    },
    Flip {
        file: usize,
        at: usize,
        bit: u8,
    },
    LineEnd {
        file: usize,
        at: usize,
    },
    Double {
        file: usize,
        line: usize,
    },
    TakeOut {
        file: usize,
        at: usize,
        len: usize,
    },
    Copy {
        file: usize,
    },
    /// The end of the file from `at` comes only later, in pieces ([`Pass::bring`]).
    Hold {
        file: usize,
        at: usize,
    },
}

/// One pass over the logs.
#[derive(Debug, Clone)]
struct Pass {
    /// Milliseconds the clock goes on before it.
    later: u64,
    /// Bytes of each held back end that arrive before it.
    bring: usize,
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let at = prop_oneof![
        8 => 0..10_000_u64,
        1 => 30 * HOUR..31 * HOUR,
        1 => 50 * HOUR..51 * HOUR,
    ];
    vec(
        (1..=3_u8, 0..4_u8, 1..=3_u8, at).prop_map(|(device, kind, object, at)| Step {
            device,
            kind,
            object,
            at,
        }),
        1..24,
    )
}

fn mutations() -> impl Strategy<Value = Vec<Mutation>> {
    let file = 0..8_usize;
    let at = 0..4096_usize;
    vec(
        prop_oneof![
            (file.clone(), at.clone()).prop_map(|(file, at)| Mutation::Cut { file, at }),
            (file.clone(), at.clone(), 0..8_u8).prop_map(|(file, at, bit)| Mutation::Flip {
                file,
                at,
                bit
            }),
            (file.clone(), at.clone()).prop_map(|(file, at)| Mutation::LineEnd { file, at }),
            (file.clone(), 0..24_usize).prop_map(|(file, line)| Mutation::Double { file, line }),
            (file.clone(), at.clone(), 1..64_usize).prop_map(|(file, at, len)| Mutation::TakeOut {
                file,
                at,
                len
            }),
            file.clone().prop_map(|file| Mutation::Copy { file }),
            (file, at).prop_map(|(file, at)| Mutation::Hold { file, at }),
        ],
        0..4,
    )
}

fn passes() -> impl Strategy<Value = Vec<Pass>> {
    vec(
        (0..=24 * HOUR, 0..200_usize).prop_map(|(later, bring)| Pass { later, bring }),
        1..4,
    )
}

fn change_of(step: &Step) -> Change {
    let n = annotation(step.object);
    match step.kind {
        0 => change(
            Op::Put,
            ObjectType::Annotation,
            n,
            Some(annotation_data(n, doc(), None)),
        ),
        1 => change(Op::Del, ObjectType::Annotation, n, None),
        2 => change(Op::Restore, ObjectType::Annotation, n, None),
        _ => change(
            Op::Patch,
            ObjectType::Device,
            device(step.device).to_urn(),
            Some(object(json!({ "name": format!("Gerät {}", step.at) }))),
        ),
    }
}

/// The logs of the steps, changed by the mutations, and the ends held back.
fn library(steps: &[Step], mutations: &[Mutation]) -> (FakeFiles, Vec<(String, Vec<u8>)>) {
    let mut held = Vec::new();
    let files = FakeFiles::default();
    let mut writers: Vec<Writer> = (1..=3).map(Writer::new).collect();
    for step in steps {
        let writer = &mut writers[usize::from(step.device - 1)];
        let line = writer.line(change_of(step), NOV + step.at);
        // Every line in the file of November, whatever its time.
        let mut text = line.encode();
        text.push('\n');
        files.add(&log_path(writer.device, &month_of(NOV)), text.as_bytes());
    }
    for mutation in mutations {
        let paths = files.paths(LOG_FOLDER);
        let pick = |file: usize| paths[file % paths.len()].clone();
        if let Mutation::Hold { file, at } = mutation {
            let path = pick(*file);
            let tail = files.with(|fake| {
                fake.files.get_mut(&path).map(|(bytes, _)| {
                    let at = at % (bytes.len() + 1);
                    bytes.split_off(at)
                })
            });
            held.push((path, tail.unwrap_or_default()));
            continue;
        }
        files.with(|fake| {
            let content = |path: &str| fake.files.get(path).map(|file| file.0.clone());
            let (path, bytes) = match mutation {
                Mutation::Cut { file, at } => {
                    let path = pick(*file);
                    let mut bytes = content(&path).unwrap_or_default();
                    bytes.truncate(at % (bytes.len() + 1));
                    (path, bytes)
                }
                Mutation::Flip { file, at, bit } => {
                    let path = pick(*file);
                    let mut bytes = content(&path).unwrap_or_default();
                    if !bytes.is_empty() {
                        let at = at % bytes.len();
                        bytes[at] ^= 1 << bit;
                    }
                    (path, bytes)
                }
                Mutation::LineEnd { file, at } => {
                    let path = pick(*file);
                    let mut bytes = content(&path).unwrap_or_default();
                    bytes.insert(at % (bytes.len() + 1), b'\n');
                    (path, bytes)
                }
                Mutation::Double { file, line } => {
                    let path = pick(*file);
                    let bytes = content(&path).unwrap_or_default();
                    let mut lines: Vec<&[u8]> = bytes.split_inclusive(|b| *b == b'\n').collect();
                    if !lines.is_empty() {
                        let at = line % lines.len();
                        lines.insert(at, lines[at]);
                    }
                    (path, lines.concat())
                }
                Mutation::TakeOut { file, at, len } => {
                    let path = pick(*file);
                    let mut bytes = content(&path).unwrap_or_default();
                    let start = at % (bytes.len() + 1);
                    let end = (start + len).min(bytes.len());
                    bytes.drain(start..end);
                    (path, bytes)
                }
                Mutation::Copy { file } => {
                    let path = pick(*file);
                    let bytes = content(&path).unwrap_or_default();
                    let copy = path.replace(".jsonl", " (Konflikt).jsonl");
                    (copy, bytes)
                }
                Mutation::Hold { .. } => return,
            };
            fake.files
                .insert(path, (bytes, crate::files::FileState::Local));
        });
    }
    (files, held)
}

/// Every stored position lies at the start of the file or right behind a line end.
fn check_positions(state: &LocalState, files: &FakeFiles) {
    let places = positions(state).into_iter().chain(
        state
            .quarantine()
            .expect("quarantine")
            .into_iter()
            .map(|entry| (entry.path, i64::try_from(entry.offset).expect("offset"))),
    );
    for (path, offset) in places {
        let offset = usize::try_from(offset).expect("offset");
        if offset == 0 {
            continue;
        }
        let bytes = files.with(|fake| fake.files.get(&path).map(|file| file.0.clone()));
        if let Some(bytes) = bytes {
            assert!(offset <= bytes.len(), "{path}: {offset} past the end");
            assert_eq!(
                bytes[offset - 1],
                b'\n',
                "{path}: {offset} not behind a line end"
            );
        }
    }
}

fn run(steps: &[Step], mutations: &[Mutation], own: Option<u8>, passes: &[Pass]) {
    let (files, mut held) = library(steps, mutations);
    let own = own.map(device);
    let folder = Folder::new("state-fuzz");
    let mut state = LocalState::open(folder.path(), Some(LIB)).expect("open");
    let mut now = NOV;
    for pass in passes {
        now += pass.later;
        for (path, rest) in &mut held {
            let piece: Vec<u8> = rest.drain(..pass.bring.min(rest.len())).collect();
            files.add(path, &piece);
        }
        let refreshed = state.refresh(&files, own, now).expect("refresh");
        assert!(refreshed.unreadable.is_empty());
        check_positions(&state, &files);
    }
    let again = Folder::new("state-fuzz-again");
    let mut rebuilt = LocalState::open(again.path(), Some(LIB)).expect("open again");
    rebuilt.refresh(&files, own, now).expect("rebuild");
    check_positions(&rebuilt, &files);
    assert_eq!(rows(&state), rows(&rebuilt));
}

proptest! {
    #[test]
    fn reading_changed_logs_never_fails_and_builds_the_same_state(
        steps in steps(),
        mutations in mutations(),
        own in proptest::option::of(1..=3_u8),
        passes in passes(),
    ) {
        run(&steps, &mutations, own, &passes);
    }
}
