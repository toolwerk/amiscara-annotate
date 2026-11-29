use std::io::Read;

use annotate_model::{ObjectState, ObjectType, Op};
use ruzstd::decoding::StreamingDecoder;
use ruzstd::encoding::{CompressionLevel, compress_to_vec};

use super::*;
use crate::testing::lines::{Writer, annotation, annotation_data, change, device, doc};

const LIB: &str = "01937b00-0000-7000-8000-0000000000aa";

fn header() -> Header {
    Header {
        v: SNAPSHOT_FORMAT,
        library: LIB.into(),
        device: device(1),
        schema: crate::STATE_SCHEMA,
        written: 1_795_183_625_000,
        logs: vec![SnapshotLog {
            path: "Amiscara Annotate/log/01937b00-0000-7000-8000-000000000001/2026-11.jsonl".into(),
            offset: 420,
            seq: Some(2),
            seq_end: Some(420),
            first_seq: Some(1),
            latest: Some(1_795_183_625_001),
        }],
    }
}

fn state() -> ObjectState {
    let a = annotation(1);
    let line = Writer::new(1).line(
        change(
            Op::Put,
            ObjectType::Annotation,
            a,
            Some(annotation_data(a, doc(), None)),
        ),
        1_795_183_625_000,
    );
    let mut state = ObjectState::new(ObjectType::Annotation, a);
    state.apply(&line).expect("apply");
    state
}

fn deferred() -> Deferred {
    Deferred {
        deferred: "future".into(),
        path: header().logs[0].path.clone(),
        offset: 210,
        since: 1_795_183_625_000,
        line: "{\"v\":1}".into(),
    }
}

/// A file with one object, one anchor without state and one deferred line.
fn file() -> Vec<u8> {
    let mut writer = SnapshotWriter::new(&header()).expect("header");
    let state = serde_json::to_string(&state()).expect("state");
    writer
        .object("annotation", &annotation(1).to_string(), None, Some(&state))
        .expect("object");
    writer
        .object(
            "anchor",
            &annotation(9).to_string(),
            Some(&annotation(1).to_string()),
            None,
        )
        .expect("anchor");
    writer.deferred(&deferred()).expect("deferred");
    writer.finish().expect("finish")
}

fn unpack(bytes: &[u8]) -> String {
    let mut text = String::new();
    StreamingDecoder::new(bytes)
        .expect("zstd")
        .read_to_string(&mut text)
        .expect("read");
    text
}

fn pack(text: &str) -> Vec<u8> {
    compress_to_vec(text.as_bytes(), CompressionLevel::Fastest)
}

fn read(bytes: &[u8]) -> Result<(Header, Vec<Item>), SnapshotError> {
    let mut items = Vec::new();
    let header = read_snapshot(
        bytes,
        |_| Ok(()),
        |item| {
            items.push(item);
            Ok(())
        },
    )?;
    Ok((header, items))
}

fn unusable(bytes: &[u8]) -> String {
    match read(bytes) {
        Err(SnapshotError::Unusable(detail)) => detail,
        other => panic!("usable: {other:?}"),
    }
}

/// The text of `file()` with its end line replaced by a right one for the lines before.
fn with_end(lines: &[&str]) -> String {
    let mut text = String::new();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    let end = format!(
        "{{\"end\":{},\"sha256\":\"{}\"}}\n",
        lines.len() - 1,
        hex(&Sha256::digest(text.as_bytes()))
    );
    text + &end
}

#[test]
fn a_compacted_state_reads_back_as_written() {
    let (header, items) = read(&file()).expect("read");
    assert_eq!(header, self::header());
    assert_eq!(
        items,
        [
            Item::Object(Box::new(SnapshotObject {
                t: "annotation".into(),
                id: annotation(1).to_string(),
                parent: None,
                state: Some(state()),
            })),
            Item::Object(Box::new(SnapshotObject {
                t: "anchor".into(),
                id: annotation(9).to_string(),
                parent: Some(annotation(1).to_string()),
                state: None,
            })),
            Item::Deferred(deferred()),
        ]
    );
    // JSON Lines: header, three lines, end with count and checksum.
    let text = unpack(&file());
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].starts_with("{\"v\":1,\"library\":"));
    assert!(lines[4].starts_with("{\"end\":3,\"sha256\":\""));
    assert!(!text.contains(": "), "compact");
}

