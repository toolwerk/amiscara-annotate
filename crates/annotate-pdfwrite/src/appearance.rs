//! Appearance streams: each annotation drawn as the app draws it (`MarkupLayer.swift` in
//! the app: `path(for:)`, `addWave`, `noteSymbol`, `addShape`, `arrowHead`), in PDF page
//! space with y growing upwards. The form of an annotation has its `/Rect` as `/BBox`, so
//! its content stands in page space; only a note and a text box get a form of their own
//! size, and a text box on a turned page a `/Matrix` that turns its text upright, as the app
//! shows it.

use std::fmt::Write as _;

use lopdf::{Dictionary, Object, StringFormat, dictionary};

use crate::{EmbedAnnotation, EmbedShape, TextMarkup, ink, reals};

/// Most swings of one wave; a longer line gets wider swings.
const MAX_WAVE_SWINGS: f64 = 10_000.0;

/// Bézier factor of a quarter circle.
const KAPPA: f64 = 0.552_284_749_830_793_6;

/// Edge of the symbol of a note in points (`MarkupLayer.noteSymbolSize`).
const NOTE_SIZE: f64 = 16.0;

/// Distance of the text of a text box to its edge (`TextBoxLayout.padding`).
const TEXT_PADDING: f64 = 2.0;

/// Line height of a text box in font sizes.
const LINE_HEIGHT: f64 = 1.2;

/// Distance of the first baseline of a text box from the top of its text, in font sizes:
/// the ascent of the system font of the app, so the first line stands where the app puts
/// it.
const FIRST_BASELINE: f64 = 0.95;

/// What an annotation needs besides its common fields.
pub(crate) struct Built {
    pub subtype: &'static str,
    pub rect: [f64; 4],
    pub bbox: [f64; 4],
    pub matrix: Option<[f64; 6]>,
    pub content: String,
    pub resources: Dictionary,
    /// Fields of the kind: `/QuadPoints`, `/L`, `/InkList`, `/DA`, ...
    pub fields: Dictionary,
}

