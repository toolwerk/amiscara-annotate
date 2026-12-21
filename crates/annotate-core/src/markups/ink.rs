//! Ink: strokes drawn with a pen, a marker or a fountain pen on a page (data concept, 5.1
//! and 5.3; `docs/app.md`, section „Freihand“).
//!
//! The strokes stand in `aa:ink` in 1/100 PDF point of the unrotated page, origin bottom
//! left; the app sees them as [`InkStroke`] in points of the displayed page, origin top
//! left, like the geometry of a shape. Every stroke the user draws becomes an annotation
//! of its own, written when the pencil is lifted. A pen stores place, pressure (the share of
//! the width) and time per point and one width per stroke; a fountain pen and a marker
//! store the tilt of the pencil in addition ([`stores_tilt`]).

use std::f32::consts::{FRAC_PI_2, TAU};

use annotate_anchor::page_selector;
use annotate_engine::PageFrame;
use annotate_model::{
    Annotation, Creator, Ink, InkSample, InkStroke as StoredStroke, InkTool, MAX_INK_ALTITUDE,
    MAX_INK_AZIMUTH, MAX_INK_POINTS, MAX_INK_PRESSURE, MAX_INK_STROKES, MAX_INK_TIME,
    MAX_LINE_WIDTH, Motivation, ObjectId, ObjectType, Op, PdfOrigin, PdfRef, Selector, Style,
    StyleKind, Target, default_context,
};
use annotate_store::{Change, time_of};
use serde_json::{Map, Value};

use super::shapes::{annotation_page, display_size};
use super::{
    Created, DEFAULT_COLOR, DocumentHandle, LibraryMarkups, Markup, MarkupError, OtherNote,
    UndoStep, Written, from_pdf, is_own, new_id, note_of, pdf_nm, to_map,
};
use crate::session::Document;

/// Opacity of a marker; pen and fountain pen are drawn opaque.
pub const MARKER_OPACITY: f64 = 0.4;

/// One point of a stroke in points of the displayed page (origin top left, y growing
/// downwards).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkPoint {
    pub x: f32,
    pub y: f32,
    /// Share of the width of the stroke at this point, from 0 to 1 (data concept, 5.3); 1
    /// for mouse and trackpad.
    pub pressure: f32,
    /// Milliseconds since the start of the first stroke of the annotation.
    pub time_ms: f64,
    /// Direction of the pencil in the plane of the displayed page, from 0 to 2π, measured
    /// from the x axis towards the y axis (clockwise on screen); 0 without a tilt.
    pub azimuth: f32,
    /// Angle of the pencil to the page, from 0 (flat) to π/2 (upright, also without a
    /// tilt).
    pub altitude: f32,
}

/// One stroke in points of the displayed page: its points and its largest visible width.
#[derive(Debug, Clone, PartialEq)]
pub struct InkStroke {
    pub points: Vec<InkPoint>,
    /// Largest visible width of the line in the stroke, in points (data concept, 5.3).
    pub width: f32,
    /// Largest height of the tip in the stroke, in points and measured like the width; equal
    /// to the width for a round tip.
    pub height: f32,
}

/// Whether strokes of `tool` store the tilt of the pencil: the fountain pen, whose width
/// follows the tilt, and the marker, whose flat tip turns with it. The image comparison in
/// `InkCodecTests` of the app decides this (`docs/datenkonzept.md`, 5.3).
#[must_use]
pub fn stores_tilt(tool: &InkTool) -> bool {
    matches!(tool, InkTool::Fountain | InkTool::Marker)
}

/// Opacity of a stroke of `tool`.
#[must_use]
pub fn ink_opacity(tool: Option<&InkTool>) -> f64 {
    if tool == Some(&InkTool::Marker) {
        MARKER_OPACITY
    } else {
        1.0
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "points of a page and angles, far inside the range of f32"
)]
const fn narrow(value: f64) -> f32 {
    value as f32
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "rounded and clamped before, far inside the range of i64"
)]
fn whole(value: f64) -> i64 {
    if value.is_nan() {
        0
    } else {
        value.round() as i64
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "values of a stroke, far below 2^24 or within the precision of a page"
)]
const fn float(value: i64) -> f64 {
    value as f64
}

