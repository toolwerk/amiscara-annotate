//! Notes, text boxes and shapes: a pop-up note at a point, a text box and a rectangle,
//! ellipse, line or arrow on a page (data concept, 5.1 and 5.3; `docs/app.md`, section
//! „Notizen, Textfelder und Formen“).
//!
//! Their place stands in `aa:geometry` in PDF points of the unrotated page, origin bottom
//! left; the app sees it as [`ShapeGeometry`] in points of the displayed page, origin top
//! left, like the quads of a markup. They have no quote: a new version of the file whose
//! pages moved leaves them at the same page number and place.

use annotate_anchor::page_selector;
use annotate_engine::PageFrame;
use annotate_model::{
    Annotation, Body, Creator, Geometry, MAX_LINE_WIDTH, Motivation, ObjectId, ObjectType, Op,
    PdfOrigin, PdfRef, Selector, Style, StyleKind, Target, default_context,
};
use annotate_store::{Change, time_of};
use serde_json::{Map, Value};

use super::{
    Created, DEFAULT_COLOR, DocumentHandle, LibraryMarkups, Markup, MarkupError, OtherNote,
    UndoStep, Written, from_pdf, is_own, new_id, note_of, opacity_of, pdf_nm, selector_page,
    to_map,
};
use crate::session::Document;

/// Line width of a new shape in PDF points.
pub const SHAPE_LINE_WIDTH: f64 = 2.0;

/// Font size of a new text box in PDF points.
pub const TEXTBOX_FONT_SIZE: f64 = 12.0;

/// Place of a note, text box or shape in points of the displayed page (origin top left,
/// y growing downwards).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShapeGeometry {
    /// Place of a note: the middle of its symbol.
    Point { x: f32, y: f32 },
    /// Text box, rectangle, ellipse: `left <= right`, `top <= bottom`.
    Rect {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    },
    /// Line or arrow from its start to its end (the head of an arrow).
    Line { x1: f32, y1: f32, x2: f32, y2: f32 },
}

/// Which geometry a kind has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// Markup on text: highlight, underline, strike-out, squiggly.
    Text,
    /// Note.
    Point,
    /// Text box.
    TextBox,
    /// Rectangle and ellipse.
    Area,
    /// Line and arrow.
    Stroke,
    /// Ink, placed by its strokes (`ink`).
    Ink,
}

/// The class of `kind`; `None` for a kind the app does not show yet (stamp, ...).
pub(crate) const fn class_of(kind: &StyleKind) -> Option<Class> {
    match kind {
        StyleKind::Highlight
        | StyleKind::Underline
        | StyleKind::Strikeout
        | StyleKind::Squiggly => Some(Class::Text),
        StyleKind::Note => Some(Class::Point),
        StyleKind::Textbox => Some(Class::TextBox),
        StyleKind::Rect | StyleKind::Ellipse => Some(Class::Area),
        StyleKind::Line | StyleKind::Arrow => Some(Class::Stroke),
        StyleKind::Ink => Some(Class::Ink),
        _ => None,
    }
}

/// The class `annotation` is shown in: the class of its kind, but a note for a markup on
/// text kept as a note (motivation `commenting` with a point) whose kind a device that did
/// not know the change set back since (#221): kind and color are one field, so such a
/// change of color brings back the old kind.
pub(super) fn shown_class(annotation: &Annotation) -> Option<Class> {
    let class = class_of(&annotation.style.kind)?;
    let kept_as_note = class == Class::Text
        && annotation.motivation == Motivation::Commenting
        && annotation
            .geometry
            .as_ref()
            .is_some_and(|geometry| geometry.point.is_some());
    Some(if kept_as_note { Class::Point } else { class })
}

/// Whether `class` is placed by a geometry: note, text box and shape.
const fn has_geometry(class: Class) -> bool {
    matches!(
        class,
        Class::Point | Class::TextBox | Class::Area | Class::Stroke
    )
}

/// Whether `geometry` is the geometry of `class`.
const fn fits(class: Class, geometry: &ShapeGeometry) -> bool {
    matches!(
        (class, geometry),
        (Class::Point, ShapeGeometry::Point { .. })
            | (Class::TextBox | Class::Area, ShapeGeometry::Rect { .. })
            | (Class::Stroke, ShapeGeometry::Line { .. })
    )
}

