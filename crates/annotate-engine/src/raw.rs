//! Calls into PDFium that `pdfium-render` does not wrap, or wraps in a way that does not
//! fit: the first part of `/ID` in the trailer and a text of the info dictionary by its key
//! (data concept, section 4), the annotations of a page (data concept, 5.4) and the right
//! to copy text (data concept, section 12; `pdfium-render` checks another bit, see
//! [`copy_allowed`]).
//!
//! Why unsafe code here: the document id (`/ID`) and the embedded id (`/AmiscaraDocID`)
//! are the two surest ways to find a document again after it was renamed, moved or
//! changed by another program. `pdfium-render` 0.9.5 offers neither (its metadata only
//! reads the standard keys). Taking over the annotations of a PDF needs their strokes,
//! line, vertices, opacity, border and `/DA`, which `pdfium-render` does not read, and
//! their color, which it reads through a cast of the annotation handle to a page object
//! when the annotation has an appearance; and hiding them in memory needs `/F` without
//! the side effects of its annotation objects. The raw bindings it exposes are
//! `unsafe fn`. This module is the only place in the workspace that allows unsafe code;
//! the crate denies it everywhere else (`Cargo.toml`), and `CLAUDE.md` allows the
//! exception only in the engine. Each block calls PDFium with a document, page or
//! annotation handle that lives as long as the borrowed [`PdfDocument`] or [`PdfPage`]
//! (an annotation handle is closed once, when its guard drops), and with buffers this
//! module owns, of exactly the length passed.

#![allow(unsafe_code)]

use std::os::raw::{c_float, c_int, c_uint, c_ulong};
use std::ptr;

use pdfium_render::prelude::{
    FPDF_ANNOT_APPEARANCEMODE, FPDF_ANNOTATION, FPDF_FILEIDTYPE, FPDF_PAGE, FPDFANNOT_COLORTYPE,
    FS_POINTF, FS_QUADPOINTSF, FS_RECTF, PdfDocument, PdfPage, PdfiumLibraryBindings,
    PdfiumLibraryBindingsAccessor,
};

use crate::types::{AnnotationSubtype, PdfAnnotation};

/// `FILEIDTYPE_PERMANENT`: the first part of `/ID`, which most programs keep when they
/// change a file.
const FILEIDTYPE_PERMANENT: FPDF_FILEIDTYPE = 0;

/// Longest value read, in bytes. A longer `/ID` or info text counts as missing, so a
/// crafted PDF cannot make the engine allocate much.
const MAX_BYTES: usize = 64 * 1024;

/// The first part of `/ID` as bytes, `None` if the trailer has none or it is empty.
pub(crate) fn file_id(document: &PdfDocument<'_>) -> Option<Vec<u8>> {
    let bindings = document.bindings();
    let handle = bindings.get_handle_from_document(document);
    // SAFETY: `handle` belongs to `document`, which is borrowed for this call and thus
    // open. A null buffer of length 0 only asks for the length (bytes plus the NUL).
    let len = unsafe {
        bindings.FPDF_GetFileIdentifier(handle, FILEIDTYPE_PERMANENT, ptr::null_mut(), 0)
    };
    let size = usize::try_from(len)
        .ok()
        .filter(|size| *size <= MAX_BYTES)?;
    if size <= 1 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: as above; `buffer` is owned here and exactly `len` bytes long, PDFium
    // writes at most `len` bytes into it.
    let written = unsafe {
        bindings.FPDF_GetFileIdentifier(
            handle,
            FILEIDTYPE_PERMANENT,
            buffer.as_mut_ptr().cast(),
            len,
        )
    };
    if written != len {
        return None;
    }
    // The last byte is the NUL PDFium appends; bytes inside are part of the id.
    buffer.truncate(size - 1);
    Some(buffer)
}

