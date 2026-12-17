//! Taking over the annotations that already stand in a PDF (data concept, 5.4;
//! `docs/store.md`, section „Annotationen aus dem PDF“).
//!
//! [`LibraryMarkups::import_pdf`] reads the annotations of every page of the open file and
//! turns each kind with a counterpart in the app into an annotation of the app with
//! `aa:pdf.origin` `pdf`. The originals are hidden in the engine, in memory only, so they
//! do not show twice; the file is never written. Every annotation taken over gets a fixed
//! id from its document and its key in the PDF: a second reading, a second device and an
//! annotation deleted for good bring no copy.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

use annotate_anchor::{mark, page_selector};
use annotate_engine::{AnnotationSubtype, PDFIUM_VERSION, PageText, PdfAnnotation};
use annotate_model::{
    Anchor, Annotation, Creator, Geometry, Ink, InkTool, MAX_FONT_SIZE, MAX_INK_POINTS,
    MAX_INK_STROKES, MAX_LINE_WIDTH, Motivation, ObjectId, ObjectType, Op, PdfOrigin, PdfRef,
    Selector, Style, StyleKind, Target, default_context,
};
use annotate_store::{Change, StoreError, sha256_hex, time_of};
use serde_json::Map;
use uuid::Uuid;

use super::ink::{InkPoint, InkStroke, encode};
use super::shapes::{ShapeGeometry, TEXTBOX_FONT_SIZE, text_body};
use super::{
    DEFAULT_COLOR, DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError, opacity_of, to_map,
};
use crate::session::Document;

/// Line width of a shape or ink taken over from a PDF that names none, in points.
pub const PDF_LINE_WIDTH: f64 = 1.0;

/// Color of lines, shapes, ink and the text of a text box taken over from a PDF without a
/// color: black, as PDFium draws them.
pub const PDF_LINE_COLOR: &str = "#000000";

/// Most bytes of annotations ([`PdfAnnotation::weight`]) one call reads; the pages after
/// keep their annotations as part of the PDF.
const MAX_IMPORT_BYTES: usize = 64 * 1024 * 1024;

/// What [`LibraryMarkups::import_pdf`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PdfImport {
    /// Annotations taken over now.
    pub added: u32,
    /// Annotations taken over before (also in the trash or deleted for good) and
    /// annotations of the app written into the file.
    pub known: u32,
    /// Annotations that stay part of the PDF: kinds without a counterpart in the app
    /// (stamp, caret, file, link, form field, pop-up, ...), hidden ones, markups on text
    /// without text below, notes and text boxes without text.
    pub skipped: u32,
    /// Originals hidden in the engine: those added and those known. Tiles rendered before
    /// still show them.
    pub hidden: u32,
    /// The device id changed while writing: the shell excludes the new `device.json` from
    /// backups again.
    pub device_changed: bool,
}

/// One annotation of the PDF to take over: its page and its key (`aa:pdf.nm`).
pub(super) struct Item<'a> {
    pub(super) page: u32,
    pub(super) pdf: &'a PdfAnnotation,
    pub(super) key: String,
}

