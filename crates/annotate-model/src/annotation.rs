//! Annotation as W3C Web Annotation with own fields under `aa:` (data concept, 5.1 and 5.3).
//!
//! Every structure keeps fields it does not know in `extra` and writes them back
//! unchanged, so an older device does not drop fields of a newer version. Unknown
//! motivations, kinds and selectors are kept as well.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::id::ObjectId;
use crate::ink::Ink;
use crate::serde_util::not_null;
use crate::{MAX_NOTE_CHARS, W3C_CONTEXT};

/// Writes and reads an enum with known values and a fallback that keeps the text.
macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $text:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
            /// A value of a newer version, kept as it is.
            Other(String),
        }

        impl $name {
            /// The value as written in the file.
            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $text,)+
                    Self::Other(text) => text,
                }
            }

            /// Reads a value; unknown text becomes `Other`.
            #[must_use]
            pub fn parse(text: &str) -> Self {
                match text {
                    $($text => Self::$variant,)+
                    other => Self::Other(other.to_owned()),
                }
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = <String as serde::Deserialize>::deserialize(deserializer)?;
                Ok(Self::parse(&text))
            }
        }
    };
}

pub(crate) use text_enum;

text_enum! {
    /// W3C motivation of an annotation.
    Motivation {
        /// Text markup.
        Highlighting => "highlighting",
        /// Note, text box, shapes, ink, stamp.
        Commenting => "commenting",
        /// Bookmark of a page.
        Bookmarking => "bookmarking",
        /// Link from annotation to annotation.
        Linking => "linking",
    }
}

text_enum! {
    /// Kind of an annotation in `aa:style.kind` (data concept, 5.3).
    StyleKind {
        /// Highlight.
        Highlight => "highlight",
        /// Underline.
        Underline => "underline",
        /// Strike-out.
        Strikeout => "strikeout",
        /// Squiggly underline.
        Squiggly => "squiggly",
        /// Note at a point.
        Note => "note",
        /// Text box.
        Textbox => "textbox",
        /// Ink.
        Ink => "ink",
        /// Line.
        Line => "line",
        /// Arrow.
        Arrow => "arrow",
        /// Rectangle.
        Rect => "rect",
        /// Ellipse.
        Ellipse => "ellipse",
        /// Polygon.
        Polygon => "polygon",
        /// Cloud.
        Cloud => "cloud",
        /// Stamp.
        Stamp => "stamp",
        /// Image.
        Image => "image",
        /// Bookmark.
        Bookmark => "bookmark",
        /// Link.
        Link => "link",
    }
}

text_enum! {
    /// Kind of pencil of an ink annotation in `aa:style.tool` (data concept, 5.3).
    InkTool {
        /// Pen: round tip, width with the pressure.
        Pen => "pen",
        /// Marker: wide tip, see-through.
        Marker => "marker",
        /// Fountain pen: width with the pressure, the direction and the tilt.
        Fountain => "fountain",
    }
}

text_enum! {
    /// Origin of an annotation in `aa:pdf.origin`.
    PdfOrigin {
        /// Made in the app.
        App => "app",
        /// Taken over from an annotation already in the PDF.
        Pdf => "pdf",
    }
}