/// The text under `key` in the info dictionary, `None` if the PDF has none, it is empty,
/// or it is no valid UTF-16. A key with a zero byte names no entry.
pub(crate) fn info_text(document: &PdfDocument<'_>, key: &str) -> Option<String> {
    // `pdfium-render` turns the key into a C string and panics on a zero byte.
    if key.contains('\0') {
        return None;
    }
    let bindings = document.bindings();
    let handle = bindings.get_handle_from_document(document);
    // SAFETY: `handle` belongs to the borrowed, open `document`. A null buffer of length 0
    // only asks for the length (UTF-16LE plus two zero bytes).
    let len = unsafe { bindings.FPDF_GetMetaText(handle, key, ptr::null_mut(), 0) };
    let size = usize::try_from(len)
        .ok()
        .filter(|size| *size <= MAX_BYTES)?;
    if size <= 2 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: as above; `buffer` is owned here and exactly `len` bytes long.
    let written =
        unsafe { bindings.FPDF_GetMetaText(handle, key, buffer.as_mut_ptr().cast(), len) };
    if written != len {
        return None;
    }
    let units: Vec<u16> = buffer
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16(&units).ok()?;
    (!text.is_empty()).then_some(text)
}

/// Bit 5 of `/P` (value `0x10`): copy or otherwise extract text and graphics.
const PERMISSION_COPY: c_ulong = 0x10;

/// Whether the PDF allows copying its text (bit 5 of `/P`). Without encryption PDFium
/// reports every right (`0xFFFFFFFF`); opened with the owner password as well.
///
/// `pdfium-render` offers `can_extract_text_and_graphics`, but for security handlers of
/// revision 3 and later it reads bit 10 (extraction for accessibility), which most locked
/// PDFs still grant. Copying, which the data concept restricts (section 12), is bit 5.
pub(crate) fn copy_allowed(document: &PdfDocument<'_>) -> bool {
    let bindings = document.bindings();
    let handle = bindings.get_handle_from_document(document);
    // SAFETY: `handle` belongs to the borrowed, open `document`; the call only reads the
    // permissions PDFium parsed when opening it.
    let permissions = unsafe { bindings.FPDF_GetDocPermissions(handle) };
    permissions & PERMISSION_COPY != 0
}

/// Most annotations read per page; later ones are left out.
pub(crate) const MAX_ANNOTATIONS: usize = 4096;
/// Most areas of a markup on text, strokes of an ink annotation, points of a stroke and
/// vertices of a polygon read; the rest is left out, so a crafted PDF cannot make the
/// engine allocate much.
const MAX_QUADS: usize = 1000;
const MAX_STROKES: usize = 1000;
const MAX_POINTS: usize = 10_000;
/// Longest appearance stream read, in bytes; a longer one gives no color and no width.
const MAX_APPEARANCE_BYTES: usize = 1024 * 1024;
/// What one page may read in all: areas, points (of strokes and vertices) and bytes of
/// appearance streams. Once used up, later annotations get no areas, points or colors
/// from their appearance.
const PAGE_QUADS: usize = 10_000;
const PAGE_POINTS: usize = 100_000;
const PAGE_APPEARANCE_BYTES: usize = 4 * 1024 * 1024;
/// What one page may read of texts (`/NM`, `/Contents`, `/T`, `/M`, `/DA`) in bytes of
/// UTF-16; once used up, later annotations get no texts.
const PAGE_TEXT_BYTES: usize = 1024 * 1024;

/// What is left of the page limits while reading the annotations of a page.
struct Budget {
    quads: usize,
    points: usize,
    appearance_bytes: usize,
    text_bytes: usize,
}

impl Budget {
    const fn page() -> Self {
        Self {
            quads: PAGE_QUADS,
            points: PAGE_POINTS,
            appearance_bytes: PAGE_APPEARANCE_BYTES,
            text_bytes: PAGE_TEXT_BYTES,
        }
    }
}