/// A PDF number with at most three decimals, without trailing zeros.
fn num(value: f64) -> String {
    let value = crate::round(value);
    let mut text = format!("{value:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" { "0".to_owned() } else { text }
}

/// Builds a content stream.
#[derive(Default)]
struct Content(String);

impl Content {
    fn op(&mut self, values: &[f64], operator: &str) {
        for value in values {
            self.0.push_str(&num(*value));
            self.0.push(' ');
        }
        self.0.push_str(operator);
        self.0.push('\n');
    }

    fn raw(&mut self, text: &str) {
        self.0.push_str(text);
        self.0.push('\n');
    }

    fn move_to(&mut self, p: (f64, f64)) {
        self.op(&[p.0, p.1], "m");
    }

    fn line_to(&mut self, p: (f64, f64)) {
        self.op(&[p.0, p.1], "l");
    }

    fn curve_to(&mut self, a: (f64, f64), b: (f64, f64), p: (f64, f64)) {
        self.op(&[a.0, a.1, b.0, b.1, p.0, p.1], "c");
    }

    /// A quadratic curve from `from` over `control` to `to`, as a cubic one.
    fn quad_to(&mut self, from: (f64, f64), control: (f64, f64), to: (f64, f64)) {
        let third = |a: (f64, f64), b: (f64, f64)| {
            (a.0 + 2.0 / 3.0 * (b.0 - a.0), a.1 + 2.0 / 3.0 * (b.1 - a.1))
        };
        self.curve_to(third(from, control), third(to, control), to);
    }

    fn polygon(&mut self, corners: &[(f64, f64)]) {
        let Some((first, rest)) = corners.split_first() else {
            return;
        };
        self.move_to(*first);
        for corner in rest {
            self.line_to(*corner);
        }
        self.raw("h");
    }

    fn ellipse(&mut self, [x1, y1, x2, y2]: [f64; 4]) {
        let (cx, cy) = (f64::midpoint(x1, x2), f64::midpoint(y1, y2));
        let (rx, ry) = ((x2 - x1) / 2.0, (y2 - y1) / 2.0);
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        self.move_to((cx + rx, cy));
        self.curve_to((cx + rx, cy + ky), (cx + kx, cy + ry), (cx, cy + ry));
        self.curve_to((cx - kx, cy + ry), (cx - rx, cy + ky), (cx - rx, cy));
        self.curve_to((cx - rx, cy - ky), (cx - kx, cy - ry), (cx, cy - ry));
        self.curve_to((cx + kx, cy - ry), (cx + rx, cy - ky), (cx + rx, cy));
        self.raw("h");
    }

    fn rounded_rect(&mut self, [x1, y1, x2, y2]: [f64; 4], radius: f64) {
        let k = radius * (1.0 - KAPPA);
        self.move_to((x1 + radius, y1));
        self.line_to((x2 - radius, y1));
        self.curve_to((x2 - k, y1), (x2, y1 + k), (x2, y1 + radius));
        self.line_to((x2, y2 - radius));
        self.curve_to((x2, y2 - k), (x2 - k, y2), (x2 - radius, y2));
        self.line_to((x1 + radius, y2));
        self.curve_to((x1 + k, y2), (x1, y2 - k), (x1, y2 - radius));
        self.line_to((x1, y1 + radius));
        self.curve_to((x1, y1 + k), (x1 + k, y1), (x1 + radius, y1));
        self.raw("h");
    }

    fn fill_color([r, g, b]: [f64; 3]) -> String {
        format!("{} {} {} rg", num(r), num(g), num(b))
    }

    fn stroke_color([r, g, b]: [f64; 3]) -> String {
        format!("{} {} {} RG", num(r), num(g), num(b))
    }
}

/// An extended graphics state with stroke and fill opacity and, if given, a blend mode.
fn graphics_state(stroke: f64, fill: f64, blend: Option<&str>) -> Dictionary {
    let mut state = dictionary! {
        "Type" => "ExtGState",
        "CA" => Object::Real(crate::round(stroke.clamp(0.0, 1.0))),
        "ca" => Object::Real(crate::round(fill.clamp(0.0, 1.0))),
    };
    if let Some(blend) = blend {
        state.set("BM", Object::Name(blend.as_bytes().to_vec()));
    }
    state
}

/// Resources with the graphics states `states` named `G0`, `G1`, ...
fn with_states(states: Vec<Dictionary>) -> Dictionary {
    let mut named = Dictionary::new();
    for (index, state) in states.into_iter().enumerate() {
        named.set(format!("G{index}"), state);
    }
    dictionary! { "ExtGState" => named }
}

/// The smallest rectangle around `points`, grown by `margin`; a point at 0 for none.
fn bounds(points: impl IntoIterator<Item = (f64, f64)>, margin: f64) -> [f64; 4] {
    let mut rect = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for (x, y) in points {
        if x.is_finite() && y.is_finite() {
            rect = [
                rect[0].min(x),
                rect[1].min(y),
                rect[2].max(x),
                rect[3].max(y),
            ];
        }
    }
    if !rect[0].is_finite() {
        return [0.0; 4];
    }
    [
        rect[0] - margin,
        rect[1] - margin,
        rect[2] + margin,
        rect[3] + margin,
    ]
}

/// `[x1, y1, x2, y2]` with the corners in order.
fn ordered([x1, y1, x2, y2]: [f64; 4]) -> [f64; 4] {
    [x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)]
}

fn unit(dx: f64, dy: f64) -> Option<(f64, f64)> {
    let length = dx.hypot(dy);
    (length > 0.0 && length.is_finite()).then(|| (dx / length, dy / length))
}

/// The appearance of `item` on a page turned by `rotation` degrees.
pub(crate) fn build(item: &EmbedAnnotation, rotation: u16) -> Built {
    match &item.shape {
        EmbedShape::Markup { kind, quads } => markup(item, *kind, quads),
        EmbedShape::Note { x, y } => note(item, *x, *y),
        EmbedShape::TextBox { rect, font_size } => text_box(item, *rect, *font_size, rotation),
        EmbedShape::Rect {
            rect,
            width,
            ellipse,
        } => area(item, *rect, *width, *ellipse),
        EmbedShape::Line { line, width, arrow } => line_shape(item, *line, *width, *arrow),
        EmbedShape::Ink { strokes, pen } => ink_shape(item, strokes, *pen),
    }
}

/// Corners of a quad as the text runs: top left, top right, bottom left, bottom right.
type Corners = [(f64, f64); 4];