/// The angle of the direction `(x, y)` from 0 to 2π.
fn angle(x: f32, y: f32) -> f32 {
    let angle = y.atan2(x);
    if angle < 0.0 { angle + TAU } else { angle }
}

/// The direction `(x, y)` of the displayed page in PDF page space: the linear part of
/// [`PageFrame::to_pdf`].
fn direction_to_pdf(frame: &PageFrame, x: f32, y: f32) -> (f32, f32) {
    let (ox, oy) = frame.to_pdf(0.0, 0.0);
    let (px, py) = frame.to_pdf(x, y);
    (px - ox, py - oy)
}

/// The direction `(x, y)` of PDF page space on the displayed page.
fn direction_to_display(frame: &PageFrame, x: f32, y: f32) -> (f32, f32) {
    let (ox, oy) = frame.to_display(0.0, 0.0);
    let (px, py) = frame.to_display(x, y);
    (px - ox, py - oy)
}

/// Width or height of a stroke in PDF points: rounded to 1/100, above 0 and at most
/// [`MAX_LINE_WIDTH`].
fn tip(size: f32) -> f64 {
    let size = if size.is_nan() { 0.0 } else { f64::from(size) };
    ((size * 100.0).round() / 100.0).clamp(0.01, MAX_LINE_WIDTH)
}

/// `stroke` as stored on a page with `frame`: kept on the page, in 1/100 PDF point, with
/// the tilt if `tilt`.
pub(super) fn encode(stroke: &InkStroke, frame: &PageFrame, tilt: bool) -> StoredStroke {
    let (width, height) = display_size(frame).unwrap_or((f32::MAX, f32::MAX));
    let keep = |value: f32, max: f32| {
        if value.is_nan() {
            0.0
        } else {
            value.clamp(0.0, max)
        }
    };
    let mut last_time = 0;
    let samples: Vec<InkSample> = stroke
        .points
        .iter()
        .map(|point| {
            let (x, y) = frame.to_pdf(keep(point.x, width), keep(point.y, height));
            let time = whole(point.time_ms.clamp(0.0, float(MAX_INK_TIME))).max(last_time);
            last_time = time;
            let tilt = tilt.then(|| {
                let (dx, dy) = direction_to_pdf(frame, point.azimuth.cos(), point.azimuth.sin());
                let azimuth = whole(f64::from(angle(dx, dy)) * 1000.0).clamp(0, MAX_INK_AZIMUTH);
                let altitude = whole(f64::from(keep(point.altitude, FRAC_PI_2)) * 1000.0)
                    .clamp(0, MAX_INK_ALTITUDE);
                (azimuth, altitude)
            });
            InkSample {
                x: whole(f64::from(x) * 100.0),
                y: whole(f64::from(y) * 100.0),
                pressure: whole(f64::from(keep(point.pressure, 1.0)) * 1000.0)
                    .clamp(0, MAX_INK_PRESSURE),
                time,
                tilt,
            }
        })
        .collect();
    StoredStroke::encode(&samples, tip(stroke.width), tip(stroke.height))
}

