//! Embedding into a copy (#46, `docs/einbetten.md`): the markups of a document as PDF
//! annotations with an appearance of their own, appended to a copy of the file as an
//! incremental update (`annotate-pdfwrite`), so other programs show them.
//!
//! The original stays as it is, and nothing is written into the companion data: writing
//! into the original, the replacement of annotations taken over from the PDF and the
//! change `document.version` follow with #47.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use annotate_anchor::{Resolution, resolve};
use annotate_engine::PDFIUM_VERSION;
use annotate_model::{Anchor, Annotation, InkTool, Motivation, StyleKind};
use annotate_pdfwrite::{
    EmbedAnnotation, EmbedPoint, EmbedShape, EmbedStroke, InkPen, TextMarkup, append_annotations,
};
use annotate_store::sha256_hex;
use serde_json::Value;

use super::export::generator_name;
use super::ink::ink_opacity;
use super::reanchor::Placed;
use super::shapes::annotation_page;
use super::{
    DEFAULT_COLOR, DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError, from_pdf,
    opacity_of, pdf_nm, selector_page,
};
use crate::session::Document;

/// `/Subj` of an annotation from an accepted suggestion (data concept 5.1, „Herkunft“).
const GENERATED_SUBJECT: &str = "KI-erzeugt";

/// What [`LibraryMarkups::embed_copy`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Embedded {
    /// Annotations written into the copy.
    pub written: usize,
    /// Live annotations of the document left out: taken over from the PDF, orphaned, on a
    /// page the file does not have, and kinds without an image yet (bookmark, link, stamp,
    /// polygon, cloud and kinds of a newer version).
    pub skipped: usize,
}

/// `#RRGGBB` as red, green and blue from 0 to 1; `None` for any other text.
fn rgb(color: &str) -> Option<[f64; 3]> {
    let hex = color.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let channel = |at: usize| {
        hex.get(at..at + 2)
            .and_then(|digits| u8::from_str_radix(digits, 16).ok())
            .map(|value| f64::from(value) / 255.0)
    };
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// Whether `a` and `b` name the same file: equal paths, or the same file after resolving
/// links where both exist.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

fn io(path: &Path, err: &std::io::Error) -> MarkupError {
    MarkupError::Io(format!("{}: {err}", path.display()))
}

/// Writes `bytes` to `target` through a file of its own next to it, so a failure leaves no
/// half copy at `target`. The file is created anew (no link or file of that name is
/// followed) and gets the permissions of `source`, so a private original gives a private
/// copy.
fn write_through_temp(source: &Path, target: &Path, bytes: &[u8]) -> Result<(), MarkupError> {
    let name = target
        .file_name()
        .ok_or_else(|| MarkupError::Invalid(format!("{} names no file", target.display())))?;
    let temp = target.with_file_name(format!(
        ".{}.{}.embedding",
        name.to_string_lossy(),
        std::process::id()
    ));
    // Left behind by an earlier run that broke off, or put there: removed, never followed.
    let _ = fs::remove_file(&temp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| {
            // Private before the first byte is in it, if the original is.
            fs::metadata(source)
                .and_then(|meta| file.set_permissions(meta.permissions()))
                .map_err(|err| {
                    std::io::Error::new(err.kind(), format!("{}: {err}", source.display()))
                })?;
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, target));
    if let Err(err) = written {
        let _ = fs::remove_file(&temp);
        return Err(io(target, &err));
    }
    Ok(())
}

impl LibraryMarkups {
    /// Writes a copy of `source`, the file of `handle` open as `document`, to `target` with
    /// the markups of its document as PDF annotations with their own appearance, appended
    /// as an incremental update. `source` stays as it is; nothing is written into the
    /// companion data and the error log.
    ///
    /// Every markup [`Self::markups`] shows is written, in PDF page space; left out are
    /// annotations taken over from the PDF (their original stands in the file), bookmarks,
    /// links, stamps, polygons, clouds and kinds of a newer version. Each gets `/NM` = `aa-`
    /// and the 32 hex digits of its id, also where `aa:pdf.nm` holds the short form of
    /// versions before #167 (`docs/einbetten.md`). With nothing to write, or for a file
    /// that is no document yet, no file is written.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] if `target` is `source`, [`MarkupError::FileChanged`] if
    /// `source` is no longer the version of `handle`, [`MarkupError::Io`] if a file cannot
    /// be read or written, [`MarkupError::Embed`] if the PDF cannot take the annotations
    /// (encrypted, unreadable), [`MarkupError::Store`] if the local state fails.
    pub fn embed_copy(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        source: &Path,
        target: &Path,
    ) -> Result<Embedded, MarkupError> {
        if same_file(source, target) {
            return Err(MarkupError::Invalid(
                "the copy cannot replace the original".into(),
            ));
        }
        let bytes = fs::read(source).map_err(|err| io(source, &err))?;
        if sha256_hex(&bytes) != handle.facts().sha256 {
            return Err(MarkupError::FileChanged);
        }
        let (items, skipped) = self.embeddable(handle, document)?;
        if items.is_empty() {
            return Ok(Embedded {
                written: 0,
                skipped,
            });
        }
        let copy = append_annotations(&bytes, &items)
            .map_err(|err| MarkupError::Embed(err.to_string()))?;
        write_through_temp(source, target, &copy)?;
        Ok(Embedded {
            written: items.len(),
            skipped,
        })
    }

    /// The annotations of the document of `handle` to embed, in the order of the store,
    /// and how many live ones are left out.
    fn embeddable(
        &self,
        handle: &DocumentHandle,
        document: &Document,
    ) -> Result<(Vec<EmbedAnnotation>, usize), MarkupError> {
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok((Vec::new(), 0));
        };
        let sha256 = &handle.facts().sha256;
        let anchors: Vec<Anchor> = self
            .store
            .anchors(doc)?
            .into_iter()
            .filter_map(|state| {
                let fields = state.fields()?;
                serde_json::from_value::<Anchor>(Value::Object(fields)).ok()
            })
            .filter(|anchor| anchor.sha256 == *sha256)
            .collect();
        let computed = self.reanchored_in(sha256);
        let mut items = Vec::new();
        let mut skipped = 0;
        for state in self.store.annotations(doc)? {
            let Some(annotation) = state.annotation() else {
                continue;
            };
            let anchor = match computed.get(&annotation.id) {
                Some(Placed::Anchor { anchor, .. }) => Some(anchor),
                Some(Placed::Orphan { .. }) => {
                    skipped += 1;
                    continue;
                }
                None => anchors
                    .iter()
                    .find(|anchor| anchor.annotation == annotation.id),
            };
            match embed_one(&annotation, anchor, document) {
                Some(item) => items.push(item),
                None => skipped += 1,
            }
        }
        Ok((items, skipped))
    }
}