fn corners(quad: &[f64; 8]) -> Corners {
    [
        (quad[0], quad[1]),
        (quad[2], quad[3]),
        (quad[4], quad[5]),
        (quad[6], quad[7]),
    ]
}

/// Line width of an underline, strike-out and wave: a twelfth of the height of the line,
/// at least half a point (`MarkupLayer.lineWidth(for:)`).
fn markup_line_width(quads: &[Corners]) -> f64 {
    let height = quads
        .iter()
        .map(|[tl, _, bl, _]| (tl.0 - bl.0).hypot(tl.1 - bl.1))
        .fold(0.0, f64::max);
    (height / 12.0).max(0.5)
}

fn markup(item: &EmbedAnnotation, kind: TextMarkup, quads: &[[f64; 8]]) -> Built {
    let quads: Vec<Corners> = quads.iter().map(corners).collect();
    let width = markup_line_width(&quads);
    let mut content = Content::default();
    content.raw("q /G0 gs");
    let mut states = Vec::new();
    let subtype = match kind {
        TextMarkup::Highlight => {
            states.push(graphics_state(item.opacity, item.opacity, Some("Multiply")));
            content.raw(&Content::fill_color(item.color));
            for [tl, tr, bl, br] in &quads {
                content.polygon(&[*tl, *tr, *br, *bl]);
            }
            content.raw("f");
            "Highlight"
        }
        TextMarkup::Underline | TextMarkup::StrikeOut | TextMarkup::Squiggly => {
            states.push(graphics_state(item.opacity, item.opacity, None));
            content.raw(&Content::stroke_color(item.color));
            content.op(&[width], "w");
            content.raw("0 J 0 j");
            for corners in &quads {
                match kind {
                    TextMarkup::Underline => underline(&mut content, corners, width),
                    TextMarkup::StrikeOut => strike_out(&mut content, corners),
                    _ => wave(&mut content, corners, width),
                }
            }
            content.raw("S");
            match kind {
                TextMarkup::Underline => "Underline",
                TextMarkup::StrikeOut => "StrikeOut",
                _ => "Squiggly",
            }
        }
    };
    content.raw("Q");
    let rect = bounds(quads.iter().flatten().copied(), width);
    let mut points = Vec::with_capacity(quads.len() * 8);
    for quad in &quads {
        for (x, y) in quad {
            points.extend([*x, *y]);
        }
    }
    Built {
        subtype,
        rect,
        bbox: rect,
        matrix: None,
        content: content.0,
        resources: with_states(states),
        fields: dictionary! { "QuadPoints" => reals(&points) },
    }
}

/// The unit vector across the line, towards its top.
fn upwards([tl, tr, bl, br]: &Corners) -> Option<(f64, f64)> {
    let along = unit(br.0 - bl.0, br.1 - bl.1).or_else(|| unit(tr.0 - tl.0, tr.1 - tl.1))?;
    let up = (-along.1, along.0);
    let top = (tl.0 - bl.0, tl.1 - bl.1);
    Some(if up.0 * top.0 + up.1 * top.1 < 0.0 {
        (-up.0, -up.1)
    } else {
        up
    })
}

/// Just above the bottom edge, so the line stays in the line of text.
fn underline(content: &mut Content, corners: &Corners, width: f64) {
    let [_, _, bl, br] = *corners;
    let (ux, uy) = upwards(corners).unwrap_or((0.0, 0.0));
    let shift = width / 2.0;
    content.move_to((bl.0 + ux * shift, bl.1 + uy * shift));
    content.line_to((br.0 + ux * shift, br.1 + uy * shift));
}

fn strike_out(content: &mut Content, [tl, tr, bl, br]: &Corners) {
    content.move_to((f64::midpoint(tl.0, bl.0), f64::midpoint(tl.1, bl.1)));
    content.line_to((f64::midpoint(tr.0, br.0), f64::midpoint(tr.1, br.1)));
}