impl LibraryMarkups {
    /// Takes over the annotations of the PDF of `document`, the open file of `handle`.
    ///
    /// Highlights, underlines, squiggly lines and strike-outs over text, notes, text boxes,
    /// ink, lines, rectangles and ellipses are taken over, polygons and polylines as ink;
    /// `/Contents` becomes the note (the text of a text box). Every other kind and every
    /// annotation the PDF hides stays part of the PDF and is not hidden. A copy not taken
    /// over and an ambiguous file read nothing. A file that is no document yet becomes one
    /// only if something is taken over. An annotation taken over before, also one in the
    /// trash or deleted for good, is not written again (data concept, 5.4).
    ///
    /// Each annotation taken over or known is hidden in the engine; the file stays as it is.
    ///
    /// In a library open read-only (#158) nothing is written: the known ones are hidden as
    /// before, every new one stays part of the PDF and counts as skipped.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if reading the local state or writing fails. What was written
    /// up to then stays and is hidden; the next call takes over the rest.
    pub fn import_pdf(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> Result<PdfImport, MarkupError> {
        let mut result = PdfImport::default();
        let existing = match handle.status() {
            DocumentStatus::Document(doc) => Some(doc),
            DocumentStatus::Unknown => None,
            DocumentStatus::Copy { .. } | DocumentStatus::Ambiguous { .. } => return Ok(result),
        };
        let mut all = Vec::new();
        let mut weight = 0;
        for page in 0..document.page_count() {
            // A page the engine cannot read keeps its annotations as part of the PDF, as do
            // the pages after the limit.
            if let Ok(list) = document.pdf_annotations(page) {
                weight += list.iter().map(PdfAnnotation::weight).sum::<usize>();
                if weight > MAX_IMPORT_BYTES {
                    break;
                }
                all.extend(list.into_iter().map(|pdf| (page, pdf)));
            }
        }
        let items = keyed(&all, &mut result);
        if items.is_empty() {
            return Ok(result);
        }
        let sha256 = handle.facts().sha256.clone();
        let before = self.identity.id();
        let doc = if let Some(doc) = existing {
            doc
        } else if self.store.newer_format().is_some() {
            // Read-only (#158): no document, so the annotations stay part of the PDF.
            result.skipped += count(items.len());
            return Ok(result);
        } else {
            // A file without companion data becomes a document only for something new.
            let probe = ObjectId::from_uuid(Uuid::nil());
            if !items
                .iter()
                .any(|item| convert(item, probe, probe, &sha256, document).is_some())
            {
                result.skipped += count(items.len());
                return Ok(result);
            }
            self.document_for_writing(handle)?
        };
        let mut hide: Vec<(u32, u32)> = Vec::new();
        let written = self.take_over(&items, doc, handle, document, &mut result, &mut hide);
        let mut by_page: HashMap<u32, Vec<u32>> = HashMap::new();
        for (page, index) in hide {
            by_page.entry(page).or_default().push(index);
        }
        for (page, indexes) in by_page {
            // If the engine cannot hide them, they show twice until the file is opened
            // again; the markups are written either way.
            if document.hide_annotations(page, &indexes).is_ok() {
                result.hidden += count(indexes.len());
            }
        }
        result.device_changed = self.identity.id() != before;
        written?;
        Ok(result)
    }

    /// Writes each item that is not known yet; `hide` collects the originals of those
    /// written and known, as `(page, index)`.
    fn take_over(
        &self,
        items: &[Item<'_>],
        doc: ObjectId,
        handle: &DocumentHandle,
        document: &Document,
        result: &mut PdfImport,
        hide: &mut Vec<(u32, u32)>,
    ) -> Result<(), MarkupError> {
        let canonical = self.store.canonical(doc)?;
        // `aa-` names an annotation of the app; written into a file of this document, it is
        // one of its own.
        let own_file = match handle.facts().embedded {
            Some(embedded) => self.store.canonical(embedded)? == canonical,
            None => false,
        };
        let sha256 = &handle.facts().sha256;
        let read_only = self.store.newer_format().is_some();
        for item in items {
            let id = ObjectId::of_pdf_annotation(canonical, &item.key);
            // Also under the computed key, which it had while another annotation of the
            // file shared its `/NM`: embedding removed that one since (#47).
            let computed = fallback_key(item.page, item.pdf);
            let known = self.store.object(&ObjectType::Annotation, id)?.is_some()
                || !self.store.find_by_pdf_nm(doc, &item.key)?.is_empty()
                || (own_file && item.key.starts_with("aa-"))
                || (computed != item.key
                    && self
                        .store
                        .object(
                            &ObjectType::Annotation,
                            ObjectId::of_pdf_annotation(canonical, &computed),
                        )?
                        .is_some());
            if known {
                result.known += 1;
                hide.push((item.page, item.pdf.index));
                continue;
            }
            if read_only {
                result.skipped += 1;
                continue;
            }
            let Some((mut annotation, anchor)) = convert(item, id, doc, sha256, document) else {
                result.skipped += 1;
                continue;
            };
            annotation.creator.device = self.identity.id().to_urn();
            annotation.created = item
                .pdf
                .modified
                .as_deref()
                .and_then(pdf_time)
                .map_or_else(|| time_of(self.clock.now_ms()), time_of);
            // One that breaks a rule of the format (a line above 1 MiB, ink with very many
            // points) stays part of the PDF; nothing of it is written, and the rest goes on,
            // also on every later opening.
            if annotation.validate().is_err() {
                result.skipped += 1;
                continue;
            }
            let written = self.store.write(Change {
                op: Op::Put,
                t: ObjectType::Annotation,
                id,
                doc: Some(doc),
                base: None,
                data: Some(to_map(&annotation)?),
            });
            match written {
                Ok(_) => {}
                Err(StoreError::Line(_)) => {
                    result.skipped += 1;
                    continue;
                }
                Err(err) => return Err(err.into()),
            }
            if let Some(anchor) = anchor {
                // Without its anchor a markup is found by its quote on its page.
                match self.store.write(Change {
                    op: Op::Put,
                    t: ObjectType::Anchor,
                    id: anchor.object_id(),
                    doc: Some(doc),
                    base: None,
                    data: Some(to_map(&anchor)?),
                }) {
                    Ok(_) | Err(StoreError::Line(_)) => {}
                    Err(err) => return Err(err.into()),
                }
            }
            result.added += 1;
            hide.push((item.page, item.pdf.index));
        }
        Ok(())
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Whether `kind` has a counterpart in the app.
const fn takes_over(kind: AnnotationSubtype) -> bool {
    use AnnotationSubtype as S;
    matches!(
        kind,
        S::Highlight
            | S::Underline
            | S::Squiggly
            | S::StrikeOut
            | S::Text
            | S::FreeText
            | S::Ink
            | S::Line
            | S::Square
            | S::Circle
            | S::Polygon
            | S::PolyLine
    )
}

/// The annotations of `all` with a counterpart in the app and their keys; the others count
/// as skipped. The key is `/NM` if it is not empty and no other annotation of the file has
/// it, else [`fallback_key`], from the second one with the same value on in the order of
/// the pages with `-<n>` (`-2`, `-3`, ...).
pub(super) fn keyed<'a>(all: &'a [(u32, PdfAnnotation)], result: &mut PdfImport) -> Vec<Item<'a>> {
    let mut names: HashMap<&str, usize> = HashMap::new();
    for (_, pdf) in all {
        if let Some(nm) = pdf.nm.as_deref().filter(|nm| !nm.is_empty()) {
            *names.entry(nm).or_default() += 1;
        }
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut items = Vec::new();
    for (page, pdf) in all {
        if pdf.hidden || !takes_over(pdf.subtype) {
            result.skipped += 1;
            continue;
        }
        let key = match pdf.nm.as_deref() {
            Some(nm) if !nm.is_empty() && names.get(nm) == Some(&1) => nm.to_owned(),
            _ => {
                let base = fallback_key(*page, pdf);
                let n = seen.entry(base.clone()).or_default();
                *n += 1;
                if *n == 1 { base } else { format!("{base}-{n}") }
            }
        };
        items.push(Item {
            page: *page,
            pdf,
            key,
        });
    }
    items
}

/// Key of an annotation without a usable `/NM`: `pdf-` and the first 16 hex digits of the
/// SHA-256 of `<page>|<kind>|<place>|<contents>`, page from 0, kind as in `/Subtype`, place
/// as `left,bottom,right,top` in PDF points with two decimals (see [`place_of`]).
#[must_use]
pub fn fallback_key(page: u32, pdf: &PdfAnnotation) -> String {
    let place = place_of(pdf)
        .map(|[a, b, c, d]| format!("{a:.2},{b:.2},{c:.2},{d:.2}"))
        .unwrap_or_default();
    let name = format!(
        "{page}|{}|{place}|{}",
        pdf.subtype.name(),
        pdf.contents.as_deref().unwrap_or_default()
    );
    format!("pdf-{}", &sha256_hex(name.as_bytes())[..16])
}

/// Where an annotation lies, as `[left, bottom, right, top]`: the box around its areas,
/// strokes, line or vertices, else `/Rect`. PDFium rewrites `/Rect` of an ink annotation
/// without appearance when it draws one, the strokes stay.
fn place_of(pdf: &PdfAnnotation) -> Option<[f32; 4]> {
    let mut points: Vec<[f32; 2]> = pdf
        .quads
        .iter()
        .flat_map(|q| [[q[0], q[1]], [q[2], q[3]], [q[4], q[5]], [q[6], q[7]]])
        .collect();
    points.extend(pdf.strokes.iter().flatten().copied());
    if let Some([x1, y1, x2, y2]) = pdf.line {
        points.extend([[x1, y1], [x2, y2]]);
    }
    points.extend(pdf.vertices.iter().copied());
    if points.is_empty() {
        return pdf.rect;
    }
    Some(points.iter().fold(
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        |[l, b, r, t], [x, y]| [l.min(*x), b.min(*y), r.max(*x), t.max(*y)],
    ))
}

/// Color as `#RRGGBB`.
fn hex([r, g, b]: [f32; 3]) -> String {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=255 before"
    )]
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", channel(r), channel(g), channel(b))
}

/// The characters of `text` whose box has its middle in one of `quads` (PDF page space),
/// as the range from the first to the last of them, end exclusive.
fn quad_chars(text: &PageText, quads: &[[f32; 8]]) -> Option<(u32, u32)> {
    let boxes: Vec<[f32; 4]> = quads
        .iter()
        .map(|q| {
            [(q[0], q[1]), (q[2], q[3]), (q[4], q[5]), (q[6], q[7])]
                .map(|(x, y)| text.frame.to_display(x, y))
                .iter()
                .fold(
                    [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
                    |[l, t, r, b], (x, y)| [l.min(*x), t.min(*y), r.max(*x), b.max(*y)],
                )
        })
        .collect();
    let mut range: Option<(usize, usize)> = None;
    for (index, c) in text.chars.iter().enumerate() {
        let Some(bounds) = c.bounds.filter(|_| !c.generated) else {
            continue;
        };
        let (x, y) = (
            (bounds.left + bounds.right) / 2.0,
            (bounds.top + bounds.bottom) / 2.0,
        );
        if boxes
            .iter()
            .any(|[l, t, r, b]| x >= *l && x <= *r && y >= *t && y <= *b)
        {
            range = Some(range.map_or((index, index), |(first, _)| (first, index)));
        }
    }
    let (first, last) = range?;
    Some((u32::try_from(first).ok()?, u32::try_from(last + 1).ok()?))
}

/// `geometry` in PDF page space kept on the page with the frame of `text` and rounded,
/// as stored in `aa:geometry`.
fn on_page(geometry: &Geometry, text: &PageText) -> Option<Geometry> {
    Some(ShapeGeometry::from_pdf(geometry, &text.frame)?.to_pdf(&text.frame))
}

/// The annotation of the app for `item`, with `id` in `doc` and, for a markup on text, its
/// anchor in the file version `sha256`; `None` if it cannot be taken over. Creator device
/// and time are set by the caller.
fn convert(
    item: &Item<'_>,
    id: ObjectId,
    doc: ObjectId,
    sha256: &str,
    document: &Document,
) -> Option<(Annotation, Option<Anchor>)> {
    use AnnotationSubtype as S;
    let pdf = item.pdf;
    let page = item.page;
    if page >= document.page_count() {
        return None;
    }
    let text = document.page_text(page).ok()?;
    let note = pdf
        .contents
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let width = pdf
        .width
        .map(f64::from)
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(PDF_LINE_WIDTH)
        .clamp(0.01, MAX_LINE_WIDTH);
    let mut color = pdf.color.map(hex);
    let mut motivation = Motivation::Commenting;
    let mut selector = vec![Selector::Fragment(page_selector(page))];
    let mut body = note.map(|note| vec![text_body("text/markdown", note)]);
    let mut geometry = None;
    let mut ink = None;
    let mut anchor = None;
    let mut line_width = None;
    let mut font_size = None;
    let mut tool = None;
    let kind = match pdf.subtype {
        S::Highlight | S::Underline | S::Squiggly | S::StrikeOut => {
            let kind = match pdf.subtype {
                S::Highlight => StyleKind::Highlight,
                S::Underline => StyleKind::Underline,
                S::Squiggly => StyleKind::Squiggly,
                _ => StyleKind::Strikeout,
            };
            let (start, end) = quad_chars(&text, &pdf.quads)?;
            let marked = mark(&text, page, start, end, id, sha256, PDFIUM_VERSION).ok()?;
            motivation = Motivation::Highlighting;
            selector = vec![
                Selector::Fragment(marked.page_selector),
                Selector::TextQuote(marked.quote),
            ];
            anchor = Some(marked.anchor);
            kind
        }
        S::Text => {
            note?;
            let [l, b, r, t] = pdf.rect?;
            let middle = Geometry::point(f64::from((l + r) / 2.0), f64::from((b + t) / 2.0));
            geometry = Some(on_page(&middle, &text)?);
            StyleKind::Note
        }
        S::FreeText => {
            let note = note?;
            let [l, b, r, t] = pdf.rect?;
            geometry = Some(on_page(
                &Geometry::rect([l, b, r, t].map(f64::from)),
                &text,
            )?);
            body = Some(vec![text_body("text/plain", note)]);
            font_size = Some(
                pdf.font_size
                    .map(f64::from)
                    .unwrap_or(TEXTBOX_FONT_SIZE)
                    .clamp(1.0, MAX_FONT_SIZE),
            );
            // The color of a text box is the color of its text.
            color = pdf.font_color.map(hex).or(color);
            StyleKind::Textbox
        }
        S::Square | S::Circle => {
            let [l, b, r, t] = pdf.rect?;
            // `/Rect` holds the whole line; the geometry is its middle.
            #[allow(clippy::cast_possible_truncation, reason = "at most 100 points")]
            let inset = ((width / 2.0) as f32)
                .min((r - l) / 2.0)
                .min((t - b) / 2.0)
                .max(0.0);
            let rect = [l + inset, b + inset, r - inset, t - inset].map(f64::from);
            geometry = Some(on_page(&Geometry::rect(rect), &text)?);
            line_width = Some(width);
            if pdf.subtype == S::Square {
                StyleKind::Rect
            } else {
                StyleKind::Ellipse
            }
        }
        S::Line => {
            geometry = Some(on_page(&Geometry::line(pdf.line?.map(f64::from)), &text)?);
            line_width = Some(width);
            StyleKind::Line
        }
        S::Ink | S::Polygon | S::PolyLine => {
            let strokes: Vec<Vec<[f32; 2]>> = if pdf.subtype == S::Ink {
                pdf.strokes.clone()
            } else {
                let mut points = pdf.vertices.clone();
                if pdf.subtype == S::Polygon
                    && let Some(first) = points.first().copied()
                {
                    points.push(first);
                }
                vec![points]
            };
            #[allow(clippy::cast_possible_truncation, reason = "at most 100 points")]
            let tip = width as f32;
            let strokes: Vec<InkStroke> = strokes
                .iter()
                .filter(|points| !points.is_empty())
                .take(MAX_INK_STROKES)
                .map(|points| InkStroke {
                    points: points
                        .iter()
                        .take(MAX_INK_POINTS)
                        .map(|[x, y]| {
                            let (x, y) = text.frame.to_display(*x, *y);
                            InkPoint {
                                x,
                                y,
                                pressure: 1.0,
                                time_ms: 0.0,
                                azimuth: 0.0,
                                altitude: FRAC_PI_2,
                            }
                        })
                        .collect(),
                    width: tip,
                    height: tip,
                })
                .collect();
            if strokes.is_empty() {
                return None;
            }
            ink = Some(Ink {
                strokes: strokes
                    .iter()
                    .map(|stroke| encode(stroke, &text.frame, false))
                    .collect(),
                extra: Map::new(),
            });
            tool = Some(InkTool::Pen);
            StyleKind::Ink
        }
        _ => return None,
    };
    let opacity = pdf
        .opacity
        .map(|o| f64::from(o).clamp(0.0, 1.0))
        .unwrap_or_else(|| opacity_of(&kind));
    // Without a color as PDFium draws them: markups on text and notes in the color of a
    // markup, lines, shapes, ink and text in black.
    let color = color.unwrap_or_else(|| {
        if matches!(
            kind,
            StyleKind::Highlight
                | StyleKind::Underline
                | StyleKind::Squiggly
                | StyleKind::Strikeout
                | StyleKind::Note
        ) {
            DEFAULT_COLOR.to_owned()
        } else {
            PDF_LINE_COLOR.to_owned()
        }
    });
    let annotation = Annotation {
        context: default_context(),
        id,
        kind: "Annotation".into(),
        motivation,
        created: String::new(),
        modified: None,
        creator: Creator {
            kind: Some("Person".into()),
            name: pdf.author.clone().filter(|name| !name.is_empty()),
            device: ObjectId::from_uuid(Uuid::nil()),
            extra: Map::new(),
        },
        body,
        tags: None,
        target: Target {
            source: doc,
            selector: Some(selector),
            extra: Map::new(),
        },
        style: Style {
            kind,
            color: Some(color),
            opacity: Some(opacity),
            width: line_width,
            font_size,
            tool,
            extra: Map::new(),
        },
        geometry,
        ink,
        pdf: Some(PdfRef {
            nm: item.key.clone(),
            origin: PdfOrigin::Pdf,
            extra: Map::new(),
        }),
        generator: None,
        extra: Map::new(),
    };
    Some((annotation, anchor))
}

/// Milliseconds since 1970 of a PDF date `D:YYYYMMDDHHmmSSOHH'mm'` (everything after the
/// year may be missing, `O` is `Z`, `+` or `-`); `None` if it is none or before 1970.
#[must_use]
pub fn pdf_time(text: &str) -> Option<u64> {
    let text = text.trim();
    let text = text.strip_prefix("D:").unwrap_or(text);
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    let rest = &text[digits.len()..];
    let part = |from: usize, default: i64| -> Option<i64> {
        match digits.get(from..from + 2) {
            Some(value) => value.parse().ok(),
            None if digits.len() <= from => Some(default),
            None => None,
        }
    };
    let year: i64 = digits.get(..4)?.parse().ok()?;
    let (month, day) = (part(4, 1)?, part(6, 1)?);
    let (hour, minute, second) = (part(8, 0)?, part(10, 0)?, part(12, 0)?);
    if digits.len() > 14
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let offset = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let numbers: Vec<i64> = rest[1..]
                .split('\'')
                .filter(|part| !part.is_empty())
                .take(2)
                .map(|part| part.trim().parse::<i64>())
                .collect::<Result<_, _>>()
                .ok()?;
            let minutes =
                numbers.first().copied().unwrap_or(0) * 60 + numbers.get(1).copied().unwrap_or(0);
            if sign == '+' { minutes } else { -minutes }
        }
        _ => 0,
    };
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset * 60;
    u64::try_from(seconds).ok()?.checked_mul(1000)
}