/// An annotation as stored in a `put` line (data concept, 5.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    /// JSON-LD context, normally [`crate::default_context`].
    #[serde(rename = "@context")]
    pub context: Value,
    /// Id of the annotation, equal to the `id` of the log line.
    pub id: ObjectId,
    /// Always `Annotation`.
    #[serde(rename = "type")]
    pub kind: String,
    /// W3C motivation.
    pub motivation: Motivation,
    /// Creation time, `YYYY-MM-DDTHH:MM:SS(.f)Z`.
    pub created: String,
    /// Time of the last change, same form as `created`.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub modified: Option<String>,
    /// Author and device.
    pub creator: Creator,
    /// Notes. Tags are not here but in `aa:tags`.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub body: Option<Vec<Body>>,
    /// Tags as a set.
    #[serde(
        rename = "aa:tags",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub tags: Option<Vec<String>>,
    /// Document and the place in it that holds over all versions of the file.
    pub target: Target,
    /// Kind, color and opacity. One field when merging.
    #[serde(rename = "aa:style")]
    pub style: Style,
    /// Place of a note, text box or shape on its page, in PDF points (data concept, 5.1).
    /// A field of its own when merging, so moving on one device and recoloring on another
    /// keeps both.
    #[serde(
        rename = "aa:geometry",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub geometry: Option<Geometry>,
    /// Strokes of an ink annotation, in PDF points (data concept, 5.1 and 5.3). A field of
    /// its own when merging, like `aa:geometry`.
    #[serde(
        rename = "aa:ink",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub ink: Option<Ink>,
    /// Link to the annotation in the PDF when embedding.
    #[serde(
        rename = "aa:pdf",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub pdf: Option<PdfRef>,
    /// W3C generator: provider or agent and model of an accepted suggestion.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub generator: Option<Value>,
    /// Fields of a newer version, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Author of an annotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Creator {
    /// W3C type, normally `Person`.
    #[serde(
        rename = "type",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub kind: Option<String>,
    /// Author name from the settings.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    /// Device that created the annotation, as `urn:uuid:`.
    #[serde(rename = "aa:device")]
    pub device: ObjectId,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One body of an annotation, normally a note as `TextualBody` in Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    /// W3C type, normally `TextualBody`.
    #[serde(
        rename = "type",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub kind: Option<String>,
    /// Media type, normally `text/markdown`.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub format: Option<String>,
    /// W3C purpose, normally `commenting`.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub purpose: Option<String>,
    /// The text, at most [`MAX_NOTE_CHARS`] characters.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub value: Option<String>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Target of an annotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    /// Document id (data concept, section 4), equal to `doc` of the log line.
    pub source: ObjectId,
    /// Page and quote; the quote anchors over all versions of the file.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub selector: Option<Vec<Selector>>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One selector of a target.
#[derive(Debug, Clone, PartialEq)]
pub enum Selector {
    /// `FragmentSelector`, for PDFs `page=<n>` from 1.
    Fragment(FragmentSelector),
    /// `TextQuoteSelector` with quote and context.
    TextQuote(TextQuoteSelector),
    /// Any other selector, kept as it is.
    Other(Value),
}

const FRAGMENT_SELECTOR: &str = "FragmentSelector";
const TEXT_QUOTE_SELECTOR: &str = "TextQuoteSelector";

/// W3C `FragmentSelector`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FragmentSelector {
    /// Specification of the fragment, for PDFs `http://tools.ietf.org/rfc/rfc3778`.
    #[serde(
        rename = "conformsTo",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub conforms_to: Option<String>,
    /// The fragment, for example `page=12`.
    pub value: String,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// W3C `TextQuoteSelector`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextQuoteSelector {
    /// The quoted text, not empty.
    pub exact: String,
    /// Text right before the quote.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub prefix: Option<String>,
    /// Text right after the quote.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub suffix: Option<String>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Writes a selector struct with `type` first.
#[derive(Serialize)]
struct Tagged<'a, T> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(flatten)]
    inner: &'a T,
}

