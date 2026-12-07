//! Data model of Amiscara Annotate: annotations, anchors and the open sidecar format.
//!
//! Platform-neutral, free of I/O, engine dependencies and system time. The format is
//! described in `docs/datenkonzept.md` (sections 4, 5 and 6) and as JSON Schema in
//! `schema/v1/`. The reader here checks lines itself; the schema documents the format,
//! and the tests in `tests/format.rs` show that both accept and reject the same lines.
//! [`merge`] merges the lines of all devices into the state of each object (data
//! concept, 6.3), tested in `tests/merge.rs` and `tests/merge_properties.rs`.

pub mod anchor;
pub mod annotation;
pub mod document;
pub mod hlc;
pub mod id;
pub mod ink;
pub mod library;
pub mod line;
pub mod link;
pub mod merge;
pub mod readpos;
mod serde_util;

pub use anchor::{ANCHOR_NAMESPACE, Anchor, AnchorSource, InvalidAnchor};
pub use annotation::{
    Annotation, Body, Creator, FragmentSelector, Geometry, InkTool, InvalidAnnotation,
    MAX_FONT_SIZE, MAX_LINE_WIDTH, Motivation, PDF_IMPORT_NAMESPACE, PdfOrigin, PdfRef, Selector,
    Style, StyleKind, Target, TextQuoteSelector,
};
pub use document::{Document, EMBEDDED_ID_KEY, InvalidDocument, MAX_PDF_ID_BYTES, is_sha256};
pub use hlc::{Hlc, HlcClock, HlcError, MAX_HLC_MILLIS};
pub use id::{DeviceId, IdError, ObjectId};
pub use ink::{
    Ink, InkSample, InkStroke, MAX_INK_ALTITUDE, MAX_INK_AZIMUTH, MAX_INK_COORDINATE,
    MAX_INK_POINTS, MAX_INK_PRESSURE, MAX_INK_STROKES, MAX_INK_TIME,
};
pub use library::{ColorMeaning, InvalidLibrary, LibrarySettings, MAX_COLORS, MAX_MEANING_CHARS};
pub use line::{LineError, LogLine, ObjectType, Op};
pub use link::{LINK_SCHEME, LinkError, OpenLink, parse_id};
pub use merge::{MergeError, ObjectState, ObjectStatus};
pub use readpos::{InvalidReadPos, READPOS_NAMESPACE, ReadPos, ReadView};

/// Format version of a log line (`v`). Stays 1 as long as fields are only added.
pub const FORMAT_VERSION: u32 = 1;

/// Largest log line in bytes, without the line end (data concept, section 14).
pub const MAX_LINE_BYTES: usize = 1_048_576;

/// Largest note text of one annotation body, in characters (data concept, section 14).
pub const MAX_NOTE_CHARS: usize = 100_000;

/// JSON-LD context of the W3C Web Annotation Data Model.
pub const W3C_CONTEXT: &str = "http://www.w3.org/ns/anno.jsonld";

/// Namespace of the own fields with the prefix `aa:`.
pub const AA_NAMESPACE: &str = "https://staude.net/ns/amiscara-annotate/v1#";

/// The `@context` every new annotation carries: the W3C context and the `aa:` prefix.
#[must_use]
pub fn default_context() -> serde_json::Value {
    serde_json::json!([W3C_CONTEXT, { "aa": AA_NAMESPACE }])
}