/// The stroke `stored` on the displayed page with `frame`; `None` if it breaks a rule of
/// the format.
fn decode(stored: &StoredStroke, frame: &PageFrame) -> Option<InkStroke> {
    let points = stored
        .decode()
        .ok()?
        .into_iter()
        .map(|sample| {
            let (x, y) = frame.to_display(
                narrow(float(sample.x) / 100.0),
                narrow(float(sample.y) / 100.0),
            );
            let (azimuth, altitude) = sample.tilt.map_or((0.0, FRAC_PI_2), |(a, h)| {
                let a = narrow(float(a) / 1000.0);
                let (dx, dy) = direction_to_display(frame, a.cos(), a.sin());
                (angle(dx, dy), narrow(float(h) / 1000.0))
            });
            InkPoint {
                x,
                y,
                pressure: narrow(float(sample.pressure) / float(MAX_INK_PRESSURE)),
                time_ms: float(sample.time),
                azimuth,
                altitude,
            }
        })
        .collect();
    let width = narrow(stored.width);
    Some(InkStroke {
        points,
        width,
        height: stored.height.map_or(width, narrow),
    })
}

/// The strokes of `ink` on the displayed page with `frame`; `None` if one breaks a rule.
fn decode_all(ink: &Ink, frame: &PageFrame) -> Option<Vec<InkStroke>> {
    ink.strokes
        .iter()
        .map(|stroke| decode(stroke, frame))
        .collect()
}

/// The upper edge of `strokes`, to order markups on a page.
pub(super) fn ink_top(strokes: &[InkStroke]) -> f32 {
    strokes
        .iter()
        .flat_map(|stroke| stroke.points.iter().map(|point| point.y))
        .fold(f32::INFINITY, f32::min)
}

/// How far `low..=high` (the stroke) may move within `start..=end` (the page), as the
/// lowest and highest shift; a stroke already beyond the page may at least not move
/// further out.
const fn room(low: i64, high: i64, start: i64, end: i64) -> (i64, i64) {
    let down = start - low;
    let up = end - high;
    (if down < 0 { down } else { 0 }, if up > 0 { up } else { 0 })
}

impl LibraryMarkups {
    /// The ink annotation `annotation` on its page of `document`; `None` for any other
    /// annotation and one on a page the file does not have.
    pub(super) fn place_ink(
        state: &annotate_model::ObjectState,
        annotation: &Annotation,
        document: &Document,
        device: ObjectId,
    ) -> Option<Markup> {
        if annotation.motivation != Motivation::Commenting
            || annotation.style.kind != StyleKind::Ink
        {
            return None;
        }
        let page = annotation_page(annotation)?;
        if page >= document.page_count() {
            return None;
        }
        let frame = document.page_text(page).ok()?.frame;
        let strokes = decode_all(annotation.ink.as_ref()?, &frame)?;
        let style = &annotation.style;
        Some(Markup {
            id: annotation.id,
            kind: StyleKind::Ink,
            color: style
                .color
                .clone()
                .unwrap_or_else(|| DEFAULT_COLOR.to_owned()),
            opacity: style
                .opacity
                .unwrap_or_else(|| ink_opacity(style.tool.as_ref())),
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
            geometry: None,
            line_width: None,
            font_size: None,
            ink: Some(strokes),
            tool: Some(style.tool.clone().unwrap_or(InkTool::Pen)),
            tags: annotation.tags.clone().unwrap_or_default(),
        })
    }

