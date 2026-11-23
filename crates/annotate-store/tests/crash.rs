//! A writing process killed at a random moment loses no line it has confirmed.
//!
//! The test starts this test binary again as a child process (`child_writer`, selected by
//! the environment variable `AMISCARA_CRASH_DIR`). The child appends lines through
//! [`FsFiles`] and prints the `seq` of every line [`LogStore::append`] confirmed. After at
//! least 200 confirmed lines the parent kills it. Every confirmed line must then be in the
//! log, valid, and the next store must continue with the following `seq` under the same
//! device id. Three rounds, so every later round opens a log a killed writer left behind.
//!
//! A line goes to the file in one `write` call, so the kill mostly lands before, after or
//! during the `fsync`, rarely inside a line. Half lines and failed writes are covered by
//! the tests with a library in memory in `src/log/tests.rs`.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use annotate_model::{LogLine, ObjectType, Op};
use annotate_store::{
    Change, DeviceIdentity, FsFiles, LOG_FOLDER, LibraryFiles, LogStore, SystemClock, WallClock,
};
use serde_json::{Map, Value};

const DIR_VAR: &str = "AMISCARA_CRASH_DIR";
const CONFIRMED: &str = "confirmed ";
const ROUNDS: usize = 3;
const LINES_BEFORE_KILL: usize = 200;

fn open(dir: &Path) -> (Arc<DeviceIdentity>, LogStore) {
    let identity = Arc::new(DeviceIdentity::open(&dir.join("data")).expect("identity"));
    let store = LogStore::open(
        Arc::new(FsFiles::new(dir.join("library"))) as Arc<dyn LibraryFiles>,
        Arc::clone(&identity),
        Arc::new(SystemClock) as Arc<dyn WallClock>,
    )
    .expect("store");
    (identity, store)
}

fn change(round: usize) -> Change {
    // Long lines, so the kill often lands in the middle of a write.
    let mut data = Map::new();
    data.insert(
        "name".into(),
        Value::from(format!("Runde {round} {}", "x".repeat(32_000))),
    );
    Change {
        op: Op::Patch,
        t: ObjectType::Device,
        id: "urn:uuid:01937b00-0000-7000-8000-00000000000a"
            .parse()
            .expect("id"),
        doc: None,
        base: None,
        data: Some(data),
    }
}

/// The child: appends until it is killed and reports every confirmed line.
#[test]
#[ignore = "child process of the crash test, started by it"]
fn child_writer() {
    let Some(dir) = std::env::var_os(DIR_VAR) else {
        return;
    };
    let round: usize = std::env::var("AMISCARA_CRASH_ROUND")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    let (_, store) = open(Path::new(&dir));
    let mut out = std::io::stdout().lock();
    loop {
        let appended = store.append(change(round)).expect("append");
        writeln!(out, "{CONFIRMED}{}", appended.line.seq).expect("report");
        out.flush().expect("flush");
    }
}

/// Valid lines of all own log files, by `seq`, and the highest `seq`.
fn valid_lines(dir: &Path, device: &str) -> (BTreeSet<u64>, u64) {
    let folder = dir.join("library").join(LOG_FOLDER).join(device);
    let mut seqs = BTreeSet::new();
    for entry in std::fs::read_dir(&folder).expect("own log folder") {
        let bytes = std::fs::read(entry.expect("entry").path()).expect("log file");
        for raw in bytes.split(|byte| *byte == b'\n') {
            if let Some(line) = std::str::from_utf8(raw)
                .ok()
                .and_then(|text| LogLine::decode(text).ok())
            {
                assert_eq!(line.hlc.device.to_string(), device);
                assert!(seqs.insert(line.seq), "seq {} twice", line.seq);
            }
        }
    }
    let highest = seqs.last().copied().unwrap_or(0);
    (seqs, highest)
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_killed_writer_loses_no_confirmed_line() {
    let dir =
        Dir(std::env::temp_dir().join(format!("amiscara-annotate-crash-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let device = open(&dir.0).0.id().to_string();
    let exe = std::env::current_exe().expect("test binary");
    let mut confirmed = BTreeSet::new();

    for round in 0..ROUNDS {
        let mut child = Command::new(&exe)
            .args(["child_writer", "--exact", "--ignored", "--nocapture"])
            .env(DIR_VAR, &dir.0)
            .env("AMISCARA_CRASH_ROUND", round.to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("child");
        let stdout = child.stdout.take().expect("stdout");
        let mut round_lines = 0;
        for line in BufReader::new(stdout).lines() {
            let line = line.expect("line");
            if let Some(seq) = line.strip_prefix(CONFIRMED) {
                confirmed.insert(seq.parse::<u64>().expect("seq"));
                round_lines += 1;
                if round_lines >= LINES_BEFORE_KILL {
                    child.kill().expect("kill");
                    break;
                }
            }
        }
        let status = child.wait().expect("wait");
        assert!(
            round_lines >= LINES_BEFORE_KILL,
            "round {round}: child stopped after {round_lines} lines ({status})"
        );

        let (on_disk, highest) = valid_lines(&dir.0, &device);
        let missing: Vec<&u64> = confirmed.difference(&on_disk).collect();
        assert!(missing.is_empty(), "round {round}: lost {missing:?}");
        assert_eq!(
            on_disk.len() as u64,
            highest,
            "round {round}: gap in the log"
        );
    }

    // The next store continues under the same id with the next number.
    let (identity, store) = open(&dir.0);
    assert_eq!(identity.id().to_string(), device);
    let (_, highest) = valid_lines(&dir.0, &device);
    let next = store.append(change(ROUNDS)).expect("append");
    assert_eq!(next.line.seq, highest + 1);
    assert_eq!(next.line.hlc.device.to_string(), device);
}
