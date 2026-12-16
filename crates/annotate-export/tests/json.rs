//! The JSON export against `schema/v1/collection.schema.json` (#44): a collection with the
//! example annotation of data concept 5.1 and an empty one are valid; withholding quotes
//! drops every `TextQuoteSelector` and keeps notes and pages.

use std::fs;
use std::path::{Path, PathBuf};

use annotate_export::collection;
use annotate_model::Annotation;
use jsonschema::{Registry, Resource, Validator};
use serde_json::Value;

const BASE: &str = "https://staude.net/ns/amiscara-annotate/v1/";
const ID: &str = "amiscara-annotate://open?lib=0190a0b0-0000-7000-8000-000000000001\
                  &doc=01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The schema of the collection, with the annotation schema registered under its `$id`.
fn validator() -> Validator {
    let dir = root().join("schema/v1");
    let mut builder = Registry::new();
    for name in ["annotation", "anchor"] {
        builder = builder
            .add(
                format!("{BASE}{name}.schema.json"),
                Resource::from_contents(read_json(&dir.join(format!("{name}.schema.json")))),
            )
            .expect("register schema");
    }
    let registry = builder.prepare().expect("registry");
    let schema = read_json(&dir.join("collection.schema.json"));
    assert_eq!(
        schema["$id"],
        Value::from(format!("{BASE}collection.schema.json"))
    );
    jsonschema::options()
        .with_registry(&registry)
        .build(&schema)
        .expect("schema compiles")
}

fn example() -> Annotation {
    let value = read_json(&root().join("crates/annotate-model/tests/fixtures/annotation-5-1.json"));
    serde_json::from_value(value).expect("example annotation")
}

fn assert_valid(validator: &Validator, json: &Value) {
    let errors: Vec<String> = validator
        .iter_errors(json)
        .map(|err| format!("{} at {}", err, err.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}\n{json:#}");
}

fn export(annotations: &[Annotation], withhold_quotes: bool) -> Value {
    let text = collection(
        ID,
        "Statistik",
        "2026-12-07T10:41:00Z",
        annotations,
        withhold_quotes,
    )
    .expect("collection");
    serde_json::from_str(&text).expect("valid JSON")
}

#[test]
fn collections_match_the_schema() {
    let validator = validator();
    let annotation = example();
    let json = export(std::slice::from_ref(&annotation), false);
    assert_valid(&validator, &json);
    assert_eq!(json["type"], "AnnotationCollection");
    assert_eq!(json["id"], ID);
    assert_eq!(json["label"], "Statistik");
    assert_eq!(json["total"], 1);
    assert_eq!(json["generator"]["name"], "Amiscara Annotate");
    assert_eq!(json["first"]["id"], format!("{ID}#1"));
    assert_eq!(json["first"]["startIndex"], 0);
    // The annotation stands as in the sidecar format.
    assert_eq!(
        json["first"]["items"][0],
        serde_json::to_value(&annotation).expect("annotation as JSON")
    );

    let empty = export(&[], false);
    assert_valid(&validator, &empty);
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["first"]["items"], Value::Array(Vec::new()));
}

#[test]
fn the_schema_rejects_a_wrong_collection() {
    let validator = validator();
    let mut json = export(&[example()], false);
    json["type"] = Value::from("AnnotationPage");
    assert!(!validator.is_valid(&json));
    let mut json = export(&[example()], false);
    json["first"]["items"][0]["type"] = Value::from("Note");
    assert!(!validator.is_valid(&json));
}

#[test]
fn withheld_quotes_leave_no_text_quote() {
    let validator = validator();
    let annotation = example();
    let json = export(std::slice::from_ref(&annotation), true);
    assert_valid(&validator, &json);
    let text = json.to_string();
    assert!(!text.contains("TextQuoteSelector"), "{text}");
    assert!(!text.contains("Varianz der Differenz"), "{text}");
    let item = &json["first"]["items"][0];
    // The page and the note stay.
    assert_eq!(item["target"]["selector"][0]["value"], "page=12");
    assert_eq!(
        item["body"][0]["value"],
        "Gilt nur für **unabhängige** Stichproben."
    );

    // Without any other selector `selector` goes.
    let mut quote_only = annotation;
    if let Some(selectors) = quote_only.target.selector.as_mut() {
        selectors.remove(0);
    }
    let json = export(&[quote_only], true);
    assert_valid(&validator, &json);
    assert_eq!(json["first"]["items"][0]["target"].get("selector"), None);
}

/// A quote nested in a selector or a field of a newer version does not pass either.
#[test]
fn withheld_quotes_leave_no_nested_text_quote() {
    let mut value = serde_json::to_value(example()).expect("annotation as JSON");
    value["target"]["selector"]
        .as_array_mut()
        .expect("selectors")
        .push(serde_json::json!({
            "type": "RangeSelector",
            "startSelector": {"type": "TextQuoteSelector", "exact": "Anfang geheim"},
            "endSelector": {"type": "XPathSelector", "value": "/p[2]"}
        }));
    value["target"]["selector"][0]["refinedBy"] =
        serde_json::json!({"type": "TextQuoteSelector", "exact": "verfeinert geheim"});
    value["aa:context"] = serde_json::json!([{"type": "TextQuoteSelector", "exact": "neu geheim"}]);
    value["aa:more"] = serde_json::json!([
        {"type": ["TextQuoteSelector"], "exact": "Liste geheim"},
        {"@type": "oa:TextQuoteSelector", "exact": "Präfix geheim"},
        {"type": "http://www.w3.org/ns/oa#TextQuoteSelector", "exact": "IRI geheim"},
        {"type": "XPathSelector", "value": "/p[3]"}
    ]);
    let annotation: Annotation = serde_json::from_value(value).expect("annotation");

    let json = export(&[annotation], true);
    assert_valid(&validator(), &json);
    let text = json.to_string();
    assert!(!text.contains("geheim"), "{text}");
    assert!(!text.contains("TextQuoteSelector"), "{text}");
    // The page stays; the range without its start goes as a whole, other values stay.
    let item = &json["first"]["items"][0];
    let selectors = item["target"]["selector"].as_array().expect("selectors");
    assert_eq!(selectors.len(), 1);
    assert_eq!(selectors[0]["value"], "page=12");
    assert_eq!(
        item["aa:more"],
        serde_json::json!([{"type": "XPathSelector", "value": "/p[3]"}])
    );
}