/// Rounded to 1/100 point, as the quads of an anchor.
fn round(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "points of a page, far inside the range of f32"
)]
pub(super) const fn narrow(value: f64) -> f32 {
    value as f32
}

/// Width and height of the displayed page; `None` for an unknown frame.
pub(super) fn display_size(frame: &PageFrame) -> Option<(f32, f32)> {
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return None;
    }
    Some(match frame.rotation {
        90 | 270 => (frame.height, frame.width),
        _ => (frame.width, frame.height),
    })
}

impl ShapeGeometry {
    /// The same geometry kept on the displayed page; rectangle corners in order. Not a
    /// number becomes 0.
    #[must_use]
    pub fn clamped(self, frame: &PageFrame) -> Self {
        let (width, height) = display_size(frame).unwrap_or((f32::MAX, f32::MAX));
        let x = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, width) };
        let y = |v: f32| {
            if v.is_nan() {
                0.0
            } else {
                v.clamp(0.0, height)
            }
        };
        match self {
            Self::Point { x: px, y: py } => Self::Point { x: x(px), y: y(py) },
            Self::Rect {
                left,
                top,
                right,
                bottom,
            } => Self::Rect {
                left: x(left.min(right)),
                top: y(top.min(bottom)),
                right: x(left.max(right)),
                bottom: y(top.max(bottom)),
            },
            Self::Line { x1, y1, x2, y2 } => Self::Line {
                x1: x(x1),
                y1: y(y1),
                x2: x(x2),
                y2: y(y2),
            },
        }
    }

    /// `aa:geometry` of this geometry on a page with `frame`: kept on the page, in PDF
    /// points, rounded to 1/100.
    #[must_use]
    pub fn to_pdf(self, frame: &PageFrame) -> Geometry {
        let point = |x: f32, y: f32| {
            let (u, v) = frame.to_pdf(x, y);
            (round(u), round(v))
        };
        match self.clamped(frame) {
            Self::Point { x, y } => {
                let (u, v) = point(x, y);
                Geometry::point(u, v)
            }
            Self::Rect {
                left,
                top,
                right,
                bottom,
            } => {
                let (ax, ay) = point(left, top);
                let (bx, by) = point(right, bottom);
                Geometry::rect([ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)])
            }
            Self::Line { x1, y1, x2, y2 } => {
                let (ax, ay) = point(x1, y1);
                let (bx, by) = point(x2, y2);
                Geometry::line([ax, ay, bx, by])
            }
        }
    }

    /// The displayed geometry of `geometry` on a page with `frame`; `None` without a known
    /// field.
    #[must_use]
    pub fn from_pdf(geometry: &Geometry, frame: &PageFrame) -> Option<Self> {
        let point = |x: f64, y: f64| frame.to_display(narrow(x), narrow(y));
        if let Some([x, y]) = geometry.point {
            let (x, y) = point(x, y);
            return Some(Self::Point { x, y });
        }
        if let Some([x1, y1, x2, y2]) = geometry.rect {
            let (ax, ay) = point(x1, y1);
            let (bx, by) = point(x2, y2);
            return Some(Self::Rect {
                left: ax.min(bx),
                top: ay.min(by),
                right: ax.max(bx),
                bottom: ay.max(by),
            });
        }
        let [x1, y1, x2, y2] = geometry.line?;
        let (x1, y1) = point(x1, y1);
        let (x2, y2) = point(x2, y2);
        Some(Self::Line { x1, y1, x2, y2 })
    }

    /// The upper edge, to order markups on a page.
    #[must_use]
    pub const fn top(&self) -> f32 {
        match *self {
            Self::Point { y, .. } => y,
            Self::Rect { top, .. } => top,
            Self::Line { y1, y2, .. } => y1.min(y2),
        }
    }
}

/// The page of the page selector of `annotation`.
pub(super) fn annotation_page(annotation: &Annotation) -> Option<u32> {
    annotation
        .target
        .selector
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find_map(|selector| match selector {
            Selector::Fragment(fragment) => selector_page(&fragment.value),
            _ => None,
        })
}