/// `annotation` as an annotation to embed; `None` if it is left out.
fn embed_one(
    annotation: &Annotation,
    anchor: Option<&Anchor>,
    document: &Document,
) -> Option<EmbedAnnotation> {
    if from_pdf(annotation) {
        return None;
    }
    let style = &annotation.style;
    let (page, shape) = match (&annotation.motivation, &style.kind) {
        (
            Motivation::Highlighting,
            StyleKind::Highlight
            | StyleKind::Underline
            | StyleKind::Strikeout
            | StyleKind::Squiggly,
        ) => markup_shape(annotation, anchor, document)?,
        (Motivation::Commenting, StyleKind::Ink) => ink_shape(annotation, document)?,
        (Motivation::Commenting, _) => geometry_shape(annotation, document)?,
        _ => return None,
    };
    let opacity = style.opacity.unwrap_or_else(|| {
        if style.kind == StyleKind::Ink {
            ink_opacity(style.tool.as_ref())
        } else {
            opacity_of(&style.kind)
        }
    });
    let generator = annotation
        .generator
        .as_ref()
        .filter(|generator| !generator.is_null());
    let author = match generator.map(|generator| generator_name(Some(generator))) {
        Some(name) if !name.is_empty() => Some(name),
        _ => annotation.creator.name.clone(),
    };
    Some(EmbedAnnotation {
        page,
        nm: pdf_nm(annotation.id),
        author,
        modified: Some(
            annotation
                .modified
                .clone()
                .unwrap_or_else(|| annotation.created.clone()),
        ),
        color: style
            .color
            .as_deref()
            .and_then(rgb)
            .or_else(|| rgb(DEFAULT_COLOR))
            .unwrap_or_default(),
        opacity,
        contents: annotation
            .body
            .as_ref()
            .and_then(|bodies| bodies.iter().find_map(|body| body.value.clone()))
            .filter(|text| !text.trim().is_empty()),
        subject: generator.map(|_| GENERATED_SUBJECT.to_owned()),
        shape,
    })
}