/// A wave along the bottom edge, one swing per two amplitudes, its middle line one
/// amplitude above the edge (`MarkupLayer.addWave`).
fn wave(content: &mut Content, corners: &Corners, width: f64) {
    let [tl, _, bl, br] = *corners;
    let length = (br.0 - bl.0).hypot(br.1 - bl.1);
    let (Some(along), Some(up)) = (unit(br.0 - bl.0, br.1 - bl.1), upwards(corners)) else {
        return;
    };
    let height = (tl.0 - bl.0).hypot(tl.1 - bl.1);
    let amplitude = width.max(height / 14.0);
    let base = (bl.0 + up.0 * amplitude, bl.1 + up.1 * amplitude);
    // At most this many swings, also for a line of absurd length from broken data.
    let step = (amplitude * 2.0).max(length / MAX_WAVE_SWINGS);
    let mut distance = 0.0;
    let mut sign = 1.0;
    let at = |d: f64, lift: f64| {
        (
            base.0 + along.0 * d + up.0 * lift,
            base.1 + along.1 * d + up.1 * lift,
        )
    };
    content.move_to(base);
    while distance < length {
        let next = (distance + step).min(length);
        let control = at(f64::midpoint(distance, next), amplitude * sign);
        content.quad_to(at(distance, 0.0), control, at(next, 0.0));
        distance = next;
        sign = -sign;
    }
}

/// `/Matrix` of a form drawn upright on the displayed page: turned against the page by
/// `rotation` degrees; `None` on an upright page.
fn upright(rotation: u16) -> Option<[f64; 6]> {
    let (sin, cos) = match rotation {
        90 => (1.0, 0.0),
        180 => (0.0, -1.0),
        270 => (-1.0, 0.0),
        _ => return None,
    };
    Some([cos, sin, -sin, cos, 0.0, 0.0])
}

/// The symbol of a pop-up note: a rounded square of 16 points in its color with three
/// lines (`MarkupLayer.addShape`, `noteLines`). It gets no `/Matrix`: a note behaves as if
/// `NoZoom` and `NoRotate` were set (ISO 32000-1, 12.5.6.4, and its `/F`), so a viewer keeps
/// it upright on a turned page by itself.
fn note(item: &EmbedAnnotation, x: f64, y: f64) -> Built {
    let half = NOTE_SIZE / 2.0;
    let symbol = [0.0, 0.0, NOTE_SIZE, NOTE_SIZE];
    let mut content = Content::default();
    content.raw("q /G0 gs");
    content.raw(&Content::fill_color(item.color));
    content.raw("0 0 0 RG");
    content.op(&[0.75], "w");
    // Within the form, so the edge of the line is not cut off.
    content.rounded_rect([0.375, 0.375, NOTE_SIZE - 0.375, NOTE_SIZE - 0.375], 3.0);
    content.raw("B Q q /G1 gs 0 0 0 RG 1 J");
    content.op(&[1.25], "w");
    let inset = NOTE_SIZE * 0.25;
    for row in 1..=3 {
        let line_y = NOTE_SIZE * f64::from(row) / 4.0;
        content.move_to((symbol[0] + inset, line_y));
        content.line_to((symbol[2] - inset, line_y));
    }
    content.raw("S Q");
    Built {
        subtype: "Text",
        rect: [x - half, y - half, x + half, y + half],
        bbox: symbol,
        matrix: None,
        content: content.0,
        resources: with_states(vec![
            graphics_state(0.45, item.opacity, None),
            graphics_state(0.55, 1.0, None),
        ]),
        fields: dictionary! {
            "Name" => "Comment",
            "Open" => false,
        },
    }
}

/// Width of a character of Helvetica in 1/1000 of the font size, by its code in
/// `WinAnsiEncoding`.
fn helvetica_width(code: u8) -> u16 {
    const ASCII: [u16; 95] = [
        278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // 32
        556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, // 48
        1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, // 64
        667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, // 80
        333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // 96
        556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, // 112
    ];
    const LATIN: [u16; 96] = [
        278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333, // 160
        400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611, // 176
        667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278,
        278, // 192
        722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611, // 208
        556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278, // 224
        556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500, // 240
    ];
    const WINDOWS: [u16; 32] = [
        556, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0, // 128
        0, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667, // 144
    ];
    match code {
        32..=126 => ASCII[usize::from(code - 32)],
        128..=159 => WINDOWS[usize::from(code - 128)],
        160..=255 => LATIN[usize::from(code - 160)],
        _ => 0,
    }
}

