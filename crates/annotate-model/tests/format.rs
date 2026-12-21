//! Table tests of the sidecar format: the reader and the JSON Schema in `schema/v1/`
//! accept and reject the same lines, and valid lines are written back byte for byte.
//!
//! Fixtures: `tests/fixtures/valid/*.jsonl` (every line valid), `tests/fixtures/invalid/`
//! (one line each, expected error in [`INVALID`]) and `tests/fixtures/annotation-5-1.json`
//! (the example of data concept 5.1). A fixture with a wrong checksum shows the computed
//! one in the failure message.

use std::fs;
use std::path::{Path, PathBuf};

use annotate_model::{
    Annotation, Document, InkTool, LineError, LogLine, MAX_LINE_BYTES, MAX_NOTE_CHARS, ObjectType,
    Op, PdfOrigin, StyleKind,
};
use jsonschema::{Registry, Resource, Validator};
use serde_json::Value;

const BASE: &str = "https://staude.net/ns/amiscara-annotate/v1/";

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixtures() -> PathBuf {
    crate_dir().join("tests/fixtures")
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The schemas, registered under their `$id`, as the validator does not load files.
struct Schemas {
    logline: Validator,
    annotation: Validator,
}

fn schemas() -> Schemas {
    let dir = crate_dir().join("../../schema/v1");
    let mut builder = Registry::new();
    let mut loaded = Vec::new();
    for name in [
        "logline",
        "annotation",
        "anchor",
        "document",
        "library",
        "readpos",
    ] {
        let schema = read_json(&dir.join(format!("{name}.schema.json")));
        let id = format!("{BASE}{name}.schema.json");
        assert_eq!(schema["$id"], Value::from(id.clone()), "$id of {name}");
        builder = builder
            .add(&id, Resource::from_contents(schema.clone()))
            .expect("register schema");
        loaded.push(schema);
    }
    let registry = builder.prepare().expect("registry");
    let build = |schema: &Value| {
        jsonschema::options()
            .with_registry(&registry)
            .build(schema)
            .expect("schema compiles")
    };
    Schemas {
        logline: build(&loaded[0]),
        annotation: build(&loaded[1]),
    }
}

/// The device entries of `tests/fixtures/devices/valid.jsonl` are accepted by the schema of
/// the entry, those of `invalid.jsonl` rejected (#36); the store reads the same files
/// (`crates/annotate-store/src/log/tests.rs`).
#[test]
fn device_entries_match_the_schema() {
    let schema = read_json(&crate_dir().join("../../schema/v1/device.schema.json"));
    assert_eq!(
        schema["$id"],
        Value::from(format!("{BASE}device.schema.json"))
    );
    let validator = jsonschema::validator_for(&schema).expect("schema compiles");
    let dir = fixtures().join("devices");
    for text in lines_of(&dir.join("valid.jsonl")) {
        let value: Value = serde_json::from_str(&text).expect("json");
        let errors: Vec<String> = validator
            .iter_errors(&value)
            .map(|err| err.to_string())
            .collect();
        assert!(errors.is_empty(), "{text}: schema rejects: {errors:?}");
    }
    for text in lines_of(&dir.join("invalid.jsonl")) {
        let value: Value = serde_json::from_str(&text).expect("json");
        assert!(!validator.is_valid(&value), "{text}: schema accepts");
    }
}

fn lines_of(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    assert!(
        text.ends_with('\n'),
        "{}: last line without line end",
        path.display()
    );
    text.lines().map(str::to_owned).collect()
}

fn files_in(dir: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(fixtures().join(dir))
        .expect("fixture dir")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    files.sort();
    files
}

fn read_line(text: &str) -> Result<LogLine, LineError> {
    let line = LogLine::decode(text)?;
    line.validate()?;
    Ok(line)
}

#[test]
fn valid_lines_are_read_written_back_and_match_the_schema() {
    let schemas = schemas();
    let files = files_in("valid");
    assert!(files.len() >= 8, "valid fixtures missing");
    let mut ops = Vec::new();
    for path in files {
        for (index, text) in lines_of(&path).iter().enumerate() {
            let place = format!("{} line {}", path.display(), index + 1);
            let line = read_line(text).unwrap_or_else(|err| panic!("{place}: {err}"));
            assert_eq!(
                &line.encode(),
                text,
                "{place}: not written back byte for byte"
            );
            assert_eq!(
                LogLine::decode(&line.encode()).expect("again"),
                line,
                "{place}"
            );
            let value: Value = serde_json::from_str(text).expect("json");
            let errors: Vec<String> = schemas
                .logline
                .iter_errors(&value)
                .map(|err| format!("{err} at {}", err.instance_path()))
                .collect();
            assert!(errors.is_empty(), "{place}: schema rejects: {errors:?}");
            ops.push(line.op.as_str().to_owned());
        }
    }
    for op in ["put", "patch", "del", "restore", "purge", "add", "remove"] {
        assert!(
            ops.iter().any(|seen| seen == op),
            "no valid fixture with op {op}"
        );
    }
}

#[test]
fn unknown_fields_operations_and_types_are_kept() {
    let lines = lines_of(&fixtures().join("valid/unknown-kept.jsonl"));
    let put = read_line(&lines[0]).expect("put");
    assert_eq!(put.extra.get("aa:origin"), Some(&Value::from("agent")));
    let data = put.data.clone().expect("data");
    let annotation: Annotation =
        serde_json::from_value(Value::Object(data.clone())).expect("annotation");
    annotation.validate().expect("valid");
    assert_eq!(annotation.style.kind, StyleKind::Other("hexagon".into()));
    assert_eq!(
        annotation.pdf.as_ref().map(|pdf| pdf.origin.clone()),
        Some(PdfOrigin::Other("scan".into()))
    );
    assert!(annotation.extra.contains_key("aa:review"));
    // Setting the annotation again as a whole keeps the fields of the newer version, in
    // their order (compared as text, as `Value` ignores the order of keys).
    assert_eq!(
        serde_json::to_string(&annotation).expect("text"),
        serde_json::to_string(&data).expect("text")
    );
    let keys: Vec<&str> = put.extra.keys().map(String::as_str).collect();
    assert_eq!(keys, ["aa:origin", "aa:zeta", "aa:alpha", "aa:mid"]);

    let moved = read_line(&lines[1]).expect("move");
    assert_eq!(moved.op, Op::Other("move".into()));
    let sketch = read_line(&lines[2]).expect("sketch");
    assert_eq!(sketch.t, ObjectType::Other("sketch".into()));
}

#[test]
fn a_document_is_read_and_written_back_in_its_order() {
    let lines = lines_of(&fixtures().join("valid/document.jsonl"));
    let put = read_line(&lines[0]).expect("put");
    let data = put.data.clone().expect("data");
    let document: Document = serde_json::from_value(Value::Object(data.clone())).expect("document");
    document.validate(put.id).expect("valid");
    assert_eq!(document.pages, 24);
    assert_eq!(document.versions, std::slice::from_ref(&document.sha256));
    assert_eq!(
        serde_json::to_string(&document).expect("text"),
        serde_json::to_string(&data).expect("text")
    );
    let alias = read_line(&lines[2]).expect("alias");
    assert!(
        alias.data.expect("data")["alias"]
            .as_str()
            .and_then(|text| text.parse::<annotate_model::ObjectId>().ok())
            .is_some_and(|smaller| smaller < alias.id)
    );
}

#[test]
fn base_names_the_replaced_versions_and_is_written_after_hlc() {
    let lines = lines_of(&fixtures().join("valid/patch-body-base.jsonl"));
    let dismiss = read_line(&lines[1]).expect("dismiss");
    let base = dismiss.base.clone().expect("base");
    assert_eq!(base.len(), 2);
    assert_eq!(base[0], read_line(&lines[0]).expect("change").hlc);
    assert!(lines[1].contains(r#"],"base":[["#), "base right after hlc");
    // Without base the field is not written.
    let mut plain = dismiss;
    plain.base = None;
    assert!(!plain.encode().contains("\"base\""));
}

#[test]
fn notes_text_boxes_and_shapes_carry_their_geometry() {
    let lines = lines_of(&fixtures().join("valid/put-shapes.jsonl"));
    let mut kinds = Vec::new();
    for text in &lines[..6] {
        let line = read_line(text).expect("put");
        let annotation: Annotation =
            serde_json::from_value(Value::Object(line.data.expect("data"))).expect("annotation");
        let geometry = annotation.geometry.expect("geometry");
        let kind = annotation.style.kind.clone();
        match kind {
            StyleKind::Note => assert!(geometry.point.is_some()),
            StyleKind::Textbox | StyleKind::Rect | StyleKind::Ellipse => {
                assert!(geometry.rect.is_some());
            }
            StyleKind::Line | StyleKind::Arrow => assert!(geometry.line.is_some()),
            other => panic!("unexpected kind {other:?}"),
        }
        kinds.push(kind);
    }
    assert_eq!(
        kinds,
        [
            StyleKind::Note,
            StyleKind::Textbox,
            StyleKind::Rect,
            StyleKind::Ellipse,
            StyleKind::Line,
            StyleKind::Arrow
        ]
    );
    let moved = read_line(&lines[6]).expect("move");
    let data = moved.data.expect("data");
    assert_eq!(
        data.len(),
        2,
        "a move patches only aa:geometry and modified"
    );
    assert!(data.contains_key("aa:geometry"));
}

#[test]
fn ink_carries_strokes_tools_and_tilt() {
    let lines = lines_of(&fixtures().join("valid/put-ink.jsonl"));
    let annotation = |index: usize| -> Annotation {
        let line = read_line(&lines[index]).expect("put");
        serde_json::from_value(Value::Object(line.data.expect("data"))).expect("annotation")
    };
    let tools: Vec<Option<InkTool>> = (0..4).map(|index| annotation(index).style.tool).collect();
    assert_eq!(
        tools,
        [
            Some(InkTool::Pen),
            Some(InkTool::Marker),
            Some(InkTool::Fountain),
            Some(InkTool::Other("chalk".into()))
        ]
    );
    let pen = annotation(0);
    assert_eq!(pen.style.kind, StyleKind::Ink);
    let ink = pen.ink.expect("ink");
    assert_eq!(ink.strokes.len(), 2);
    let samples = ink.strokes[0].decode().expect("decode");
    assert_eq!(samples.len(), 4);
    assert_eq!(
        (samples[3].x, samples[3].y, samples[3].pressure),
        (10_164, 69_937, 435)
    );
    assert_eq!(samples[3].time, 25);
    assert!(samples.iter().all(|sample| sample.tilt.is_none()));
    let marker = annotation(1).ink.expect("ink");
    assert_eq!(marker.strokes[0].height, Some(3.0));
    let fountain = annotation(2).ink.expect("ink").strokes[0]
        .decode()
        .expect("decode");
    assert_eq!(fountain[2].tilt, Some((792, 1079)));
    let moved = read_line(&lines[4]).expect("move").data.expect("data");
    assert_eq!(moved.len(), 2, "a move patches only aa:ink and modified");
    assert!(moved.contains_key("aa:ink"));
}

#[test]
fn a_bookmark_names_its_page_in_a_plain_text_body() {
    let lines = lines_of(&fixtures().join("valid/put-bookmark.jsonl"));
    let line = read_line(&lines[0]).expect("put");
    let annotation: Annotation =
        serde_json::from_value(Value::Object(line.data.expect("data"))).expect("annotation");
    annotation.validate().expect("valid");
    assert_eq!(annotation.style.kind, StyleKind::Bookmark);
    assert_eq!(annotation.style.color, None);
    let body = &annotation.body.expect("body")[0];
    assert_eq!(
        (
            body.format.as_deref(),
            body.purpose.as_deref(),
            body.value.as_deref()
        ),
        (
            Some("text/plain"),
            Some("describing"),
            Some("Formelsammlung")
        )
    );
    // Renaming patches the body and names the version it replaces.
    let rename = read_line(&lines[1]).expect("patch");
    assert_eq!(rename.op, Op::Patch);
    assert!(rename.base.is_some_and(|base| base.len() == 1));
    assert_eq!(read_line(&lines[2]).expect("add").op, Op::Add);
}

/// What the reader and the schema say about an invalid line.
#[derive(Debug, Clone, Copy)]
enum Schema {
    /// The schema knows the rule and rejects the line too.
    Rejects,
    /// Only the reader knows the rule (checksum, length, equal ids); the schema accepts.
    Accepts,
    /// The text is no JSON object the schema could see.
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Error {
    TooLong,
    MissingCrc,
    CrcMismatch,
    Json,
    NewerVersion(u64),
    Invalid,
}

fn kind(error: &LineError) -> Error {
    match error {
        LineError::TooLong(_) => Error::TooLong,
        LineError::MissingCrc => Error::MissingCrc,
        LineError::CrcMismatch { .. } => Error::CrcMismatch,
        LineError::Json(_) => Error::Json,
        LineError::NewerVersion(v) => Error::NewerVersion(*v),
        LineError::Invalid(_) => Error::Invalid,
    }
}

const INVALID: &[(&str, Error, Schema)] = &[
    ("add-value-empty", Error::Invalid, Schema::Rejects),
    ("add-readpos", Error::Invalid, Schema::Rejects),
    ("patch-readpos-page-null", Error::Invalid, Schema::Rejects),
    ("put-readpos-offset", Error::Invalid, Schema::Rejects),
    ("put-readpos-page-zero", Error::Invalid, Schema::Rejects),
    ("readpos-without-doc", Error::Invalid, Schema::Rejects),
    ("add-document-not-sha", Error::Invalid, Schema::Rejects),
    ("add-without-data", Error::Invalid, Schema::Rejects),
    ("anchor-without-doc", Error::Invalid, Schema::Rejects),
    ("base-not-hlc", Error::Invalid, Schema::Rejects),
    ("patch-without-data", Error::Invalid, Schema::Rejects),
    ("remove-without-adds", Error::Invalid, Schema::Rejects),
    ("remove-without-data", Error::Invalid, Schema::Rejects),
    ("annotation-without-doc", Error::Invalid, Schema::Rejects),
    ("crc-missing", Error::MissingCrc, Schema::Rejects),
    ("crc-not-last", Error::MissingCrc, Schema::Accepts),
    ("crc-twice", Error::Invalid, Schema::Accepts),
    ("crc-upper-case", Error::MissingCrc, Schema::Rejects),
    ("crc-wrong", Error::CrcMismatch, Schema::Accepts),
    ("data-not-object", Error::Invalid, Schema::Rejects),
    ("del-with-data", Error::Invalid, Schema::Rejects),
    ("hlc-device-urn", Error::Invalid, Schema::Rejects),
    ("hlc-millis-too-large", Error::Invalid, Schema::Rejects),
    ("id-without-urn", Error::Invalid, Schema::Rejects),
    ("newer-version", Error::NewerVersion(2), Schema::Rejects),
    ("not-json", Error::Json, Schema::NotApplicable),
    ("patch-annotation-id", Error::Invalid, Schema::Rejects),
    (
        "patch-annotation-font-size",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "patch-annotation-ink-height",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("patch-document-path-null", Error::Invalid, Schema::Rejects),
    (
        "patch-library-color-not-hex",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "patch-library-auto-embed-null",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "patch-library-embed-device-null",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "patch-annotation-other-doc",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "patch-annotation-required-null",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-anchor-chars-reversed", Error::Invalid, Schema::Accepts),
    ("put-anchor-id", Error::Invalid, Schema::Accepts),
    ("put-anchor-no-quads", Error::Invalid, Schema::Rejects),
    ("put-anchor-page-negative", Error::Invalid, Schema::Rejects),
    ("put-anchor-quad-short", Error::Invalid, Schema::Rejects),
    ("put-anchor-sha-upper-case", Error::Invalid, Schema::Rejects),
    ("put-annotation-color", Error::Invalid, Schema::Rejects),
    (
        "put-annotation-geometry-two",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-annotation-point-short",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-annotation-rect-reversed",
        Error::Invalid,
        Schema::Accepts,
    ),
    ("put-annotation-width-zero", Error::Invalid, Schema::Rejects),
    (
        "put-annotation-ink-coordinate",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "put-annotation-ink-no-strokes",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-annotation-ink-null", Error::Invalid, Schema::Rejects),
    (
        "put-annotation-ink-number-too-large",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-annotation-ink-point-fraction",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-annotation-ink-points-odd",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "put-annotation-ink-pressure",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "put-annotation-ink-tilt-length",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "put-annotation-ink-tilt-range",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "put-annotation-ink-time-falling",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "put-annotation-ink-width-zero",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-annotation-context", Error::Invalid, Schema::Rejects),
    ("put-annotation-device", Error::Invalid, Schema::Rejects),
    ("put-annotation-id-differs", Error::Invalid, Schema::Accepts),
    ("put-annotation-null", Error::Invalid, Schema::Rejects),
    ("put-annotation-opacity", Error::Invalid, Schema::Rejects),
    (
        "put-annotation-quote-empty",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-annotation-source-differs",
        Error::Invalid,
        Schema::Accepts,
    ),
    (
        "put-annotation-style-color-null",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-annotation-tag-empty", Error::Invalid, Schema::Rejects),
    ("put-annotation-tags-twice", Error::Invalid, Schema::Rejects),
    ("put-annotation-time", Error::Invalid, Schema::Rejects),
    (
        "put-annotation-time-offset",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-annotation-type", Error::Invalid, Schema::Rejects),
    (
        "put-annotation-without-style",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-annotation-without-target",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-document-alias-larger", Error::Invalid, Schema::Accepts),
    (
        "put-document-fingerprint-null",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-document-path-parent", Error::Invalid, Schema::Rejects),
    ("put-document-pdfid-odd", Error::Invalid, Schema::Rejects),
    (
        "put-document-sha-upper-case",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-document-versions-twice",
        Error::Invalid,
        Schema::Rejects,
    ),
    (
        "put-document-without-pages",
        Error::Invalid,
        Schema::Rejects,
    ),
    ("put-library-color-twice", Error::Invalid, Schema::Accepts),
    ("put-library-colors-empty", Error::Invalid, Schema::Rejects),
    ("put-library-meaning-empty", Error::Invalid, Schema::Rejects),
    ("put-without-data", Error::Invalid, Schema::Rejects),
    ("seq-fraction", Error::Invalid, Schema::Rejects),
    ("seq-too-large", Error::Invalid, Schema::Rejects),
    ("seq-zero", Error::Invalid, Schema::Rejects),
    ("v-missing", Error::Invalid, Schema::Rejects),
];

fn check_invalid(schemas: &Schemas, place: &str, text: &str, error: Error, schema: Schema) {
    let got = read_line(text).map(|_| ()).map_err(|err| kind(&err));
    assert_eq!(got, Err(error), "{place}: reader");
    let value = serde_json::from_str::<Value>(text)
        .ok()
        .filter(Value::is_object);
    match (schema, value) {
        (Schema::Rejects, Some(value)) => {
            assert!(!schemas.logline.is_valid(&value), "{place}: schema accepts");
        }
        (Schema::Accepts, Some(value)) => {
            let errors: Vec<String> = schemas
                .logline
                .iter_errors(&value)
                .map(|err| err.to_string())
                .collect();
            assert!(errors.is_empty(), "{place}: schema rejects: {errors:?}");
        }
        (Schema::NotApplicable, None) => {}
        (expected, value) => panic!(
            "{place}: expected {expected:?}, JSON object: {}",
            value.is_some()
        ),
    }
}

#[test]
fn invalid_lines_are_rejected_by_reader_and_schema() {
    let schemas = schemas();
    let mut names: Vec<String> = files_in("invalid")
        .iter()
        .map(|path| {
            path.file_stem()
                .expect("stem")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    let mut listed: Vec<&str> = INVALID.iter().map(|(name, _, _)| *name).collect();
    listed.sort_unstable();
    assert_eq!(names, listed, "every invalid fixture has exactly one entry");
    for (name, error, schema) in INVALID {
        let path = fixtures().join(format!("invalid/{name}.jsonl"));
        let lines = lines_of(&path);
        assert_eq!(
            lines.len(),
            1,
            "{}: one line per invalid fixture",
            path.display()
        );
        check_invalid(
            &schemas,
            &path.display().to_string(),
            &lines[0],
            *error,
            *schema,
        );
    }
}

#[test]
fn line_limits() {
    let schemas = schemas();
    let valid = lines_of(&fixtures().join("valid/put-annotation.jsonl")).remove(0);
    let mut line = LogLine::decode(&valid).expect("decode");

    // Note with exactly the most characters passes, one more is rejected.
    let data = line.data.as_mut().expect("data");
    data["body"][0]["value"] = Value::from("ä".repeat(MAX_NOTE_CHARS));
    let at_limit = line.encode();
    read_line(&at_limit).expect("note at the limit");
    assert!(
        schemas
            .logline
            .is_valid(&serde_json::from_str(&at_limit).expect("json"))
    );
    let data = line.data.as_mut().expect("data");
    data["body"][0]["value"] = Value::from("ä".repeat(MAX_NOTE_CHARS + 1));
    check_invalid(
        &schemas,
        "note too long",
        &line.encode(),
        Error::Invalid,
        Schema::Rejects,
    );

    // A line of 1 MiB passes, one byte more is too long.
    let data = line.data.as_mut().expect("data");
    data["body"][0]["value"] = Value::from("");
    data.insert("aa:padding".into(), Value::from(""));
    let base = line.encode().len();
    let pad = |line: &mut LogLine, len: usize| {
        line.data
            .as_mut()
            .expect("data")
            .insert("aa:padding".into(), Value::from("x".repeat(len)));
    };
    pad(&mut line, MAX_LINE_BYTES - base);
    let full = line.encode();
    assert_eq!(full.len(), MAX_LINE_BYTES);
    read_line(&full).expect("line at the limit");
    pad(&mut line, MAX_LINE_BYTES - base + 1);
    let over = line.encode();
    assert_eq!(over.len(), MAX_LINE_BYTES + 1);
    check_invalid(
        &schemas,
        "line too long",
        &over,
        Error::TooLong,
        Schema::Accepts,
    );

    // A line break inside is never part of a line.
    let broken = valid.replacen(",\"seq\"", "\n,\"seq\"", 1);
    assert_eq!(
        read_line(&broken).map(|_| ()).map_err(|err| kind(&err)),
        Err(Error::Invalid)
    );
}

#[test]
fn example_of_data_concept_5_1() {
    let schemas = schemas();
    let value = read_json(&fixtures().join("annotation-5-1.json"));
    assert!(
        schemas.annotation.is_valid(&value),
        "schema rejects the example"
    );
    let annotation: Annotation = serde_json::from_value(value.clone()).expect("annotation");
    annotation.validate().expect("valid");
    assert_eq!(serde_json::to_value(&annotation).expect("value"), value);

    // The put line of the fixtures carries the same annotation.
    let line = LogLine::decode(&lines_of(&fixtures().join("valid/put-annotation.jsonl"))[0])
        .expect("line");
    assert_eq!(line.data.map(Value::Object), Some(value));
}

#[test]
fn short_pdf_nm_of_older_versions_stays_readable() {
    // Before #167 the app wrote only the first 12 hex digits of the id (data concept 5.1).
    let schemas = schemas();
    let mut value = read_json(&fixtures().join("annotation-5-1.json"));
    for nm in ["aa-01937c1e7a2b", "aa-01937c1e7a2b7c3d9e8f0a1b2c3d4e5f"] {
        value["aa:pdf"]["nm"] = Value::from(nm);
        assert!(schemas.annotation.is_valid(&value), "schema rejects {nm}");
        let annotation: Annotation = serde_json::from_value(value.clone()).expect("annotation");
        annotation.validate().expect("valid");
        assert_eq!(annotation.pdf.map(|pdf| pdf.nm).as_deref(), Some(nm));
    }
}

/// Puts the checksum on a line text whose checksum no longer fits after a change.
fn with_crc(text: &str) -> String {
    let open = &text[..text.len() - r#","crc":"00000000"}"#.len()];
    let body = format!("{open}}}");
    format!("{open},\"crc\":\"{:08x}\"}}", crc32(body.as_bytes()))
}

#[test]
fn upper_case_ids_are_read_and_written_in_lower_case() {
    let valid = lines_of(&fixtures().join("valid/del-restore-purge.jsonl")).remove(0);
    let lower = LogLine::decode(&valid).expect("decode");
    let upper = with_crc(&valid.replace(
        "01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e5f",
        "01937C1E-7A2B-7C3D-9E8F-0A1B2C3D4E5F",
    ));
    let read = read_line(&upper).expect("upper case");
    assert_eq!(read, lower);
    assert_eq!(read.encode(), valid);
}

#[test]
fn whole_numbers_in_float_notation_are_read_like_the_schema_does() {
    let schemas = schemas();
    let put = lines_of(&fixtures().join("valid/put-anchor.jsonl")).remove(0);
    let canonical = read_line(&put).expect("canonical");
    let changed = put
        .replace(r#""seq":4712"#, r#""seq":4712.0"#)
        .replace(
            r#""hlc":[1795183542000,1,"#,
            r#""hlc":[1.795183542e12,1.0,"#,
        )
        .replace(r#""page":11"#, r#""page":11.0"#)
        .replace(r#""chars":[1834,1855]"#, r#""chars":[1834.0,1855]"#)
        .replace(r#"{"v":1,"#, r#"{"v":1.0,"#);
    assert_ne!(changed, put);
    let floats = with_crc(&changed);
    let read = read_line(&floats).expect("floats");
    assert_eq!(read.v, 1);
    assert_eq!(read.seq, canonical.seq);
    assert_eq!(read.hlc, canonical.hlc);
    let anchor: annotate_model::Anchor =
        serde_json::from_value(Value::Object(read.data.clone().expect("data"))).expect("anchor");
    assert_eq!((anchor.page, anchor.chars), (11, [1834, 1855]));
    let value = serde_json::from_str(&floats).expect("json");
    assert!(schemas.logline.is_valid(&value), "schema rejects floats");
}

/// The examples in the data concept are the fixtures, so both stay in step.
#[test]
fn examples_in_the_data_concept_are_the_fixtures() {
    let doc = fs::read_to_string(crate_dir().join("../../docs/datenkonzept.md")).expect("doc");
    let example = |title: &str| -> String {
        let start = doc.find(title).unwrap_or_else(|| panic!("{title} missing"));
        let rest = &doc[start..];
        let block = rest.find("```json\n").expect("example") + "```json\n".len();
        let end = rest[block..].find("```").expect("end of example");
        rest[block..block + end].to_owned()
    };
    let annotation: Value = serde_json::from_str(&example("### 5.1 Format")).expect("5.1");
    assert_eq!(
        annotation,
        read_json(&fixtures().join("annotation-5-1.json"))
    );

    let shape: Value =
        serde_json::from_str(&example("Beispiel einer Form")).expect("shape example");
    let rect = LogLine::decode(&lines_of(&fixtures().join("valid/put-shapes.jsonl"))[2])
        .expect("rect line")
        .data
        .expect("data");
    for (key, value) in shape.as_object().expect("object") {
        assert_eq!(rect.get(key), Some(value), "{key} of the shape example");
    }

    let anchor: Value = serde_json::from_str(&example("### 5.2 Anker")).expect("5.2");
    let put = LogLine::decode(&lines_of(&fixtures().join("valid/put-anchor.jsonl"))[0])
        .expect("anchor line");
    assert!(
        doc.contains(&format!("`{}`", put.id)),
        "anchor id of the example missing in 5.2"
    );
    assert_eq!(Some(anchor), put.data.map(Value::Object));

    let line = example("### 6.2 Logzeile");
    let patch = &lines_of(&fixtures().join("valid/patch-annotation.jsonl"))[0];
    assert_eq!(line.trim_end(), patch);
}

/// CRC-32 as in ZIP, written out so the tests do not depend on the crate's own call.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