pub(super) fn text_body(format: &str, text: &str) -> Body {
    Body {
        kind: Some("TextualBody".into()),
        format: Some(format.into()),
        purpose: Some("commenting".into()),
        value: Some(text.to_owned()),
        extra: Map::new(),
    }
}

impl LibraryMarkups {
    /// The note, text box or shape `annotation` on its page of `document`; `None` for any
    /// other annotation, one whose geometry does not fit its kind, and one on a page the
    /// file does not have.
    pub(super) fn place_shape(
        state: &annotate_model::ObjectState,
        annotation: &Annotation,
        document: &Document,
        device: ObjectId,
    ) -> Option<Markup> {
        if annotation.motivation != Motivation::Commenting {
            return None;
        }
        let style = &annotation.style;
        let class = shown_class(annotation).filter(|class| has_geometry(*class))?;
        // A markup on text kept as a note shows as a note (`shown_class`).
        let kind = if class_of(&style.kind) == Some(class) {
            style.kind.clone()
        } else {
            StyleKind::Note
        };
        let page = annotation_page(annotation)?;
        if page >= document.page_count() {
            return None;
        }
        let text = document.page_text(page).ok()?;
        let geometry = ShapeGeometry::from_pdf(annotation.geometry.as_ref()?, &text.frame)?;
        if !fits(class, &geometry) {
            return None;
        }
        Some(Markup {
            id: annotation.id,
            color: style
                .color
                .clone()
                .unwrap_or_else(|| DEFAULT_COLOR.to_owned()),
            opacity: if kind == style.kind {
                style.opacity.unwrap_or_else(|| opacity_of(&kind))
            } else {
                opacity_of(&kind)
            },
            kind,
            page,
            quads: Vec::new(),
            chars: [0, 0],
            quote: String::new(),
            note: annotation
                .body
                .as_ref()
                .and_then(|bodies| bodies.iter().find_map(|body| body.value.clone())),
            other_notes: state
                .other_versions()
                .into_iter()
                .map(|(version, value)| OtherNote {
                    version,
                    text: note_of(value.as_ref()),
                })
                .collect(),
            time: annotation
                .modified
                .clone()
                .unwrap_or_else(|| annotation.created.clone()),
            author: annotation.creator.name.clone(),
            own: is_own(annotation, device),
            from_pdf: from_pdf(annotation),
            geometry: Some(geometry),
            line_width: style
                .width
                .or((class == Class::Area || class == Class::Stroke).then_some(SHAPE_LINE_WIDTH)),
            font_size: style
                .font_size
                .or((class == Class::TextBox).then_some(TEXTBOX_FONT_SIZE)),
            ink: None,
            tool: None,
            tags: annotation.tags.clone().unwrap_or_default(),
        })
    }