impl Serialize for Selector {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Fragment(inner) => Tagged {
                kind: FRAGMENT_SELECTOR,
                inner,
            }
            .serialize(serializer),
            Self::TextQuote(inner) => Tagged {
                kind: TEXT_QUOTE_SELECTOR,
                inner,
            }
            .serialize(serializer),
            Self::Other(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Selector {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let Value::Object(mut map) = value else {
            return Err(serde::de::Error::custom("selector is not an object"));
        };
        let kind = map.get("type").and_then(Value::as_str).map(str::to_owned);
        match kind.as_deref() {
            Some(FRAGMENT_SELECTOR) => {
                map.shift_remove("type");
                serde_json::from_value(Value::Object(map))
                    .map(Self::Fragment)
                    .map_err(serde::de::Error::custom)
            }
            Some(TEXT_QUOTE_SELECTOR) => {
                map.shift_remove("type");
                serde_json::from_value(Value::Object(map))
                    .map(Self::TextQuote)
                    .map_err(serde::de::Error::custom)
            }
            _ => Ok(Self::Other(Value::Object(map))),
        }
    }
}

/// Look of an annotation in `aa:style`. One field when merging: changing color and
/// opacity on two devices at the same time keeps one change as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Style {
    /// Kind (data concept, 5.3).
    pub kind: StyleKind,
    /// Color as `#RRGGBB`.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<String>,
    /// Opacity from 0 to 1.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub opacity: Option<f64>,
    /// Line width of a shape in PDF points, above 0 and at most [`MAX_LINE_WIDTH`].
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub width: Option<f64>,
    /// Font size of a text box in PDF points, above 0 and at most [`MAX_FONT_SIZE`].
    #[serde(
        rename = "fontSize",
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub font_size: Option<f64>,
    /// Kind of pencil of an ink annotation; without it a pen.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub tool: Option<InkTool>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Namespace of the UUIDv5 that names an annotation taken over from a PDF after its
/// document and its key in the PDF (data concept, 5.4): every device gives the same
/// annotation the same id.
pub const PDF_IMPORT_NAMESPACE: Uuid = Uuid::from_u128(0x9af8_556c_e2b6_4600_ab05_e65d_2a7d_281e);

impl ObjectId {
    /// Id of the annotation taken over from the annotation with `key` (`aa:pdf.nm`) in a
    /// file of the document `doc`: UUIDv5 in [`PDF_IMPORT_NAMESPACE`] of
    /// `<doc uuid in lower case>:<key>`, like the id of an anchor.
    #[must_use]
    pub fn of_pdf_annotation(doc: Self, key: &str) -> Self {
        let name = format!("{}:{key}", doc.as_uuid().hyphenated());
        Self::from_uuid(Uuid::new_v5(&PDF_IMPORT_NAMESPACE, name.as_bytes()))
    }
}

/// Largest line width of a shape in PDF points.
pub const MAX_LINE_WIDTH: f64 = 100.0;

/// Largest font size of a text box in PDF points.
pub const MAX_FONT_SIZE: f64 = 400.0;

/// Place of a note, text box or shape in `aa:geometry`, in PDF points in the coordinate
/// system of the page (origin bottom left, without page rotation), like the quads of an
/// anchor (data concept, 5.1 and 5.2). At most one of the known fields is set; a kind of
/// a newer version may bring its own field in `extra`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    /// A point `[x, y]`: the place of a note, the middle of its symbol, so it does not
    /// depend on the rotation of the page.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub point: Option<[f64; 2]>,
    /// A rectangle `[x1, y1, x2, y2]` with `x1 <= x2` and `y1 <= y2`: text box, rectangle,
    /// ellipse.
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub rect: Option<[f64; 4]>,
    /// A line `[x1, y1, x2, y2]` from its start to its end: line, arrow (head at the end).
    #[serde(
        default,
        deserialize_with = "not_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub line: Option<[f64; 4]>,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Geometry {
    /// Geometry with only a point.
    #[must_use]
    pub fn point(x: f64, y: f64) -> Self {
        Self {
            point: Some([x, y]),
            rect: None,
            line: None,
            extra: Map::new(),
        }
    }

    /// Geometry with only a rectangle.
    #[must_use]
    pub fn rect(rect: [f64; 4]) -> Self {
        Self {
            point: None,
            rect: Some(rect),
            line: None,
            extra: Map::new(),
        }
    }

    /// Geometry with only a line.
    #[must_use]
    pub fn line(line: [f64; 4]) -> Self {
        Self {
            point: None,
            rect: None,
            line: Some(line),
            extra: Map::new(),
        }
    }