#[test]
fn a_broken_file_is_not_usable() {
    let text = unpack(&file());
    let lines: Vec<&str> = text.lines().collect();
    let body = &lines[..4];

    assert!(unusable(b"no zstd").starts_with("zstd"));
    assert_eq!(unusable(&pack("")), "empty");
    // Cut anywhere: in the compressed bytes or before the end line.
    let bytes = file();
    for cut in [1, bytes.len() / 3, bytes.len() / 2, bytes.len() - 1] {
        read(&bytes[..cut]).expect_err("cut");
    }
    assert_eq!(unusable(&pack(&(body.join("\n") + "\n"))), "no end line");
    // A line left out or changed: the count or the checksum does not match.
    let short = format!("{}\n{}\n{}", lines[0], lines[1], lines[4]);
    assert_eq!(
        unusable(&pack(&(short + "\n"))),
        "count or checksum does not match"
    );
    let changed = text.replacen("\"offset\":210", "\"offset\":211", 1);
    assert_eq!(
        unusable(&pack(&changed)),
        "count or checksum does not match"
    );
    // Anything after the end, or a last line without line end.
    assert_eq!(
        unusable(&pack(&(text.clone() + "{}\n"))),
        "lines after the end"
    );
    assert_eq!(
        unusable(&pack(text.trim_end_matches('\n'))),
        "last line without line end"
    );
    // A line of an unknown kind.
    assert_eq!(
        unusable(&pack(&with_end(&[lines[0], "{\"x\":1}"]))),
        "line of an unknown kind"
    );
    // A deferred line that does not wait.
    let damaged = lines[3].replacen("\"future\"", "\"damaged\"", 1);
    assert_eq!(
        unusable(&pack(&with_end(&[lines[0], &damaged]))),
        "deferred as damaged"
    );
    // The state of another object, and an annotation without state.
    let other = lines[1].replacen(&annotation(1).to_string(), &annotation(2).to_string(), 1);
    assert!(unusable(&pack(&with_end(&[lines[0], &other]))).starts_with("state of another"));
    let bare = format!(
        "{{\"t\":\"annotation\",\"id\":\"{}\",\"state\":null}}",
        annotation(3)
    );
    assert!(unusable(&pack(&with_end(&[lines[0], &bare]))).ends_with("without state"));
    // An anchor without state needs its annotation.
    let orphan = format!(
        "{{\"t\":\"anchor\",\"id\":\"{}\",\"state\":null}}",
        annotation(3)
    );
    assert!(unusable(&pack(&with_end(&[lines[0], &orphan]))).ends_with("without state"));
    // A header that does not parse.
    assert!(unusable(&pack(&with_end(&["{\"v\":1}"]))).starts_with("header"));
}

#[test]
fn a_line_longer_than_the_limit_is_not_usable() {
    let text = unpack(&file());
    let first = text.lines().next().expect("header");
    let long = format!(
        "{first}\n{{\"t\":\"{}\"}}\n",
        "a".repeat(usize::try_from(MAX_STATE_LINE).expect("size"))
    );
    let bytes = compress_to_vec(long.as_bytes(), CompressionLevel::Uncompressed);
    assert_eq!(unusable(&bytes), "line too long");
}

#[test]
fn the_check_of_the_header_decides_before_any_line() {
    let mut seen = 0;
    let result = read_snapshot(
        &file(),
        |header| {
            assert_eq!(header.device, device(1));
            Err(SnapshotError::Unusable("another library".into()))
        },
        |_| {
            seen += 1;
            Ok(())
        },
    );
    assert_eq!(
        result,
        Err(SnapshotError::Unusable("another library".into()))
    );
    assert_eq!(seen, 0);
}

#[test]
fn the_name_of_a_compacted_state_names_its_device() {
    let path = state_path(device(1));
    assert_eq!(
        path,
        "Amiscara Annotate/state/01937b00-0000-7000-8000-000000000001.jsonl.zst"
    );
    assert_eq!(state_file(&path), Some(device(1)));
    for other in [
        "Amiscara Annotate/state/01937B00-0000-7000-8000-000000000001.jsonl.zst",
        "Amiscara Annotate/state/01937b00-0000-7000-8000-000000000001 (Konflikt).jsonl.zst",
        "Amiscara Annotate/state/.01937b00-0000-7000-8000-000000000001.jsonl.zst.tmp-1",
        "Amiscara Annotate/state/01937b00-0000-7000-8000-000000000001.json.zst",
        "Amiscara Annotate/log/01937b00-0000-7000-8000-000000000001.jsonl.zst",
    ] {
        assert_eq!(state_file(other), None, "{other}");
    }
}

#[test]
fn a_window_too_large_or_too_much_unpacked_is_not_usable() {
    // A frame that asks for a window of 128 MiB (exponent 17), with one empty raw block.
    let frame = |window: u8| vec![0x28, 0xB5, 0x2F, 0xFD, 0x00, window, 0x01, 0x00, 0x00];
    assert!(unusable(&frame(17 << 3)).starts_with("zstd"));
    // A window of 1 KiB is fine; the frame is empty.
    assert_eq!(unusable(&frame(0)), "empty");

    let bytes = file();
    let size = u64::try_from(unpack(&bytes).len()).expect("size");
    let limited = |limit: u64| match read_limited(&bytes, limit, |_| Ok(()), |_| Ok(())) {
        Err(SnapshotError::Unusable(detail)) => Some(detail),
        Ok(_) => None,
        Err(other) => panic!("{other:?}"),
    };
    assert_eq!(limited(size + 1), None);
    assert!(limited(size / 2).is_some());
    assert!(
        limited(size).is_some(),
        "the limit reached counts as too much"
    );
}

#[test]
fn only_an_anchor_has_a_parent() {
    let text = unpack(&file());
    let lines: Vec<&str> = text.lines().collect();
    let with_parent = lines[1].replacen(
        ",\"state\":",
        &format!(",\"parent\":\"{}\",\"state\":", annotation(2)),
        1,
    );
    assert!(unusable(&pack(&with_end(&[lines[0], &with_parent]))).ends_with("with parent"));
}