/// `/F` bits: `Hidden` and `NoView` (PDF 32000-1, 12.5.3).
const FLAG_HIDDEN: c_int = 2;
const FLAG_NOVIEW: c_int = 32;
/// `/C` for `FPDFAnnot_GetColor`.
const COLOR: FPDFANNOT_COLORTYPE = 0;
/// The normal appearance for `FPDFAnnot_GetAP`.
const APPEARANCE_NORMAL: FPDF_ANNOT_APPEARANCEMODE = 0;

/// An annotation handle of PDFium, closed when dropped.
struct Annot<'a> {
    bindings: &'a dyn PdfiumLibraryBindings,
    handle: FPDF_ANNOTATION,
}

impl<'a> Annot<'a> {
    /// The annotation at `index` of `/Annots` of `page`, `None` if there is none.
    fn open(bindings: &'a dyn PdfiumLibraryBindings, page: FPDF_PAGE, index: u32) -> Option<Self> {
        let index = c_int::try_from(index).ok()?;
        // SAFETY: `page` belongs to a `PdfPage` the caller borrows, so it is loaded. PDFium
        // checks the index and answers null for one the page does not have.
        let handle = unsafe { bindings.FPDFPage_GetAnnot(page, index) };
        (!handle.is_null()).then_some(Self { bindings, handle })
    }

    /// A text value of the annotation dictionary, `None` if it is missing, empty, longer
    /// than [`MAX_BYTES`] or beyond the budget.
    fn text(&self, key: &str, budget: &mut Budget) -> Option<String> {
        // SAFETY: `handle` is open until `drop`. A null buffer of length 0 only asks for the
        // length in bytes (UTF-16LE plus two zero bytes).
        let len = unsafe {
            self.bindings
                .FPDFAnnot_GetStringValue(self.handle, key, ptr::null_mut(), 0)
        };
        let units = utf16_units(len, MAX_BYTES.min(budget.text_bytes))?;
        budget.text_bytes -= units * 2;
        let mut buffer = vec![0u16; units];
        // SAFETY: as above; `buffer` is owned here and holds exactly `len` bytes.
        let written = unsafe {
            self.bindings
                .FPDFAnnot_GetStringValue(self.handle, key, buffer.as_mut_ptr(), len)
        };
        (written == len).then(|| utf16_text(&buffer)).flatten()
    }

    /// The content of the normal appearance stream as text, `None` without one or beyond
    /// the budget.
    fn appearance(&self, budget: &mut Budget) -> Option<String> {
        // SAFETY: as in `text`.
        let len = unsafe {
            self.bindings
                .FPDFAnnot_GetAP(self.handle, APPEARANCE_NORMAL, ptr::null_mut(), 0)
        };
        let units = utf16_units(len, MAX_APPEARANCE_BYTES.min(budget.appearance_bytes))?;
        budget.appearance_bytes -= units * 2;
        let mut buffer = vec![0u16; units];
        // SAFETY: as in `text`.
        let written = unsafe {
            self.bindings
                .FPDFAnnot_GetAP(self.handle, APPEARANCE_NORMAL, buffer.as_mut_ptr(), len)
        };
        (written == len).then(|| utf16_text(&buffer)).flatten()
    }

    fn number(&self, key: &str) -> Option<f32> {
        let mut value: c_float = 0.0;
        // SAFETY: `handle` is open; `value` is a local PDFium writes one float into.
        let ok = unsafe {
            self.bindings
                .FPDFAnnot_GetNumberValue(self.handle, key, &raw mut value)
        };
        (self.bindings.is_true(ok) && value.is_finite()).then_some(value)
    }

    fn flags(&self) -> c_int {
        // SAFETY: `handle` is open.
        unsafe { self.bindings.FPDFAnnot_GetFlags(self.handle) }
    }

    fn set_flags(&self, flags: c_int) -> bool {
        // SAFETY: `handle` is open. PDFium changes `/F` of the dictionary in memory only.
        let ok = unsafe { self.bindings.FPDFAnnot_SetFlags(self.handle, flags) };
        self.bindings.is_true(ok)
    }