/// The code of `c` in `WinAnsiEncoding`; `None` for a character it does not have.
fn win_ansi(c: char) -> Option<u8> {
    const WINDOWS: [(char, u8); 27] = [
        ('€', 128),
        ('‚', 130),
        ('ƒ', 131),
        ('„', 132),
        ('…', 133),
        ('†', 134),
        ('‡', 135),
        ('ˆ', 136),
        ('‰', 137),
        ('Š', 138),
        ('‹', 139),
        ('Œ', 140),
        ('Ž', 142),
        ('\u{2018}', 145),
        ('\u{2019}', 146),
        ('\u{201C}', 147),
        ('\u{201D}', 148),
        ('•', 149),
        ('\u{2013}', 150),
        ('\u{2014}', 151),
        ('˜', 152),
        ('™', 153),
        ('š', 154),
        ('›', 155),
        ('œ', 156),
        ('ž', 158),
        ('Ÿ', 159),
    ];
    let code = u32::from(c);
    match code {
        0x20..=0x7E | 0xA0..=0xFF => u8::try_from(code).ok(),
        _ => WINDOWS
            .iter()
            .find(|(known, _)| *known == c)
            .map(|(_, code)| *code),
    }
}

/// Width of `text` (codes in `WinAnsiEncoding`) at `size`.
fn text_width(text: &[u8], size: f64) -> f64 {
    text.iter()
        .map(|code| f64::from(helvetica_width(*code)))
        .sum::<f64>()
        * size
        / 1000.0
}

/// `text` as lines of codes in `WinAnsiEncoding`, broken at spaces to fit `width` at
/// `size`, a word wider than a line between its characters; characters the encoding does
/// not have are left out, a tab counts as a space.
fn wrap(text: &str, size: f64, width: f64) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line: Vec<u8> = Vec::new();
        // Width of `line`, carried along so every character is measured once.
        let mut line_width = 0.0;
        let mut started = false;
        for word in paragraph.split([' ', '\t']) {
            let word: Vec<u8> = word
                .trim_end_matches('\r')
                .chars()
                .filter_map(win_ansi)
                .collect();
            let word_width = text_width(&word, size);
            if started {
                let joined_width = line_width + text_width(b" ", size) + word_width;
                if joined_width <= width {
                    line.push(b' ');
                    line.extend_from_slice(&word);
                    line_width = joined_width;
                    continue;
                }
                lines.push(std::mem::take(&mut line));
            }
            started = true;
            // A word wider than the line: as many characters as fit on each line, at
            // least one.
            line = Vec::new();
            line_width = 0.0;
            for code in word {
                let code_width = text_width(&[code], size);
                if !line.is_empty() && line_width + code_width > width {
                    lines.push(std::mem::take(&mut line));
                    line_width = 0.0;
                }
                line.push(code);
                line_width += code_width;
            }
        }
        lines.push(line);
    }
    lines
}

/// A PDF string of codes for a content stream.
fn content_string(codes: &[u8]) -> String {
    let mut out = String::with_capacity(codes.len() + 2);
    out.push('(');
    for code in codes {
        match code {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(*code));
            }
            32..=126 => out.push(char::from(*code)),
            _ => {
                let _ = write!(out, "\\{code:03o}");
            }
        }
    }
    out.push(')');
    out
}