    /// Checks the rules the types alone do not express.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self) -> Result<(), InvalidAnnotation> {
        let set = [
            self.point.is_some(),
            self.rect.is_some(),
            self.line.is_some(),
        ]
        .iter()
        .filter(|set| **set)
        .count();
        if set > 1 {
            return Err(invalid(
                "aa:geometry has more than one of point, rect, line",
            ));
        }
        let numbers = self
            .point
            .iter()
            .flatten()
            .chain(self.rect.iter().flatten())
            .chain(self.line.iter().flatten());
        for number in numbers {
            if !number.is_finite() {
                return Err(invalid(format!("aa:geometry number {number} not finite")));
            }
        }
        if let Some([x1, y1, x2, y2]) = self.rect
            && (x1 > x2 || y1 > y2)
        {
            return Err(invalid(format!(
                "aa:geometry.rect [{x1}, {y1}, {x2}, {y2}] not ordered"
            )));
        }
        Ok(())
    }
}

/// Link to the annotation in the PDF in `aa:pdf`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfRef {
    /// `/NM` of the PDF annotation.
    pub nm: String,
    /// Made in the app or taken over from the PDF.
    pub origin: PdfOrigin,
    /// Fields of a newer version.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Why an annotation or one of its fields is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidAnnotation(pub String);

impl fmt::Display for InvalidAnnotation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid annotation: {}", self.0)
    }
}

impl std::error::Error for InvalidAnnotation {}

fn invalid(text: impl Into<String>) -> InvalidAnnotation {
    InvalidAnnotation(text.into())
}

impl Annotation {
    /// Checks the rules the types alone do not express.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate(&self) -> Result<(), InvalidAnnotation> {
        validate_context(&self.context)?;
        if self.kind != "Annotation" {
            return Err(invalid(format!(
                "type is {:?}, expected \"Annotation\"",
                self.kind
            )));
        }
        validate_time("created", &self.created)?;
        if let Some(modified) = &self.modified {
            validate_time("modified", modified)?;
        }
        if let Some(body) = &self.body {
            validate_body(body)?;
        }
        if let Some(tags) = &self.tags {
            validate_tags(tags)?;
        }
        self.target.validate()?;
        self.style.validate()?;
        if let Some(geometry) = &self.geometry {
            geometry.validate()?;
        }
        if let Some(ink) = &self.ink {
            ink.validate()?;
        }
        if let Some(pdf) = &self.pdf {
            pdf.validate()?;
        }
        Ok(())
    }

    /// Checks the fields of a `patch` line on an annotation: `@context`, `id`, `type`
    /// cannot change, a changed target must stay on `doc`, known fields must be valid,
    /// optional fields may be `null` (removed). Unknown fields pass.
    ///
    /// # Errors
    ///
    /// The first rule that is broken.
    pub fn validate_patch(
        data: &Map<String, Value>,
        doc: ObjectId,
    ) -> Result<(), InvalidAnnotation> {
        for (key, value) in data {
            match key.as_str() {
                "@context" | "id" | "type" => {
                    return Err(invalid(format!("patch cannot change {key}")));
                }
                "motivation" => {
                    parse_field::<Motivation>(key, value)?;
                }
                "created" => validate_time(key, &parse_field::<String>(key, value)?)?,
                "creator" => {
                    parse_field::<Creator>(key, value)?;
                }
                "target" => {
                    let target = parse_field::<Target>(key, value)?;
                    target.validate()?;
                    if target.source != doc {
                        return Err(invalid("target.source differs from doc"));
                    }
                }
                "aa:style" => parse_field::<Style>(key, value)?.validate()?,
                "modified" if !value.is_null() => {
                    validate_time(key, &parse_field::<String>(key, value)?)?;
                }
                "body" if !value.is_null() => {
                    validate_body(&parse_field::<Vec<Body>>(key, value)?)?
                }
                "aa:tags" if !value.is_null() => {
                    validate_tags(&parse_field::<Vec<String>>(key, value)?)?;
                }
                "aa:pdf" if !value.is_null() => parse_field::<PdfRef>(key, value)?.validate()?,
                "aa:geometry" if !value.is_null() => {
                    parse_field::<Geometry>(key, value)?.validate()?;
                }
                "aa:ink" if !value.is_null() => parse_field::<Ink>(key, value)?.validate()?,
                _ => {}
            }
        }
        Ok(())
    }
}