    /// Creates a note, text box or shape of `kind` at `geometry` (points of the displayed
    /// page `page` of `document`, the open file of `handle`) in `color` (`#RRGGBB`). A note
    /// and a text box come into being with their first character: `text` is the note in
    /// Markdown or the text of the box as plain text, and must not be empty; a shape may
    /// carry a note. `width` is the line width of a shape in PDF points, [`SHAPE_LINE_WIDTH`]
    /// without one; a note and a text box have none. A file that is no document yet becomes
    /// one. Writes one `put`, without an anchor.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for a kind that is none of note, text box, rectangle,
    /// ellipse, line or arrow, a geometry that does not fit it, an empty text of a note
    /// or text box and a width not above 0 or above [`MAX_LINE_WIDTH`];
    /// [`MarkupError::NotMarkable`] for a copy not taken over and an ambiguous file;
    /// [`MarkupError::Engine`] if the page cannot be read; [`MarkupError::Store`] if
    /// writing fails.
    #[allow(
        clippy::too_many_arguments,
        reason = "one call per gesture, as the shell has the values"
    )]
    pub fn create_shape(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        page: u32,
        kind: StyleKind,
        geometry: ShapeGeometry,
        color: &str,
        text: Option<&str>,
        width: Option<f64>,
    ) -> Result<Created, MarkupError> {
        let class = class_of(&kind)
            .filter(|class| has_geometry(*class))
            .ok_or_else(|| MarkupError::Invalid(format!("{} is no shape", kind.as_str())))?;
        if !fits(class, &geometry) {
            return Err(MarkupError::Invalid(format!(
                "geometry does not fit {}",
                kind.as_str()
            )));
        }
        let lined = matches!(class, Class::Area | Class::Stroke);
        let width = match width {
            Some(width) if lined => line_width(width)?,
            _ => SHAPE_LINE_WIDTH,
        };
        let text = text.filter(|text| !text.trim().is_empty());
        let body = match (class, text) {
            (Class::Point | Class::TextBox, None) => {
                return Err(MarkupError::Invalid(format!(
                    "{} without text",
                    kind.as_str()
                )));
            }
            (Class::TextBox, Some(text)) => Some(vec![text_body("text/plain", text)]),
            (_, Some(text)) => Some(vec![text_body("text/markdown", text)]),
            (_, None) => None,
        };
        if page >= document.page_count() {
            return Err(MarkupError::Invalid(format!("no page {page}")));
        }
        let frame = document.page_text(page)?.frame;
        let shown = geometry.clamped(&frame);
        let id = new_id();
        let before = self.identity.id();
        let doc = self.document_for_writing(handle)?;
        let style = Style {
            kind: kind.clone(),
            color: Some(color.to_owned()),
            opacity: Some(opacity_of(&kind)),
            width: lined.then_some(width),
            font_size: (class == Class::TextBox).then_some(TEXTBOX_FONT_SIZE),
            tool: None,
            extra: Map::new(),
        };
        let author = self.settings.author();
        let annotation = Annotation {
            context: default_context(),
            id,
            kind: "Annotation".into(),
            motivation: Motivation::Commenting,
            created: time_of(self.clock.now_ms()),
            modified: None,
            creator: Creator {
                kind: Some("Person".into()),
                name: author.clone(),
                device: self.identity.id().to_urn(),
                extra: Map::new(),
            },
            body,
            tags: None,
            target: Target {
                source: doc,
                selector: Some(vec![Selector::Fragment(page_selector(page))]),
                extra: Map::new(),
            },
            style,
            geometry: Some(shown.to_pdf(&frame)),
            ink: None,
            pdf: Some(PdfRef {
                nm: pdf_nm(id),
                origin: PdfOrigin::App,
                extra: Map::new(),
            }),
            generator: None,
            extra: Map::new(),
        };
        annotation
            .validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        self.store.write(Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base: None,
            data: Some(to_map(&annotation)?),
        })?;
        let shown = annotation
            .geometry
            .as_ref()
            .and_then(|geometry| ShapeGeometry::from_pdf(geometry, &frame))
            .unwrap_or(shown);
        let markup = Markup {
            id,
            kind,
            color: color.to_owned(),
            opacity: opacity_of(&annotation.style.kind),
            page,
            quads: Vec::new(),
            chars: [0, 0],
            quote: String::new(),
            note: text.map(str::to_owned),
            other_notes: Vec::new(),
            time: annotation.created,
            author,
            own: true,
            from_pdf: false,
            geometry: Some(shown),
            line_width: annotation.style.width,
            font_size: annotation.style.font_size,
            ink: None,
            tool: None,
            tags: Vec::new(),
        };
        Ok(Created {
            markup,
            written: Written {
                device_changed: self.identity.id() != before,
                undo: Some(UndoStep::delete(id, doc)),
            },
        })
    }

    /// The live note, text box or shape `id` with its document, class and page frame
    /// in `document`, and its fields.
    #[allow(clippy::type_complexity, reason = "one reading, used in two places")]
    fn shape(
        &self,
        id: ObjectId,
        document: &Document,
    ) -> Result<(Annotation, ObjectId, Class, PageFrame, Map<String, Value>), MarkupError> {
        let (annotation, doc, fields) = self.annotation(id)?;
        // A markup on text kept as a note moves as a note (#221).
        let class = shown_class(&annotation)
            .filter(|class| has_geometry(*class))
            .ok_or_else(|| MarkupError::Invalid("no note, text box or shape".into()))?;
        let page = annotation_page(&annotation)
            .filter(|page| *page < document.page_count())
            .ok_or_else(|| MarkupError::Invalid("page not in the file".into()))?;
        let frame = document.page_text(page)?.frame;
        Ok((annotation, doc, class, frame, fields))
    }

    /// Moves or resizes the note, text box or shape `id` to `geometry` (points of its
    /// displayed page in `document`). Writes one `patch` with only `aa:geometry`.
    ///
    /// # Errors
    ///
    /// [`MarkupError::UnknownMarkup`] if there is no such annotation outside the trash,
    /// [`MarkupError::Invalid`] if it is no note, text box or shape or the geometry does
    /// not fit its kind, [`MarkupError::Store`] if writing fails.
    pub fn set_geometry(
        &self,
        id: ObjectId,
        document: &Document,
        geometry: ShapeGeometry,
    ) -> Result<Written, MarkupError> {
        let (_, doc, class, frame, fields) = self.shape(id, document)?;
        if !fits(class, &geometry) {
            return Err(MarkupError::Invalid(
                "geometry does not fit the kind".into(),
            ));
        }
        let mut data = Map::new();
        data.insert(
            "aa:geometry".into(),
            Value::Object(to_map(&geometry.to_pdf(&frame))?),
        );
        self.patch(id, doc, data, None, Some(&fields))
    }

    /// Gives the rectangle, ellipse, line or arrow `id` the line width `width` in PDF
    /// points: one `patch` of `aa:style` as a whole; kind, color, opacity and fields of a
    /// newer version stay.
    ///
    /// # Errors
    ///
    /// [`MarkupError::UnknownMarkup`] if there is no such annotation outside the trash,
    /// [`MarkupError::Invalid`] for any other annotation and a width not above 0 or above
    /// [`MAX_LINE_WIDTH`], [`MarkupError::Store`] if writing fails.
    pub fn set_width(&self, id: ObjectId, width: f64) -> Result<Written, MarkupError> {
        let (annotation, doc, fields) = self.annotation(id)?;
        if !matches!(
            class_of(&annotation.style.kind),
            Some(Class::Area | Class::Stroke)
        ) || annotation.motivation != Motivation::Commenting
        {
            return Err(MarkupError::Invalid("no shape with a line".into()));
        }
        let style = Style {
            width: Some(line_width(width)?),
            ..annotation.style
        };
        let mut data = Map::new();
        data.insert("aa:style".into(), Value::Object(to_map(&style)?));
        self.patch(id, doc, data, None, Some(&fields))
    }

    /// Sets the text of the text box `id` to `text` (plain text) and, if given, its
    /// geometry, which grows with the text. One `patch` with `body` and `aa:geometry`;
    /// other fields of the body stay.
    ///
    /// # Errors
    ///
    /// As [`LibraryMarkups::set_geometry`], and [`MarkupError::Invalid`] for an empty text
    /// (the shell deletes an emptied text box) and an annotation that is no text box.
    pub fn set_text(
        &self,
        id: ObjectId,
        document: &Document,
        text: &str,
        geometry: Option<ShapeGeometry>,
    ) -> Result<Written, MarkupError> {
        let (annotation, doc, class, frame, _) = self.shape(id, document)?;
        if class != Class::TextBox {
            return Err(MarkupError::Invalid("no text box".into()));
        }
        if text.trim().is_empty() {
            return Err(MarkupError::Invalid("empty text".into()));
        }
        let mut bodies = annotation.body.unwrap_or_default();
        match bodies.iter().position(|body| body.value.is_some()) {
            Some(at) => bodies[at].value = Some(text.to_owned()),
            None => bodies.push(text_body("text/plain", text)),
        }
        let mut data = Map::new();
        data.insert(
            "body".into(),
            serde_json::to_value(&bodies).map_err(|err| MarkupError::Invalid(err.to_string()))?,
        );
        if let Some(geometry) = geometry {
            if !fits(class, &geometry) {
                return Err(MarkupError::Invalid(
                    "geometry does not fit the kind".into(),
                ));
            }
            data.insert(
                "aa:geometry".into(),
                Value::Object(to_map(&geometry.to_pdf(&frame))?),
            );
        }
        self.patch(id, doc, data, None, None)
    }
}