/// A text box: its text in Helvetica in its color, broken at the width of the box and cut
/// off at its bottom, without frame or background (`TextBoxLayout`).
fn text_box(item: &EmbedAnnotation, rect: [f64; 4], font_size: f64, rotation: u16) -> Built {
    let rect = ordered(rect);
    let size = if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        12.0
    };
    let (width, height) = (rect[2] - rect[0], rect[3] - rect[1]);
    // The text stands upright on the displayed page: on a page turned by 90 or 270 degrees
    // the box is as wide there as it is high in the PDF.
    let (shown_width, shown_height) = match rotation {
        90 | 270 => (height, width),
        _ => (width, height),
    };
    let text = item.contents.as_deref().unwrap_or_default();
    let lines = wrap(text, size, (shown_width - 2.0 * TEXT_PADDING).max(1.0));
    let mut content = Content::default();
    content.raw("q /G0 gs");
    content.op(&[0.0, 0.0, shown_width, shown_height], "re");
    content.raw("W n BT");
    content.raw(&format!("/Helv {} Tf", num(size)));
    content.raw(&Content::fill_color(item.color));
    let mut baseline = shown_height - TEXT_PADDING - FIRST_BASELINE * size;
    for line in &lines {
        // Lines below the box are cut off.
        if baseline < -size {
            break;
        }
        if !line.is_empty() {
            content.op(&[1.0, 0.0, 0.0, 1.0, TEXT_PADDING, baseline], "Tm");
            content.raw(&format!("{} Tj", content_string(line)));
        }
        baseline -= LINE_HEIGHT * size;
    }
    content.raw("ET Q");
    let [r, g, b] = item.color;
    let helvetica = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    };
    let mut resources = with_states(vec![graphics_state(item.opacity, item.opacity, None)]);
    resources.set("Font", dictionary! { "Helv" => helvetica });
    Built {
        subtype: "FreeText",
        rect,
        bbox: [0.0, 0.0, shown_width, shown_height],
        matrix: upright(rotation),
        content: content.0,
        resources,
        fields: dictionary! {
            "DA" => Object::String(
                format!("/Helv {} Tf {} {} {} rg", num(size), num(r), num(g), num(b)).into_bytes(),
                StringFormat::Literal,
            ),
            "Q" => 0,
        },
    }
}

fn line_style(width: f64) -> Dictionary {
    dictionary! { "W" => Object::Real(crate::round(width)), "S" => "S" }
}

/// A finite line width above 0, else the line width of a new shape.
fn shape_width(width: f64) -> f64 {
    if width.is_finite() && width > 0.0 {
        width
    } else {
        2.0
    }
}

/// Rectangle or ellipse: its line in its color, round ends (`MarkupLayer.shapePath`).
fn area(item: &EmbedAnnotation, rect: [f64; 4], width: f64, ellipse: bool) -> Built {
    let rect = ordered(rect);
    let width = shape_width(width);
    let half = width / 2.0;
    let mut content = Content::default();
    content.raw("q /G0 gs");
    content.raw(&Content::stroke_color(item.color));
    content.op(&[width], "w");
    content.raw("1 J 1 j");
    if ellipse {
        content.ellipse(rect);
    } else {
        content.op(
            &[rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1]],
            "re",
        );
    }
    content.raw("S Q");
    let outer = [
        rect[0] - half,
        rect[1] - half,
        rect[2] + half,
        rect[3] + half,
    ];
    Built {
        subtype: if ellipse { "Circle" } else { "Square" },
        rect: outer,
        bbox: outer,
        matrix: None,
        content: content.0,
        resources: with_states(vec![graphics_state(item.opacity, item.opacity, None)]),
        fields: dictionary! {
            "BS" => line_style(width),
            "RD" => reals(&[half, half, half, half]),
        },
    }
}

/// The two ends of the open head of an arrow at `to`: 4 widths and 4 points long, 30
/// degrees to the line (`MarkupLayer.arrowHead`); `None` for a line without length.
fn arrow_head(from: (f64, f64), to: (f64, f64), width: f64) -> Option<[(f64, f64); 2]> {
    let (bx, by) = unit(from.0 - to.0, from.1 - to.1)?;
    let head = 4.0 * width + 4.0;
    let turned = |angle: f64| {
        let (sin, cos) = angle.sin_cos();
        (
            to.0 + head * (bx * cos - by * sin),
            to.1 + head * (bx * sin + by * cos),
        )
    };
    let angle = std::f64::consts::FRAC_PI_6;
    Some([turned(angle), turned(-angle)])
}

fn line_shape(item: &EmbedAnnotation, line: [f64; 4], width: f64, arrow: bool) -> Built {
    let width = shape_width(width);
    let from = (line[0], line[1]);
    let to = (line[2], line[3]);
    let mut content = Content::default();
    content.raw("q /G0 gs");
    content.raw(&Content::stroke_color(item.color));
    content.op(&[width], "w");
    content.raw("1 J 1 j");
    content.move_to(from);
    content.line_to(to);
    let mut points = vec![from, to];
    let head = if arrow {
        arrow_head(from, to, width)
    } else {
        None
    };
    if let Some([left, right]) = head {
        content.move_to(left);
        content.line_to(to);
        content.line_to(right);
        points.extend([left, right]);
    }
    content.raw("S Q");
    let rect = bounds(points, width / 2.0 + 1.0);
    let mut fields = dictionary! {
        "L" => reals(&line),
        "BS" => line_style(width),
    };
    if arrow {
        fields.set(
            "LE",
            vec![
                Object::Name(b"None".to_vec()),
                Object::Name(b"OpenArrow".to_vec()),
            ],
        );
    }
    Built {
        subtype: "Line",
        rect,
        bbox: rect,
        matrix: None,
        content: content.0,
        resources: with_states(vec![graphics_state(item.opacity, item.opacity, None)]),
        fields,
    }
}