fn parse_field<T: serde::de::DeserializeOwned>(
    key: &str,
    value: &Value,
) -> Result<T, InvalidAnnotation> {
    T::deserialize(value).map_err(|err| invalid(format!("{key}: {err}")))
}

/// `@context` must name the W3C context, as a string or within an array.
fn validate_context(context: &Value) -> Result<(), InvalidAnnotation> {
    let ok = match context {
        Value::String(text) => text == W3C_CONTEXT,
        Value::Array(items) => items.iter().any(|item| item == W3C_CONTEXT),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(invalid(format!("@context does not name {W3C_CONTEXT}")))
    }
}

/// `YYYY-MM-DDTHH:MM:SS` with optional fraction and `Z`, fields in range.
fn validate_time(key: &str, text: &str) -> Result<(), InvalidAnnotation> {
    if is_time(text) {
        Ok(())
    } else {
        Err(invalid(format!(
            "{key} {text:?} is not YYYY-MM-DDTHH:MM:SS(.f)Z"
        )))
    }
}

fn is_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes.last() != Some(&b'Z') {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = bytes.get(range)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        Some(part.iter().fold(0, |acc, b| acc * 10 + u32::from(b - b'0')))
    };
    let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if separators
        .iter()
        .any(|&(at, sep)| bytes.get(at) != Some(&sep))
    {
        return false;
    }
    let (Some(_), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        digits(0..4),
        digits(5..7),
        digits(8..10),
        digits(11..13),
        digits(14..16),
        digits(17..19),
    ) else {
        return false;
    };
    let in_range = (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 59;
    // After the seconds only `Z` or `.` with at least one digit and `Z`.
    let rest = &bytes[19..bytes.len() - 1];
    let fraction_ok = match rest.split_first() {
        None => true,
        Some((b'.', digits)) => !digits.is_empty() && digits.iter().all(u8::is_ascii_digit),
        Some(_) => false,
    };
    in_range && fraction_ok
}

fn validate_body(body: &[Body]) -> Result<(), InvalidAnnotation> {
    for item in body {
        if let Some(value) = &item.value {
            let chars = value.chars().count();
            if chars > MAX_NOTE_CHARS {
                return Err(invalid(format!(
                    "note has {chars} characters, at most {MAX_NOTE_CHARS} allowed"
                )));
            }
        }
    }
    Ok(())
}

fn validate_tags(tags: &[String]) -> Result<(), InvalidAnnotation> {
    let mut seen = HashSet::new();
    for tag in tags {
        if tag.is_empty() {
            return Err(invalid("empty tag"));
        }
        if !seen.insert(tag.as_str()) {
            return Err(invalid(format!("tag {tag:?} twice")));
        }
    }
    Ok(())
}