/// `width` as the line width of a shape: above 0 and at most [`MAX_LINE_WIDTH`].
fn line_width(width: f64) -> Result<f64, MarkupError> {
    if width > 0.0 && width <= MAX_LINE_WIDTH {
        Ok(width)
    } else {
        Err(MarkupError::Invalid(format!(
            "line width {width}, expected above 0 to {MAX_LINE_WIDTH}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(rotation: u16) -> PageFrame {
        PageFrame {
            origin_x: 10.0,
            origin_y: 20.0,
            width: 600.0,
            height: 800.0,
            rotation,
        }
    }

    #[test]
    fn geometry_maps_there_and_back_for_every_rotation() {
        for rotation in [0, 90, 180, 270] {
            let frame = frame(rotation);
            for shown in [
                ShapeGeometry::Point { x: 30.5, y: 40.25 },
                ShapeGeometry::Rect {
                    left: 30.0,
                    top: 40.0,
                    right: 102.0,
                    bottom: 88.0,
                },
                ShapeGeometry::Line {
                    x1: 102.0,
                    y1: 88.0,
                    x2: 30.0,
                    y2: 40.0,
                },
            ] {
                let pdf = shown.to_pdf(&frame);
                pdf.validate().expect("valid geometry");
                assert_eq!(
                    ShapeGeometry::from_pdf(&pdf, &frame),
                    Some(shown),
                    "rotation {rotation}"
                );
            }
        }
    }

    #[test]
    fn rect_in_pdf_space_is_ordered_and_the_line_keeps_its_direction() {
        // Turned by 90 degrees, the displayed top left lies at the PDF bottom left.
        let turned = frame(90);
        let rect = ShapeGeometry::Rect {
            left: 30.0,
            top: 40.0,
            right: 102.0,
            bottom: 88.0,
        }
        .to_pdf(&turned);
        assert_eq!(rect.rect, Some([50.0, 50.0, 98.0, 122.0]));
        let line = ShapeGeometry::Line {
            x1: 0.0,
            y1: 0.0,
            x2: 10.0,
            y2: 0.0,
        }
        .to_pdf(&frame(0));
        assert_eq!(line.line, Some([10.0, 820.0, 20.0, 820.0]));
    }

    #[test]
    fn geometry_is_kept_on_the_page_and_rounded() {
        let frame = frame(270);
        let ShapeGeometry::Rect {
            left,
            top,
            right,
            bottom,
        } = ShapeGeometry::Rect {
            left: 900.0,
            top: -5.0,
            right: -20.0,
            bottom: 50.0,
        }
        .clamped(&frame)
        else {
            panic!("no rect");
        };
        // Turned by 270 degrees the displayed page is 800 wide and 600 high.
        assert_eq!((left, top, right, bottom), (0.0, 0.0, 800.0, 50.0));
        let point = ShapeGeometry::Point {
            x: 1.234_567,
            y: f32::NAN,
        }
        .to_pdf(&PageFrame {
            origin_x: 0.0,
            origin_y: 0.0,
            width: 100.0,
            height: 100.0,
            rotation: 0,
        });
        assert_eq!(point.point, Some([1.23, 100.0]));
    }

    #[test]
    fn classes_of_the_kinds() {
        assert_eq!(class_of(&StyleKind::Highlight), Some(Class::Text));
        assert_eq!(class_of(&StyleKind::Note), Some(Class::Point));
        assert_eq!(class_of(&StyleKind::Textbox), Some(Class::TextBox));
        assert_eq!(class_of(&StyleKind::Ellipse), Some(Class::Area));
        assert_eq!(class_of(&StyleKind::Arrow), Some(Class::Stroke));
        assert_eq!(class_of(&StyleKind::Ink), Some(Class::Ink));
        assert_eq!(class_of(&StyleKind::Stamp), None);
        assert!(!has_geometry(Class::Ink) && !has_geometry(Class::Text));
        assert!(!fits(
            Class::TextBox,
            &ShapeGeometry::Point { x: 0.0, y: 0.0 }
        ));
    }
}