    fn subtype(&self) -> AnnotationSubtype {
        // SAFETY: `handle` is open.
        let subtype = unsafe { self.bindings.FPDFAnnot_GetSubtype(self.handle) };
        match subtype {
            1 => AnnotationSubtype::Text,
            2 => AnnotationSubtype::Link,
            3 => AnnotationSubtype::FreeText,
            4 => AnnotationSubtype::Line,
            5 => AnnotationSubtype::Square,
            6 => AnnotationSubtype::Circle,
            7 => AnnotationSubtype::Polygon,
            8 => AnnotationSubtype::PolyLine,
            9 => AnnotationSubtype::Highlight,
            10 => AnnotationSubtype::Underline,
            11 => AnnotationSubtype::Squiggly,
            12 => AnnotationSubtype::StrikeOut,
            13 => AnnotationSubtype::Stamp,
            14 => AnnotationSubtype::Caret,
            15 => AnnotationSubtype::Ink,
            16 => AnnotationSubtype::Popup,
            17 => AnnotationSubtype::FileAttachment,
            20 | 27 => AnnotationSubtype::Widget,
            _ => AnnotationSubtype::Other,
        }
    }

    /// `/Rect` as `[left, bottom, right, top]`.
    fn rect(&self) -> Option<[f32; 4]> {
        let mut rect = FS_RECTF {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        // SAFETY: `handle` is open; `rect` is a local PDFium writes into.
        let ok = unsafe { self.bindings.FPDFAnnot_GetRect(self.handle, &raw mut rect) };
        if !self.bindings.is_true(ok) {
            return None;
        }
        let values = [rect.left, rect.bottom, rect.right, rect.top];
        values.iter().all(|v| v.is_finite()).then(|| {
            [
                rect.left.min(rect.right),
                rect.bottom.min(rect.top),
                rect.left.max(rect.right),
                rect.bottom.max(rect.top),
            ]
        })
    }

    fn has(&self, key: &str) -> bool {
        // SAFETY: `handle` is open.
        let ok = unsafe { self.bindings.FPDFAnnot_HasKey(self.handle, key) };
        self.bindings.is_true(ok)
    }

    /// `/C` as PDFium reads it: `None` without `/C` (PDFium would report black or yellow)
    /// and for an annotation with an appearance stream.
    fn color(&self) -> Option<[f32; 3]> {
        if !self.has("C") {
            return None;
        }
        let (mut r, mut g, mut b, mut a): (c_uint, c_uint, c_uint, c_uint) = (0, 0, 0, 0);
        // SAFETY: `handle` is open; the four values are locals PDFium writes into.
        let ok = unsafe {
            self.bindings.FPDFAnnot_GetColor(
                self.handle,
                COLOR,
                &raw mut r,
                &raw mut g,
                &raw mut b,
                &raw mut a,
            )
        };
        let channel = |v: c_uint| f32::from(u8::try_from(v.min(255)).unwrap_or(255)) / 255.0;
        self.bindings
            .is_true(ok)
            .then(|| [channel(r), channel(g), channel(b)])
    }

    /// The width of `/Border`.
    fn border_width(&self) -> Option<f32> {
        let (mut h, mut v, mut width): (c_float, c_float, c_float) = (0.0, 0.0, 0.0);
        // SAFETY: `handle` is open; the three values are locals PDFium writes into.
        let ok = unsafe {
            self.bindings
                .FPDFAnnot_GetBorder(self.handle, &raw mut h, &raw mut v, &raw mut width)
        };
        (self.bindings.is_true(ok) && width.is_finite() && width > 0.0).then_some(width)
    }

    fn quads(&self, budget: &mut Budget) -> Vec<[f32; 8]> {
        // SAFETY: `handle` is open.
        let count = unsafe { self.bindings.FPDFAnnot_CountAttachmentPoints(self.handle) };
        let mut quads = Vec::new();
        let count = count.min(MAX_QUADS).min(budget.quads);
        budget.quads -= count;
        for index in 0..count {
            let mut q = FS_QUADPOINTSF {
                x1: 0.0,
                y1: 0.0,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
                x4: 0.0,
                y4: 0.0,
            };
            // SAFETY: `handle` is open, `index` below the count PDFium reported, `q` a
            // local PDFium writes into.
            let ok = unsafe {
                self.bindings
                    .FPDFAnnot_GetAttachmentPoints(self.handle, index, &raw mut q)
            };
            let quad = [q.x1, q.y1, q.x2, q.y2, q.x3, q.y3, q.x4, q.y4];
            if self.bindings.is_true(ok) && quad.iter().all(|v| v.is_finite()) {
                quads.push(quad);
            }
        }
        quads
    }

    fn strokes(&self, budget: &mut Budget) -> Vec<Vec<[f32; 2]>> {
        // SAFETY: `handle` is open.
        let count = unsafe { self.bindings.FPDFAnnot_GetInkListCount(self.handle) };
        let count = usize::try_from(count)
            .unwrap_or(usize::MAX)
            .min(MAX_STROKES);
        let mut strokes = Vec::new();
        for index in 0..count {
            let Ok(index) = c_ulong::try_from(index) else {
                break;
            };
            // SAFETY: `handle` is open; a null buffer of length 0 only asks for the number
            // of points.
            let len = unsafe {
                self.bindings
                    .FPDFAnnot_GetInkListPath(self.handle, index, ptr::null_mut(), 0)
            };
            let points = read_points(len, budget, |buffer, len| {
                // SAFETY: `buffer` holds exactly `len` points and is owned by the caller.
                unsafe {
                    self.bindings
                        .FPDFAnnot_GetInkListPath(self.handle, index, buffer, len)
                }
            });
            if !points.is_empty() {
                strokes.push(points);
            }
        }
        strokes
    }

    fn line(&self) -> Option<[f32; 4]> {
        let mut start = FS_POINTF { x: 0.0, y: 0.0 };
        let mut end = FS_POINTF { x: 0.0, y: 0.0 };
        // SAFETY: `handle` is open; both points are locals PDFium writes into.
        let ok = unsafe {
            self.bindings
                .FPDFAnnot_GetLine(self.handle, &raw mut start, &raw mut end)
        };
        let line = [start.x, start.y, end.x, end.y];
        (self.bindings.is_true(ok) && line.iter().all(|v| v.is_finite())).then_some(line)
    }

    fn vertices(&self, budget: &mut Budget) -> Vec<[f32; 2]> {
        // SAFETY: `handle` is open; a null buffer of length 0 only asks for the number.
        let len = unsafe {
            self.bindings
                .FPDFAnnot_GetVertices(self.handle, ptr::null_mut(), 0)
        };
        read_points(len, budget, |buffer, len| {
            // SAFETY: `buffer` holds exactly `len` points and is owned by the caller.
            unsafe {
                self.bindings
                    .FPDFAnnot_GetVertices(self.handle, buffer, len)
            }
        })
    }
}

impl Drop for Annot<'_> {
    fn drop(&mut self) {
        // SAFETY: `handle` came from `FPDFPage_GetAnnot` and is closed only here, once.
        unsafe { self.bindings.FPDFPage_CloseAnnot(self.handle) };
    }
}