    /// Creates an ink annotation with `strokes` (points of the displayed page `page` of
    /// `document`, the open file of `handle`) drawn with `tool` in `color` (`#RRGGBB`). The
    /// points are kept on the page. A file that is no document yet becomes one. Writes one
    /// `put`, without an anchor.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] without strokes, with more than 1000 strokes, for an empty
    /// stroke, one with more than 10,000 points and a page the file does not have;
    /// [`MarkupError::NotMarkable`] for a copy not taken over and an ambiguous file;
    /// [`MarkupError::Engine`] if the page cannot be read; [`MarkupError::Store`] if
    /// writing fails.
    pub fn create_ink(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        page: u32,
        tool: InkTool,
        color: &str,
        strokes: &[InkStroke],
    ) -> Result<Created, MarkupError> {
        if strokes.is_empty() || strokes.len() > MAX_INK_STROKES {
            return Err(MarkupError::Invalid(format!(
                "{} strokes, expected 1 to {MAX_INK_STROKES}",
                strokes.len()
            )));
        }
        if let Some(stroke) = strokes
            .iter()
            .find(|stroke| stroke.points.is_empty() || stroke.points.len() > MAX_INK_POINTS)
        {
            return Err(MarkupError::Invalid(format!(
                "stroke with {} points, expected 1 to {MAX_INK_POINTS}",
                stroke.points.len()
            )));
        }
        if page >= document.page_count() {
            return Err(MarkupError::Invalid(format!("no page {page}")));
        }
        let frame = document.page_text(page)?.frame;
        let tilt = stores_tilt(&tool);
        let ink = Ink {
            strokes: strokes
                .iter()
                .map(|stroke| encode(stroke, &frame, tilt))
                .collect(),
            extra: Map::new(),
        };
        let shown = decode_all(&ink, &frame)
            .ok_or_else(|| MarkupError::Invalid("strokes out of range".into()))?;
        let id = new_id();
        let before = self.identity.id();
        let doc = self.document_for_writing(handle)?;
        let opacity = ink_opacity(Some(&tool));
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
            body: None,
            tags: None,
            target: Target {
                source: doc,
                selector: Some(vec![Selector::Fragment(page_selector(page))]),
                extra: Map::new(),
            },
            style: Style {
                kind: StyleKind::Ink,
                color: Some(color.to_owned()),
                opacity: Some(opacity),
                width: None,
                font_size: None,
                tool: Some(tool.clone()),
                extra: Map::new(),
            },
            geometry: None,
            ink: Some(ink),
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
        let markup = Markup {
            id,
            kind: StyleKind::Ink,
            color: color.to_owned(),
            opacity,
            page,
            quads: Vec::new(),
            chars: [0, 0],
            quote: String::new(),
            note: None,
            other_notes: Vec::new(),
            time: annotation.created,
            author,
            own: true,
            from_pdf: false,
            geometry: None,
            line_width: None,
            font_size: None,
            ink: Some(shown),
            tool: Some(tool),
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

    /// The live ink annotation `id` with its document, strokes and fields.
    fn ink(
        &self,
        id: ObjectId,
    ) -> Result<(Annotation, ObjectId, Ink, Map<String, Value>), MarkupError> {
        let (annotation, doc, fields) = self.annotation(id)?;
        if annotation.style.kind != StyleKind::Ink {
            return Err(MarkupError::Invalid("no ink".into()));
        }
        let ink = annotation
            .ink
            .clone()
            .ok_or_else(|| MarkupError::Invalid("ink without strokes".into()))?;
        Ok((annotation, doc, ink, fields))
    }

    /// Moves the ink annotation `id` by `dx`, `dy` (points of its displayed page in
    /// `document`), shortened so the strokes stay on the page. Writes one `patch` with only
    /// `aa:ink`; pressure, time and tilt stay, as do fields of a newer version.
    ///
    /// # Errors
    ///
    /// [`MarkupError::UnknownMarkup`] if there is no such annotation outside the trash,
    /// [`MarkupError::Invalid`] if it is no ink or its page is not in the file,
    /// [`MarkupError::Store`] if writing fails.
    pub fn move_ink(
        &self,
        id: ObjectId,
        document: &Document,
        dx: f32,
        dy: f32,
    ) -> Result<Written, MarkupError> {
        let (annotation, doc, mut ink, fields) = self.ink(id)?;
        let page = annotation_page(&annotation)
            .filter(|page| *page < document.page_count())
            .ok_or_else(|| MarkupError::Invalid("page not in the file".into()))?;
        let frame = document.page_text(page)?.frame;
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        let (px, py) = direction_to_pdf(&frame, finite(dx), finite(dy));
        let mut low = (i64::MAX, i64::MAX);
        let mut high = (i64::MIN, i64::MIN);
        for stroke in &ink.strokes {
            let samples = stroke
                .decode()
                .map_err(|err| MarkupError::Invalid(err.to_string()))?;
            for sample in samples {
                low = (low.0.min(sample.x), low.1.min(sample.y));
                high = (high.0.max(sample.x), high.1.max(sample.y));
            }
        }
        let edge = |value: f32| whole(f64::from(value) * 100.0);
        let (min_x, max_x) = room(
            low.0,
            high.0,
            edge(frame.origin_x),
            edge(frame.origin_x + frame.width),
        );
        let (min_y, max_y) = room(
            low.1,
            high.1,
            edge(frame.origin_y),
            edge(frame.origin_y + frame.height),
        );
        let shift_x = whole(f64::from(px) * 100.0).clamp(min_x, max_x);
        let shift_y = whole(f64::from(py) * 100.0).clamp(min_y, max_y);
        // Only the first point of a stroke stands as it is; the others are differences.
        for stroke in &mut ink.strokes {
            if let [x, y, ..] = stroke.points.as_mut_slice() {
                *x += shift_x;
                *y += shift_y;
            }
        }
        ink.validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        let mut data = Map::new();
        data.insert("aa:ink".into(), Value::Object(to_map(&ink)?));
        self.patch(id, doc, data, None, Some(&fields))
    }

    /// Draws the ink annotation `id` with `tool`: one `patch` of `aa:style` with the tool
    /// and its opacity; kind, color and fields of a newer version stay.
    ///
    /// # Errors
    ///
    /// As [`LibraryMarkups::move_ink`].
    pub fn set_ink_tool(&self, id: ObjectId, tool: InkTool) -> Result<Written, MarkupError> {
        let (annotation, doc, _, fields) = self.ink(id)?;
        let style = Style {
            opacity: Some(ink_opacity(Some(&tool))),
            tool: Some(tool),
            ..annotation.style
        };
        let mut data = Map::new();
        data.insert("aa:style".into(), Value::Object(to_map(&style)?));
        self.patch(id, doc, data, None, Some(&fields))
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

    fn point(x: f32, y: f32, azimuth: f32) -> InkPoint {
        InkPoint {
            x,
            y,
            pressure: 0.5,
            time_ms: 8.0,
            azimuth,
            altitude: 1.0,
        }
    }

    fn close(a: f32, b: f32, by: f32) -> bool {
        (a - b).abs() <= by
    }

    #[test]
    fn strokes_map_there_and_back_for_every_rotation() {
        for rotation in [0, 90, 180, 270] {
            let frame = frame(rotation);
            let drawn = InkStroke {
                points: vec![
                    point(30.25, 40.5, 0.3),
                    point(31.0, 42.75, 2.0),
                    point(35.5, 41.0, 5.9),
                ],
                width: 3.0,
                height: 3.0,
            };
            let stored = encode(&drawn, &frame, true);
            stored.validate().expect("valid");
            let shown = decode(&stored, &frame).expect("decode");
            assert_eq!(shown.points.len(), 3);
            for (a, b) in drawn.points.iter().zip(&shown.points) {
                assert!(
                    close(a.x, b.x, 0.005) && close(a.y, b.y, 0.005),
                    "{rotation}"
                );
                assert!(close(a.pressure, b.pressure, 0.0005));
                assert!(
                    close(a.azimuth, b.azimuth, 0.001),
                    "{rotation}: {a:?} {b:?}"
                );
                assert!(close(a.altitude, b.altitude, 0.001));
            }
        }
    }

    #[test]
    fn the_azimuth_turns_with_the_page_into_pdf_space() {
        // Pointing to the right on screen is the x axis of an upright page, the y axis
        // (upwards) of a page turned by 90 degrees.
        let right = InkStroke {
            points: vec![point(50.0, 50.0, 0.0)],
            width: 2.0,
            height: 2.0,
        };
        let azimuth = |rotation| {
            encode(&right, &frame(rotation), true)
                .decode()
                .expect("decode")[0]
                .tilt
                .expect("tilt")
                .0
        };
        assert_eq!(azimuth(0), 0);
        assert_eq!(azimuth(90), 1571);
        assert_eq!(azimuth(180), 3142);
        assert_eq!(azimuth(270), 4712);
        // Pointing down on screen is the negative y axis of an upright page.
        let down = InkStroke {
            points: vec![point(50.0, 50.0, FRAC_PI_2)],
            width: 2.0,
            height: 2.0,
        };
        let stored = encode(&down, &frame(0), true).decode().expect("decode");
        assert_eq!(stored[0].tilt.map(|tilt| tilt.0), Some(4712));
    }

    #[test]
    fn points_are_kept_on_the_page_and_values_in_range() {
        let frame = PageFrame {
            origin_x: 0.0,
            origin_y: 0.0,
            width: 100.0,
            height: 200.0,
            rotation: 0,
        };
        let wild = InkStroke {
            points: vec![
                InkPoint {
                    x: -5.0,
                    y: 250.0,
                    pressure: 1.7,
                    time_ms: -3.0,
                    azimuth: f32::NAN,
                    altitude: 4.0,
                },
                InkPoint {
                    x: f32::NAN,
                    y: 10.0,
                    pressure: -1.0,
                    time_ms: f64::NAN,
                    azimuth: 0.0,
                    altitude: -1.0,
                },
            ],
            width: 0.0,
            height: 500.0,
        };
        let stored = encode(&wild, &frame, true);
        stored.validate().expect("valid");
        let samples = stored.decode().expect("decode");
        assert_eq!((samples[0].x, samples[0].y), (0, 0));
        assert_eq!((samples[1].x, samples[1].y), (0, 19_000));
        assert_eq!((samples[0].pressure, samples[1].pressure), (1000, 0));
        assert_eq!((samples[0].time, samples[1].time), (0, 0));
        let late = InkStroke {
            points: vec![InkPoint {
                time_ms: 1e300,
                ..wild.points[0]
            }],
            width: 1.0,
            height: 1.0,
        };
        let stored_late = encode(&late, &frame, false);
        stored_late.validate().expect("valid");
        assert_eq!(stored_late.decode().expect("decode")[0].time, MAX_INK_TIME);
        assert_eq!(samples[0].tilt.map(|tilt| tilt.1), Some(MAX_INK_ALTITUDE));
        assert_eq!(samples[1].tilt.map(|tilt| tilt.1), Some(0));
        assert_eq!((stored.width, stored.height), (0.01, Some(MAX_LINE_WIDTH)));
        // Without a tilt nothing is stored, and the app gets an upright pencil.
        let plain = encode(&wild, &frame, false);
        assert_eq!(plain.tilt, None);
        let shown = decode(&plain, &frame).expect("decode");
        assert_eq!(
            (shown.points[0].azimuth, shown.points[0].altitude),
            (0.0, FRAC_PI_2)
        );
    }

    #[test]
    fn room_to_move_keeps_the_stroke_on_the_page() {
        assert_eq!(room(100, 200, 0, 1000), (-100, 800));
        // Already beyond the page: no further out, but back in.
        assert_eq!(room(-50, 200, 0, 1000), (0, 800));
        assert_eq!(room(100, 1200, 0, 1000), (-100, 0));
    }

    #[test]
    fn tools_with_tilt_and_their_opacity() {
        assert!(!stores_tilt(&InkTool::Pen));
        assert!(stores_tilt(&InkTool::Fountain));
        assert!(!stores_tilt(&InkTool::Other("chalk".into())));
        assert!((ink_opacity(Some(&InkTool::Marker)) - MARKER_OPACITY).abs() < f64::EPSILON);
        assert!((ink_opacity(None) - 1.0).abs() < f64::EPSILON);
    }
}