impl Target {
    fn validate(&self) -> Result<(), InvalidAnnotation> {
        for selector in self.selector.iter().flatten() {
            match selector {
                Selector::Fragment(fragment) if fragment.value.is_empty() => {
                    return Err(invalid("empty FragmentSelector value"));
                }
                Selector::TextQuote(quote) if quote.exact.is_empty() => {
                    return Err(invalid("empty TextQuoteSelector exact"));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Style {
    fn validate(&self) -> Result<(), InvalidAnnotation> {
        if let Some(color) = &self.color {
            let bytes = color.as_bytes();
            let ok = bytes.len() == 7
                && bytes[0] == b'#'
                && bytes[1..].iter().all(u8::is_ascii_hexdigit);
            if !ok {
                return Err(invalid(format!("color {color:?} is not #RRGGBB")));
            }
        }
        if let Some(opacity) = self.opacity
            && !(0.0..=1.0).contains(&opacity)
        {
            return Err(invalid(format!("opacity {opacity} not within 0 to 1")));
        }
        if let Some(width) = self.width
            && !(width > 0.0 && width <= MAX_LINE_WIDTH)
        {
            return Err(invalid(format!(
                "width {width} not above 0 and at most {MAX_LINE_WIDTH}"
            )));
        }
        if let Some(size) = self.font_size
            && !(size > 0.0 && size <= MAX_FONT_SIZE)
        {
            return Err(invalid(format!(
                "fontSize {size} not above 0 and at most {MAX_FONT_SIZE}"
            )));
        }
        Ok(())
    }
}

impl PdfRef {
    fn validate(&self) -> Result<(), InvalidAnnotation> {
        if self.nm.is_empty() {
            return Err(invalid("empty aa:pdf.nm"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_of_a_pdf_annotation_follows_document_and_key() {
        let doc: ObjectId = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b"
            .parse()
            .expect("valid id");
        let other: ObjectId = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6c"
            .parse()
            .expect("valid id");
        let id = ObjectId::of_pdf_annotation(doc, "hl-1");
        assert_eq!(id, ObjectId::of_pdf_annotation(doc, "hl-1"));
        assert_eq!(id.as_uuid().get_version_num(), 5);
        assert_ne!(id, ObjectId::of_pdf_annotation(doc, "hl-2"));
        assert_ne!(id, ObjectId::of_pdf_annotation(other, "hl-1"));
        let name = "01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b:hl-1";
        assert_eq!(
            id.as_uuid(),
            &Uuid::new_v5(&PDF_IMPORT_NAMESPACE, name.as_bytes())
        );
    }

    #[test]
    fn time_form() {
        for ok in [
            "2026-11-20T14:03:11Z",
            "2026-11-20T14:03:11.5Z",
            "2026-11-20T14:03:11.123456Z",
            "2026-12-31T23:59:59Z",
        ] {
            assert!(is_time(ok), "{ok}");
        }
        for bad in [
            "2026-11-20T14:03:11",
            "2026-11-20 14:03:11Z",
            "2026-11-20T14:03:11+01:00",
            "2026-11-20T14:03:11.Z",
            "2026-13-20T14:03:11Z",
            "2026-00-20T14:03:11Z",
            "2026-11-32T14:03:11Z",
            "2026-11-20T24:03:11Z",
            "2026-11-20T14:60:11Z",
            "2026-11-20T14:03:60Z",
            "2026-11-20t14:03:11z",
            "26-11-20T14:03:11Z",
            "2026-11-20T14:03:11.5xZ",
        ] {
            assert!(!is_time(bad), "{bad}");
        }
    }

    #[test]
    fn unknown_kind_and_selector_are_kept() {
        let style: Style =
            serde_json::from_str(r##"{"kind":"hexagon","color":"#00ff00","aa:corners":6}"##)
                .expect("style");
        assert_eq!(style.kind, StyleKind::Other("hexagon".into()));
        assert_eq!(
            serde_json::to_string(&style).expect("json"),
            r##"{"kind":"hexagon","color":"#00ff00","aa:corners":6}"##
        );
        let selector: Selector =
            serde_json::from_str(r#"{"type":"XPathSelector","value":"/p[1]"}"#).expect("selector");
        assert!(matches!(selector, Selector::Other(_)));
        assert_eq!(
            serde_json::to_string(&selector).expect("json"),
            r#"{"type":"XPathSelector","value":"/p[1]"}"#
        );
    }

    #[test]
    fn known_selector_writes_type_first_and_keeps_extra() {
        let text = r#"{"type":"TextQuoteSelector","exact":"Varianz","prefix":"die ","aa:hint":1}"#;
        let selector: Selector = serde_json::from_str(text).expect("selector");
        let Selector::TextQuote(quote) = &selector else {
            panic!("not a TextQuoteSelector");
        };
        assert_eq!(quote.exact, "Varianz");
        assert_eq!(quote.extra.get("aa:hint"), Some(&Value::from(1)));
        assert_eq!(serde_json::to_string(&selector).expect("json"), text);
    }
}