/// Number of UTF-16 units of a buffer of `len` bytes, `None` for an empty text (two zero
/// bytes or less) and one above `max` bytes.
fn utf16_units(len: c_ulong, max: usize) -> Option<usize> {
    let size = usize::try_from(len).ok().filter(|size| *size <= max)?;
    (size > 2 && size % 2 == 0).then_some(size / 2)
}

/// The text of UTF-16 units up to the first zero, `None` if empty or invalid.
fn utf16_text(units: &[u16]) -> Option<String> {
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    let text = String::from_utf16(&units[..end]).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

/// Reads `len` points through `read`, at most [`MAX_POINTS`] and what is left of the
/// budget; none if there are more, if PDFium answers another number the second time or a
/// point is not finite.
fn read_points(
    len: c_ulong,
    budget: &mut Budget,
    read: impl Fn(*mut FS_POINTF, c_ulong) -> c_ulong,
) -> Vec<[f32; 2]> {
    let Ok(count) = usize::try_from(len) else {
        return Vec::new();
    };
    if count == 0 || count > MAX_POINTS.min(budget.points) {
        return Vec::new();
    }
    budget.points -= count;
    let mut buffer = vec![FS_POINTF { x: 0.0, y: 0.0 }; count];
    if read(buffer.as_mut_ptr(), len) != len {
        return Vec::new();
    }
    let points: Vec<[f32; 2]> = buffer.iter().map(|p| [p.x, p.y]).collect();
    if points.iter().flatten().all(|v| v.is_finite()) {
        points
    } else {
        Vec::new()
    }
}

/// The annotations of `page` in the order of `/Annots`, at most [`MAX_ANNOTATIONS`].
/// `hidden` is the state of `/F` as PDFium sees it now.
pub(crate) fn annotations(page: &PdfPage<'_>) -> Vec<PdfAnnotation> {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    // SAFETY: `handle` belongs to the borrowed, loaded `page`.
    let count = unsafe { bindings.FPDFPage_GetAnnotCount(handle) };
    let count = u32::try_from(count).unwrap_or(0);
    let mut list = Vec::new();
    let mut budget = Budget::page();
    for index in 0..count {
        if list.len() >= MAX_ANNOTATIONS {
            break;
        }
        let Some(annot) = Annot::open(bindings, handle, index) else {
            continue;
        };
        list.push(read(&annot, index, &mut budget));
    }
    list
}

/// One annotation, all fields, within what is left of `budget`.
fn read(annot: &Annot<'_>, index: u32, budget: &mut Budget) -> PdfAnnotation {
    let subtype = annot.subtype();
    let flags = annot.flags();
    let drawn = annot
        .appearance(budget)
        .map(|ap| appearance(&ap))
        .unwrap_or_default();
    let fill_first = matches!(
        subtype,
        AnnotationSubtype::Highlight
            | AnnotationSubtype::Text
            | AnnotationSubtype::FreeText
            | AnnotationSubtype::Caret
    );
    let drawn_color = if fill_first {
        drawn.fill.or(drawn.stroke)
    } else {
        drawn.stroke.or(drawn.fill)
    };
    let da = annot.text("DA", budget).map(|da| appearance(&da));
    let is = |kinds: &[AnnotationSubtype]| kinds.contains(&subtype);
    use AnnotationSubtype as S;
    PdfAnnotation {
        index,
        subtype,
        nm: annot.text("NM", budget).map(|nm| nm.trim().to_owned()),
        contents: annot.text("Contents", budget),
        author: annot.text("T", budget).map(|t| t.trim().to_owned()),
        modified: annot.text("M", budget).map(|m| m.trim().to_owned()),
        hidden: flags & (FLAG_HIDDEN | FLAG_NOVIEW) != 0,
        rect: annot.rect(),
        color: annot.color().or(drawn_color),
        opacity: annot.number("CA"),
        width: drawn.width.or_else(|| annot.border_width()),
        font_size: da
            .as_ref()
            .and_then(|da| da.font_size)
            .filter(|size| *size > 0.0),
        font_color: da.and_then(|da| da.fill),
        quads: if is(&[S::Highlight, S::Underline, S::Squiggly, S::StrikeOut]) {
            annot.quads(budget)
        } else {
            Vec::new()
        },
        strokes: if subtype == S::Ink {
            annot.strokes(budget)
        } else {
            Vec::new()
        },
        line: if subtype == S::Line {
            annot.line()
        } else {
            None
        },
        vertices: if is(&[S::Polygon, S::PolyLine]) {
            annot.vertices(budget)
        } else {
            Vec::new()
        },
    }
}

/// Sets `Hidden` in `/F` of the annotations of `page` at `indexes`, in memory only.
/// Returns the positions that were not hidden before; a position the page does not have,
/// or that PDFium cannot change, is skipped.
pub(crate) fn hide(page: &PdfPage<'_>, indexes: &[u32]) -> Vec<u32> {
    let bindings = page.bindings();
    let handle = bindings.get_handle_from_page(page);
    let mut hidden = Vec::new();
    for &index in indexes {
        let Some(annot) = Annot::open(bindings, handle, index) else {
            continue;
        };
        let flags = annot.flags();
        if flags & FLAG_HIDDEN == 0 && annot.set_flags(flags | FLAG_HIDDEN) {
            hidden.push(index);
        }
    }
    hidden
}

/// What a content stream (an appearance, or `/DA`) sets first: fill and stroke color,
/// line width and font size.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Drawn {
    pub(crate) fill: Option<[f32; 3]>,
    pub(crate) stroke: Option<[f32; 3]>,
    pub(crate) width: Option<f32>,
    pub(crate) font_size: Option<f32>,
}

