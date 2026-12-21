//! Lines of the page text and steps through it, for reading aloud and for selecting with
//! the keyboard (`docs/barrierefreiheit.md`).
//!
//! All positions are boundaries between two characters of [`PageText::chars`], from 0 to
//! their number, as [`crate::position_at`] returns them.

use std::ops::Range;

use annotate_engine::{PageText, Rect, TextChar};

use crate::quads::same_line;
use crate::text::{Kind, kind_of_text_char};

/// A line of the page text.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    /// Index of its first character.
    pub start: u32,
    /// Index after its last character; white space at the end belongs to the line.
    pub end: u32,
    /// Box of its characters in points of the displayed page.
    pub rect: Rect,
    /// Exactly one character per character `start..end`: white space and what the engine
    /// inserted as `' '`, a hyphen at the end of a line as `'-'`.
    pub text: String,
    /// Left and right edge of every character, two values each. A character without a box
    /// stands without width at the right edge of the one before it.
    pub edges: Vec<f32>,
}

/// Where a step of one line ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineStep {
    /// The new position.
    pub index: u32,
    /// The horizontal position the step kept, to hand to the next step, so that short
    /// lines on the way do not lose it.
    pub x: f32,
}

/// The lines of `text` in the order of the engine, built like [`crate::line_rects`].
/// Characters without a box belong to the line before them, at the start to the first
/// line, so the lines cover the whole text without gaps. Empty for a page without boxes.
#[must_use]
pub fn page_lines(text: &PageText) -> Vec<TextLine> {
    spans(text)
        .into_iter()
        .filter_map(|(range, rect)| {
            let chars = &text.chars[range.clone()];
            let mut right = rect.left;
            let mut edges = Vec::with_capacity(chars.len() * 2);
            for c in chars {
                let left = c.bounds.map_or(right, |b| b.left);
                right = c.bounds.map_or(right, |b| b.right);
                edges.extend([left, right]);
            }
            Some(TextLine {
                start: u32::try_from(range.start).ok()?,
                end: u32::try_from(range.end).ok()?,
                rect,
                text: chars.iter().map(shown).collect(),
                edges,
            })
        })
        .collect()
}

/// The next position after `index` a cursor stops at (`forward`), or the one before it.
/// A run of white space is one step, and so is a character with its combining marks.
#[must_use]
pub fn char_boundary(text: &PageText, index: u32, forward: bool) -> u32 {
    let chars = &text.chars;
    let mut at = clamp(text, index);
    if forward {
        if at < chars.len() {
            let space = is_space(&chars[at]);
            at += 1;
            while at < chars.len()
                && (if space {
                    is_space(&chars[at])
                } else {
                    is_mark(chars[at].ch)
                })
            {
                at += 1;
            }
        }
    } else if at > 0 {
        at -= 1;
        if is_space(&chars[at]) {
            while at > 0 && is_space(&chars[at - 1]) {
                at -= 1;
            }
        } else {
            while at > 0 && is_mark(chars[at].ch) {
                at -= 1;
            }
        }
    }
    u32::try_from(at).unwrap_or(index)
}

/// The end of the word at or after `index` (`forward`), or the start of the word before it;
/// without another word the end or the start of the text.
#[must_use]
pub fn word_boundary(text: &PageText, index: u32, forward: bool) -> u32 {
    let chars = &text.chars;
    let mut at = clamp(text, index);
    if forward {
        while at < chars.len() && !in_word(&chars[at]) {
            at += 1;
        }
        while at < chars.len() && in_word(&chars[at]) {
            at += 1;
        }
    } else {
        while at > 0 && !in_word(&chars[at - 1]) {
            at -= 1;
        }
        while at > 0 && in_word(&chars[at - 1]) {
            at -= 1;
        }
    }
    u32::try_from(at).unwrap_or(index)
}

