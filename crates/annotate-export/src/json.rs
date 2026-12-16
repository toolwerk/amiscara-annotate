//! Export as JSON: the annotations of a document as a W3C Annotation Collection with one
//! page (data concept, section 12; `docs/export.md`, section „JSON“). Each annotation is
//! written as it stands in the sidecar format (data concept, 5.1), so other programs read
//! the open format directly; `schema/v1/collection.schema.json` describes the result.

use annotate_model::{Annotation, default_context};
use serde_json::{Value, json};

/// Name of the app as `generator` of the collection.
const GENERATOR: &str = "Amiscara Annotate";

/// The annotations of one document as a W3C `AnnotationCollection`, pretty printed.
///
/// `id` names the collection (the link to the document), `label` is its title, `generated`
/// the time of the export (`yyyy-mm-ddThh:mm:ssZ`). The annotations stand unchanged in
/// `first.items`, in the order given. With `withhold_quotes` (the PDF denies copying, data
/// concept 12) every `TextQuoteSelector` is left out, also one nested in another selector
/// or in a field of a newer version; a target without any other selector loses `selector`.
/// Notes, pages and everything else stay.
///
/// # Errors
///
/// An annotation that cannot be written as JSON; the types of the model always can.
pub fn collection(
    id: &str,
    label: &str,
    generated: &str,
    annotations: &[Annotation],
    withhold_quotes: bool,
) -> Result<String, serde_json::Error> {
    let items = annotations
        .iter()
        .map(|annotation| {
            let mut item = serde_json::to_value(annotation)?;
            if withhold_quotes {
                withhold(&mut item);
            }
            Ok(item)
        })
        .collect::<Result<Vec<Value>, _>>()?;
    let collection = json!({
        "@context": default_context(),
        "id": id,
        "type": "AnnotationCollection",
        "label": label,
        "total": items.len(),
        "generated": generated,
        "generator": { "type": "Software", "name": GENERATOR },
        "first": {
            "id": format!("{id}#1"),
            "type": "AnnotationPage",
            "startIndex": 0,
            "items": items,
        },
    });
    serde_json::to_string_pretty(&collection)
}

/// Removes every quote from an annotation written as JSON; `selector` goes when nothing is
/// left in it.
fn withhold(item: &mut Value) {
    strip_quotes(item);
    if let Some(target) = item.get_mut("target").and_then(Value::as_object_mut)
        && target
            .get("selector")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    {
        target.remove("selector");
    }
}

/// Removes every quote at any depth, from lists and from fields such as `refinedBy` or a
/// field of a newer version: each object of type `TextQuoteSelector` ([`is_quote`]) and
/// each selector with such an end (a `RangeSelector` without it would be invalid). Quote
/// text in another form is not recognised; the format keeps it in `TextQuoteSelector`.
fn strip_quotes(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, field| !holds_quote(field));
            map.values_mut().for_each(strip_quotes);
        }
        Value::Array(items) => {
            items.retain(|item| !holds_quote(item));
            items.iter_mut().for_each(strip_quotes);
        }
        _ => {}
    }
}

/// A quote, or a selector whose start or end is one.
fn holds_quote(value: &Value) -> bool {
    is_quote(value)
        || ["startSelector", "endSelector"]
            .iter()
            .any(|end| value.get(end).is_some_and(is_quote))
}

/// Whether `value` is a `TextQuoteSelector`: `type` or `@type` as text or in a list, also
/// with the prefix `oa:` or as the full IRI.
fn is_quote(value: &Value) -> bool {
    let named = |name: &Value| {
        name.as_str().is_some_and(|name| {
            name == "TextQuoteSelector"
                || name == "oa:TextQuoteSelector"
                || name == "http://www.w3.org/ns/oa#TextQuoteSelector"
        })
    };
    ["type", "@type"].iter().any(|key| match value.get(key) {
        Some(Value::Array(names)) => names.iter().any(named),
        Some(name) => named(name),
        None => false,
    })
}