/// Reads the first colors, line width and font size of the content stream `content`.
/// Operands that are no numbers, strings, arrays and dictionaries are skipped; an inline
/// image ends the reading.
pub(crate) fn appearance(content: &str) -> Drawn {
    let mut drawn = Drawn::default();
    let mut numbers: Vec<f32> = Vec::new();
    let mut chars = content.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            '%' => while chars.next_if(|c| *c != '\n' && *c != '\r').is_some() {},
            '(' => {
                skip_string(&mut chars);
                numbers.clear();
            }
            '<' | '>' | '[' | ']' | '{' | '}' => {
                chars.next();
                if c == '<' && chars.peek() != Some(&'<') {
                    while chars.next_if(|c| *c != '>').is_some() {}
                    chars.next();
                }
                numbers.clear();
            }
            '/' => {
                chars.next();
                while chars.next_if(|c| !is_delimiter(*c)).is_some() {}
                numbers.clear();
            }
            c if c.is_whitespace() => {
                chars.next();
            }
            _ => {
                let mut token = String::new();
                while let Some(c) = chars.next_if(|c| !is_delimiter(*c)) {
                    token.push(c);
                }
                if token.is_empty() {
                    chars.next();
                    continue;
                }
                if let Ok(number) = token.parse::<f32>() {
                    if number.is_finite() {
                        numbers.push(number);
                    }
                    continue;
                }
                if token == "BI" {
                    break;
                }
                operator(&token, &numbers, &mut drawn);
                numbers.clear();
            }
        }
    }
    drawn
}