fn ink_shape(item: &EmbedAnnotation, strokes: &[crate::EmbedStroke], pen: crate::InkPen) -> Built {
    let polygons = ink::outline(strokes, pen);
    let mut content = Content::default();
    content.raw("q /G0 gs");
    content.raw(&Content::fill_color(item.color));
    for polygon in &polygons {
        content.polygon(polygon);
    }
    content.raw(if polygons.is_empty() { "n Q" } else { "f Q" });
    let mut rect = bounds(polygons.iter().flatten().copied(), 0.5);
    if polygons.is_empty() {
        rect = bounds(
            strokes
                .iter()
                .flat_map(|stroke| stroke.points.iter().map(|p| (p.x, p.y))),
            0.5,
        );
    }
    let ink_list: Vec<Object> = strokes
        .iter()
        .map(|stroke| {
            let values: Vec<f64> = stroke.points.iter().flat_map(|p| [p.x, p.y]).collect();
            reals(&values)
        })
        .collect();
    let width = strokes
        .iter()
        .map(|stroke| stroke.width)
        .filter(|width| width.is_finite())
        .fold(0.0, f64::max);
    Built {
        subtype: "Ink",
        rect,
        bbox: rect,
        matrix: None,
        content: content.0,
        resources: with_states(vec![graphics_state(item.opacity, item.opacity, None)]),
        fields: dictionary! {
            "InkList" => ink_list,
            "BS" => line_style(width),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(-0.0001), "0");
        assert_eq!(num(12.345_67), "12.346");
        assert_eq!(num(f64::NAN), "0");
    }

    #[test]
    fn helvetica_widths_and_win_ansi() {
        assert_eq!(win_ansi('A').map(helvetica_width), Some(667));
        assert_eq!(win_ansi('ä').map(helvetica_width), Some(556));
        assert_eq!(win_ansi('€'), Some(128));
        assert_eq!(win_ansi('\u{2014}'), Some(151));
        assert_eq!(win_ansi('漢'), None);
        assert_eq!(content_string(b"a(b)\\"), "(a\\(b\\)\\\\)");
        assert_eq!(content_string(&[0xE4]), "(\\344)");
    }

    #[test]
    fn text_breaks_at_spaces_and_long_words_between_characters() {
        // "Hallo Welt" is 4.556 wide at size 1.
        assert_eq!(
            wrap("Hallo Welt", 1.0, 4.5),
            vec![b"Hallo".to_vec(), b"Welt".to_vec()]
        );
        assert_eq!(wrap("Hallo Welt", 1.0, 4.6), vec![b"Hallo Welt".to_vec()]);
        assert_eq!(
            wrap("eins\n\nzwei 漢", 1.0, 100.0),
            vec![b"eins".to_vec(), Vec::new(), b"zwei ".to_vec()]
        );
        let long = wrap("Donaudampfschiff", 1.0, 3.0);
        assert!(long.len() > 1);
        assert!(long.iter().all(|line| text_width(line, 1.0) <= 3.0));
        assert_eq!(long.concat(), b"Donaudampfschiff".to_vec());
    }

    #[test]
    fn arrow_heads_point_back_along_the_line() {
        let [left, right] = arrow_head((0.0, 0.0), (100.0, 0.0), 2.0).expect("head");
        // 12 points long, 30 degrees to the line.
        assert!((left.0 - (100.0 - 12.0 * 3f64.sqrt() / 2.0)).abs() < 1e-9);
        assert!((left.1.abs() - 6.0).abs() < 1e-9 && (left.1 + right.1).abs() < 1e-9);
        assert!(arrow_head((1.0, 1.0), (1.0, 1.0), 2.0).is_none());
    }
}