/// The position in the line below (`down`) or above the line of `index`, nearest to `x`, or
/// to the horizontal position of `index` without it. Lines follow the order of the engine;
/// parts of the same line, cut by a wide gap, are passed over. `None` at the edge of the
/// page and on a page without boxes.
#[must_use]
pub fn line_neighbor(text: &PageText, index: u32, down: bool, x: Option<f32>) -> Option<LineStep> {
    let spans = spans(text);
    let at = clamp(text, index);
    let mut current = spans
        .iter()
        .position(|(range, _)| at < range.end)
        .or_else(|| spans.len().checked_sub(1))?;
    let x = x.filter(|x| x.is_finite());
    // Without a break between two lines, as after a hyphen, the end of one is the start of
    // the next; the kept position tells on which of them the last step ended.
    if let Some(x) = x
        && current > 0
        && spans[current].0.start == at
        && let Some(end) = text.chars[at - 1].bounds
        && let Some(start) = text.chars.get(at).and_then(|c| c.bounds)
        && (end.right - x).abs() < (start.left - x).abs()
    {
        current -= 1;
    }
    let x = x.or_else(|| x_of(&text.chars, &spans[current].0, at))?;
    let beside = |(_, rect): &&(Range<usize>, Rect)| !same_row(&spans[current].1, rect);
    let (range, _) = if down {
        spans[current + 1..].iter().find(beside)
    } else {
        spans[..current].iter().rev().find(beside)
    }?;
    let nearest = range
        .clone()
        .filter_map(|i| text.chars[i].bounds.map(|b| (i, b)))
        .flat_map(|(i, b)| [(i, b.left), (i + 1, b.right)])
        .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))?;
    Some(LineStep {
        index: u32::try_from(nearest.0).ok()?,
        x,
    })
}

/// Character ranges and boxes of the lines, see [`page_lines`].
fn spans(text: &PageText) -> Vec<(Range<usize>, Rect)> {
    let mut spans: Vec<(Range<usize>, Rect)> = Vec::new();
    for (index, c) in text.chars.iter().enumerate() {
        let Some(bounds) = c.bounds else { continue };
        if let Some((_, line)) = spans.last_mut()
            && same_line(line, &bounds)
        {
            line.left = line.left.min(bounds.left);
            line.top = line.top.min(bounds.top);
            line.right = line.right.max(bounds.right);
            line.bottom = line.bottom.max(bounds.bottom);
        } else {
            let start = if let Some((range, _)) = spans.last_mut() {
                range.end = index;
                index
            } else {
                0
            };
            spans.push((start..index, bounds));
        }
    }
    if let Some((range, _)) = spans.last_mut() {
        range.end = text.chars.len();
    }
    spans
}

/// Whether two boxes stand beside each other, on the same height.
fn same_row(a: &Rect, b: &Rect) -> bool {
    let overlap = a.bottom.min(b.bottom) - a.top.max(b.top);
    overlap >= 0.5 * a.height().min(b.height())
}

/// Horizontal position of the boundary `at` in the line `range`: the left edge of the
/// character after it, else the right edge of the nearest one before it.
fn x_of(chars: &[TextChar], range: &Range<usize>, at: usize) -> Option<f32> {
    let after = chars.get(at).filter(|_| range.contains(&at));
    after
        .and_then(|c| c.bounds)
        .map(|b| b.left)
        .or_else(|| {
            (range.start..at.min(range.end))
                .rev()
                .find_map(|i| chars[i].bounds)
                .map(|b| b.right)
        })
        .or_else(|| range.clone().find_map(|i| chars[i].bounds).map(|b| b.left))
}

fn clamp(text: &PageText, index: u32) -> usize {
    usize::try_from(index)
        .unwrap_or(usize::MAX)
        .min(text.chars.len())
}

fn shown(c: &TextChar) -> char {
    match kind_of_text_char(c) {
        Kind::Char(ch) => ch,
        Kind::Space | Kind::Dropped => ' ',
    }
}

fn is_space(c: &TextChar) -> bool {
    !matches!(kind_of_text_char(c), Kind::Char(_))
}

fn in_word(c: &TextChar) -> bool {
    match kind_of_text_char(c) {
        Kind::Char(ch) => ch.is_alphanumeric() || ch == '_' || is_mark(ch),
        Kind::Space | Kind::Dropped => false,
    }
}

/// Combining marks PDFs set after their letter, as in a decomposed umlaut.
fn is_mark(ch: char) -> bool {
    matches!(ch, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}')
}