/// Days since 1970-01-01 of a date in the proleptic Gregorian calendar.
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_dates_in_utc() {
        assert_eq!(
            pdf_time("D:20240102030405+01'00'").map(time_of),
            Some("2024-01-02T02:04:05Z".into())
        );
        assert_eq!(
            pdf_time("D:20240102030405-05'30").map(time_of),
            Some("2024-01-02T08:34:05Z".into())
        );
        assert_eq!(
            pdf_time("D:2024").map(time_of),
            Some("2024-01-01T00:00:00Z".into())
        );
        assert_eq!(
            pdf_time("20000229235959Z").map(time_of),
            Some("2000-02-29T23:59:59Z".into())
        );
        assert_eq!(pdf_time("D:19691231"), None);
        assert_eq!(pdf_time("D:20241301"), None);
        assert_eq!(pdf_time("gestern"), None);
        assert_eq!(pdf_time("D:2024010"), None);
    }

    #[test]
    fn fallback_key_follows_kind_place_and_text() {
        let note = PdfAnnotation {
            subtype: AnnotationSubtype::Text,
            rect: Some([10.0, 20.0, 30.0, 40.0]),
            contents: Some("Hallo".into()),
            ..PdfAnnotation::default()
        };
        let key = fallback_key(0, &note);
        assert!(key.starts_with("pdf-") && key.len() == 20, "{key}");
        assert_eq!(key, fallback_key(0, &note.clone()));
        assert_ne!(key, fallback_key(1, &note));
        let moved = PdfAnnotation {
            rect: Some([10.0, 20.0, 30.0, 40.01]),
            ..note.clone()
        };
        assert_ne!(key, fallback_key(0, &moved));
        // Ink is placed by its strokes: a new /Rect changes nothing.
        let ink = PdfAnnotation {
            subtype: AnnotationSubtype::Ink,
            rect: Some([0.0, 0.0, 1.0, 1.0]),
            strokes: vec![vec![[1.0, 2.0], [3.0, 4.0]]],
            ..PdfAnnotation::default()
        };
        let redrawn = PdfAnnotation {
            rect: Some([0.5, 1.5, 3.5, 4.5]),
            ..ink.clone()
        };
        assert_eq!(fallback_key(0, &ink), fallback_key(0, &redrawn));
    }

    #[test]
    fn colors_as_hex() {
        assert_eq!(hex([1.0, 0.0, 0.5]), "#FF0080");
        assert_eq!(hex([2.0, -1.0, f32::NAN]), "#FF0000");
    }
}