/// Page and quads of a markup on text, as [`LibraryMarkups::markups`] places it, in PDF
/// page space.
fn markup_shape(
    annotation: &Annotation,
    anchor: Option<&Anchor>,
    document: &Document,
) -> Option<(u32, EmbedShape)> {
    let selectors = annotation.target.selector.as_deref().unwrap_or_default();
    let quote = selectors.iter().find_map(|selector| match selector {
        annotate_model::Selector::TextQuote(quote) => Some(quote),
        _ => None,
    })?;
    let page = anchor.map(|anchor| anchor.page).or_else(|| {
        selectors.iter().find_map(|selector| match selector {
            annotate_model::Selector::Fragment(fragment) => selector_page(&fragment.value),
            _ => None,
        })
    })?;
    if page >= document.page_count() {
        return None;
    }
    let text = document.page_text(page).ok()?;
    let quads = match resolve(&text, page, quote, anchor, PDFIUM_VERSION) {
        Resolution::Exact { .. } => anchor?.quads.clone(),
        Resolution::Found { quads, .. } => quads,
        Resolution::NotFound => return None,
    };
    if quads.is_empty() {
        return None;
    }
    let kind = match annotation.style.kind {
        StyleKind::Highlight => TextMarkup::Highlight,
        StyleKind::Underline => TextMarkup::Underline,
        StyleKind::Strikeout => TextMarkup::StrikeOut,
        _ => TextMarkup::Squiggly,
    };
    Some((page, EmbedShape::Markup { kind, quads }))
}

/// Page and place of a note, text box or shape from `aa:geometry`.
fn geometry_shape(annotation: &Annotation, document: &Document) -> Option<(u32, EmbedShape)> {
    let page = annotation_page(annotation).filter(|page| *page < document.page_count())?;
    let geometry = annotation.geometry.as_ref()?;
    let style = &annotation.style;
    let width = style.width.unwrap_or(super::SHAPE_LINE_WIDTH);
    let shape = match style.kind {
        StyleKind::Note => {
            let [x, y] = geometry.point?;
            EmbedShape::Note { x, y }
        }
        StyleKind::Textbox => EmbedShape::TextBox {
            rect: geometry.rect?,
            font_size: style.font_size.unwrap_or(super::TEXTBOX_FONT_SIZE),
        },
        StyleKind::Rect | StyleKind::Ellipse => EmbedShape::Rect {
            rect: geometry.rect?,
            width,
            ellipse: style.kind == StyleKind::Ellipse,
        },
        StyleKind::Line | StyleKind::Arrow => EmbedShape::Line {
            line: geometry.line?,
            width,
            arrow: style.kind == StyleKind::Arrow,
        },
        _ => return None,
    };
    Some((page, shape))
}

#[allow(
    clippy::cast_precision_loss,
    reason = "values of a stroke, within the precision of a page"
)]
const fn float(value: i64) -> f64 {
    value as f64
}

/// Page and strokes of ink from `aa:ink`, in PDF points.
fn ink_shape(annotation: &Annotation, document: &Document) -> Option<(u32, EmbedShape)> {
    let page = annotation_page(annotation).filter(|page| *page < document.page_count())?;
    let strokes = annotation
        .ink
        .as_ref()?
        .strokes
        .iter()
        .map(|stroke| {
            let points = stroke
                .decode()
                .ok()?
                .into_iter()
                .map(|sample| EmbedPoint {
                    x: float(sample.x) / 100.0,
                    y: float(sample.y) / 100.0,
                    pressure: float(sample.pressure) / float(annotate_model::MAX_INK_PRESSURE),
                    azimuth: sample
                        .tilt
                        .map_or(0.0, |(azimuth, _)| float(azimuth) / 1000.0),
                })
                .collect();
            Some(EmbedStroke {
                points,
                width: stroke.width,
                height: stroke.height.unwrap_or(stroke.width),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let pen = match annotation.style.tool {
        Some(InkTool::Marker) => InkPen::Marker,
        Some(InkTool::Fountain) => InkPen::Fountain,
        _ => InkPen::Pen,
    };
    Some((page, EmbedShape::Ink { strokes, pen }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_from_hex() {
        assert_eq!(rgb("#FF0000"), Some([1.0, 0.0, 0.0]));
        assert_eq!(rgb("#ff8000").map(|c| (c[1] * 255.0).round()), Some(128.0));
        assert_eq!(rgb("FF0000"), None);
        assert_eq!(rgb("#FF00"), None);
        assert_eq!(rgb("#GG0000"), None);
        assert_eq!(rgb("#ÄÄÄ"), None);
        assert!(rgb(DEFAULT_COLOR).is_some());
    }
}
