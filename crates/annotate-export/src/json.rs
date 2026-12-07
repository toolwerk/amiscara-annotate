//! Export as JSON: the annotations of a document as a W3C Annotation Collection with one
//! page (data concept, section 12; `docs/export.md`, section „JSON“). Each annotation is
//! written as it stands in the sidecar format (data concept, 5.1), so other programs read
//! the open format directly; `schema/v1/collection.schema.json` describes the result.

use annotate_model::{Annotation, Selector, default_context};
use serde_json::{Value, json};

/// Name of the app as `generator` of the collection.
const GENERATOR: &str = "Amiscara Annotate";

/// The annotations of one document as a W3C `AnnotationCollection`, pretty printed.
///
/// `id` names the collection (the link to the document), `label` is its title, `generated`
/// the time of the export (`yyyy-mm-ddThh:mm:ssZ`). The annotations stand unchanged in
/// `first.items`, in the order given. With `withhold_quotes` (the PDF denies copying, data
/// concept 12) every `TextQuoteSelector` is left out, a target without any other selector
/// loses `selector`; notes, pages and everything else stay.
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
            if withhold_quotes {
                serde_json::to_value(without_quotes(annotation))
            } else {
                serde_json::to_value(annotation)
            }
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

/// `annotation` without its quote: every `TextQuoteSelector` removed, `selector` dropped
/// when nothing is left.
fn without_quotes(annotation: &Annotation) -> Annotation {
    let mut annotation = annotation.clone();
    if let Some(selectors) = annotation.target.selector.as_mut() {
        selectors.retain(|selector| !matches!(selector, Selector::TextQuote(_)));
        if selectors.is_empty() {
            annotation.target.selector = None;
        }
    }
    annotation
}