/// Applies one operator with its numeric operands to `drawn`, keeping the first value of
/// each field.
fn operator(token: &str, numbers: &[f32], drawn: &mut Drawn) {
    let color = || -> Option<[f32; 3]> {
        let unit = |v: f32| v.clamp(0.0, 1.0);
        match *numbers {
            [gray] => Some([unit(gray); 3]),
            [r, g, b] => Some([unit(r), unit(g), unit(b)]),
            [c, m, y, k] => {
                let k = unit(k);
                Some([
                    (1.0 - unit(c)) * (1.0 - k),
                    (1.0 - unit(m)) * (1.0 - k),
                    (1.0 - unit(y)) * (1.0 - k),
                ])
            }
            _ => None,
        }
    };
    match token {
        "rg" | "g" | "k" | "sc" | "scn" if drawn.fill.is_none() => drawn.fill = color(),
        "RG" | "G" | "K" | "SC" | "SCN" if drawn.stroke.is_none() => drawn.stroke = color(),
        "w" if drawn.width.is_none() => {
            drawn.width = numbers.last().copied().filter(|w| *w > 0.0);
        }
        "Tf" if drawn.font_size.is_none() => drawn.font_size = numbers.last().copied(),
        _ => {}
    }
}

fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '{' | '}' | '/' | '%')
}

/// Skips a literal string with nested parentheses and escapes.
fn skip_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    let mut depth = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}
