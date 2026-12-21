//! Anchors of Amiscara Annotate: where a text markup lies, and finding it again.
//!
//! [`mark`] turns a selection in the page text of the engine into an [`Anchor`] (position:
//! page, character range, quads) and the selectors of the annotation (page and quote with
//! context). [`resolve`] finds the place again in the same version of the file: by the
//! stored anchor, else exactly by quote and context. [`locate`] looks for it in another
//! version of the file (#37): by an earlier position, by the quote on any page, by the
//! quote without white space and hyphens, and last a similar place as a suggestion.
//!
//! The rules for quote, context and quads are in `docs/anker.md`; the anchor itself in
//! `docs/datenkonzept.md`, section 5.2.

mod lines;
mod locate;
mod quads;
mod search;
mod text;

use std::fmt;

use annotate_engine::PageText;
use annotate_model::TextQuoteSelector;
use annotate_model::{Anchor, AnchorSource, FragmentSelector, InvalidAnchor, ObjectId};
use serde_json::Map;

pub use lines::{LineStep, TextLine, char_boundary, line_neighbor, page_lines, word_boundary};
pub use locate::{How, Located, PageSource, SIMILAR_PAGES, anchor_at, locate};
pub use quads::{line_rects, quads, same_line};
pub use search::{
    SIMILAR_MAX_CHARS, SIMILAR_MIN, SIMILAR_MIN_CHARS, Similar, find_quote_loose, find_similar,
};
pub use text::{Normalized, normalize};

use text::is_content;

/// Characters of context before and after the quote, counted in the normalised text.
pub const CONTEXT_CHARS: usize = 32;

/// `conformsTo` of the page selector of a PDF (RFC 3778, `page=<n>` from 1).
pub const PDF_FRAGMENT_SPEC: &str = "http://tools.ietf.org/rfc/rfc3778";

/// Why a selection cannot be marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorError {
    /// The range does not lie in the page text: start after end or end beyond `len`.
    OutOfRange { start: u32, end: u32, len: usize },
    /// The range holds no drawn character besides white space.
    EmptySelection,
    /// The anchor breaks a rule of the data model (for example no character has a box,
    /// so there is no quad).
    Invalid(InvalidAnchor),
}

impl fmt::Display for AnchorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange { start, end, len } => write!(
                f,
                "range {start}..{end} does not lie in a page text of {len} characters"
            ),
            Self::EmptySelection => write!(f, "the selection holds no drawn character"),
            Self::Invalid(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for AnchorError {}

/// A marked selection: the anchor for this version of the file and the selectors of the
/// annotation.
#[derive(Debug, Clone, PartialEq)]
pub struct Marked {
    /// Position in this version, `source` [`AnchorSource::Created`].
    pub anchor: Anchor,
    /// `page=<n>` from 1.
    pub page_selector: FragmentSelector,
    /// Quote with up to [`CONTEXT_CHARS`] characters of context on each side.
    pub quote: TextQuoteSelector,
}

/// Marks the characters `start..end` (end exclusive) of `text`, the text of page `page`
/// (from 0) of the file version `sha256`, for `annotation`. `engine` names the engine and
/// version, for example [`annotate_engine::PDFIUM_VERSION`].
///
/// The range is cut to its first and last drawn character that is no white space. The
/// quote is the normalised text of the cut range, the context the normalised text before
/// and after it (see [`normalize`]).
///
/// # Errors
///
/// [`AnchorError::OutOfRange`] for a range outside the text, [`AnchorError::EmptySelection`]
/// if nothing drawn is left after cutting, [`AnchorError::Invalid`] if the anchor breaks a
/// rule of the data model.
pub fn mark(
    text: &PageText,
    page: u32,
    start: u32,
    end: u32,
    annotation: ObjectId,
    sha256: &str,
    engine: &str,
) -> Result<Marked, AnchorError> {
    let len = text.chars.len();
    let out_of_range = AnchorError::OutOfRange { start, end, len };
    let (from, to) = match (usize::try_from(start), usize::try_from(end)) {
        (Ok(from), Ok(to)) if from <= to && to <= len => (from, to),
        _ => return Err(out_of_range),
    };
    let selected = &text.chars[from..to];
    let first = selected
        .iter()
        .position(is_content)
        .ok_or(AnchorError::EmptySelection)?;
    let last = selected
        .iter()
        .rposition(is_content)
        .ok_or(AnchorError::EmptySelection)?;
    let (from, to) = (from + first, from + last + 1);

    let normalized = Normalized::of_page(text);
    // Both ends are content characters, so both are in the normalised text.
    let (Some(begin), Some(finish)) =
        (normalized.position_of(from), normalized.position_of(to - 1))
    else {
        return Err(AnchorError::EmptySelection);
    };
    let finish = finish + 1;
    let exact: String = normalized.chars[begin..finish].iter().collect();
    let prefix: String = normalized.chars[begin.saturating_sub(CONTEXT_CHARS)..begin]
        .iter()
        .collect();
    let suffix: String = normalized.chars
        [finish..(finish + CONTEXT_CHARS).min(normalized.chars.len())]
        .iter()
        .collect();

    let chars = [index_u32(from)?, index_u32(to)?];
    let anchor = Anchor {
        annotation,
        sha256: sha256.to_owned(),
        page,
        quads: quads(text, from, to),
        chars,
        engine: engine.to_owned(),
        source: AnchorSource::Created,
        extra: Map::new(),
    };
    anchor.validate().map_err(AnchorError::Invalid)?;
    Ok(Marked {
        anchor,
        page_selector: page_selector(page),
        quote: TextQuoteSelector {
            exact,
            prefix: non_empty(prefix),
            suffix: non_empty(suffix),
            extra: Map::new(),
        },
    })
}

/// The page selector of page `page` (from 0): `page=<page + 1>` after RFC 3778.
#[must_use]
pub fn page_selector(page: u32) -> FragmentSelector {
    FragmentSelector {
        conforms_to: Some(PDF_FRAGMENT_SPEC.to_owned()),
        value: format!("page={}", u64::from(page) + 1),
        extra: Map::new(),
    }
}

fn index_u32(index: usize) -> Result<u32, AnchorError> {
    u32::try_from(index)
        .map_err(|_| AnchorError::Invalid(InvalidAnchor("page text too long".into())))
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// Finds the quote on the page: every place where the normalised `exact`, without white
/// space at its edges, stands in the normalised page text, the one whose surroundings
/// agree most with the context. White space at the edges of `exact` counts as the end of
/// `prefix` and the start of `suffix`. The
/// score of a place is the number of characters that end it like `prefix` plus those that
/// follow it like `suffix`; on a tie the first place wins. Returns the character range in
/// [`PageText::chars`], end exclusive, or `None` if `exact` is empty or not on the page.
#[must_use]
pub fn find_quote(text: &PageText, quote: &TextQuoteSelector) -> Option<[u32; 2]> {
    let raw = normalize(&quote.exact);
    let exact: Vec<char> = raw.trim_matches(' ').chars().collect();
    if exact.is_empty() {
        return None;
    }
    // White space at the edges of `exact` is compared as part of the context.
    let lead = if raw.starts_with(' ') { " " } else { "" };
    let trail = if raw.ends_with(' ') { " " } else { "" };
    let prefix = quote.prefix.as_deref().unwrap_or_default().to_owned() + lead;
    let suffix = trail.to_owned() + quote.suffix.as_deref().unwrap_or_default();
    let prefix: Vec<char> = normalize(&prefix).chars().collect();
    let suffix: Vec<char> = normalize(&suffix).chars().collect();
    let normalized = Normalized::of_page(text);
    let at = search::best_place(&normalized.chars, &exact, &prefix, &suffix)?;
    let start = normalized.source[at];
    let end = normalized.source[at + exact.len() - 1] + 1;
    Some([u32::try_from(start).ok()?, u32::try_from(end).ok()?])
}

/// The boundary between two characters of `text` at the point `x`, `y` in points of the
/// displayed page, for a selection: from 0 (before the first character) to the number of
/// characters (after the last).
///
/// A character whose box contains the point decides, the first in the order of the page:
/// in the left half of the box the boundary before it, in the right half the one after it.
/// Else the character whose box is nearest decides the same way by the middle of its box,
/// if it is at most `tolerance` points away; a negative or invalid tolerance counts as 0.
/// Characters without a box (generated ones) never decide. `None` without such a
/// character, also for invalid coordinates.
#[must_use]
pub fn position_at(text: &PageText, x: f32, y: f32, tolerance: f32) -> Option<u32> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.0
    };
    let boxed = text
        .chars
        .iter()
        .enumerate()
        .filter_map(|(index, c)| c.bounds.map(|bounds| (index, bounds)));
    let inside = boxed
        .clone()
        .find(|(_, bounds)| distance(bounds, x, y) == 0.0);
    let (index, bounds) = inside.or_else(|| {
        boxed
            .map(|(index, bounds)| (distance(&bounds, x, y), index, bounds))
            .filter(|(d, _, _)| *d <= tolerance)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, index, bounds)| (index, bounds))
    })?;
    let after = x >= f32::midpoint(bounds.left, bounds.right);
    u32::try_from(index + usize::from(after)).ok()
}

/// Distance in points from the point `x`, `y` to `rect`, 0 inside it and on its edge.
fn distance(rect: &annotate_engine::Rect, x: f32, y: f32) -> f32 {
    let dx = (rect.left - x).max(x - rect.right).max(0.0);
    let dy = (rect.top - y).max(y - rect.bottom).max(0.0);
    dx.hypot(dy)
}

/// Where an annotation lies on a page of the same file version.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolution {
    /// The stored anchor still holds: same page, its range in the text and quoting `exact`.
    /// Its quads apply as they are.
    Exact { chars: [u32; 2] },
    /// Found again by quote and context, with new quads.
    Found {
        chars: [u32; 2],
        quads: Vec<[f64; 8]>,
    },
    /// The quote is not on this page.
    NotFound,
}

/// Finds an annotation on page `page` (from 0) whose text is `text`, by its `quote` and,
/// if given, its anchor `stored` for this file version. The caller passes the anchor that
/// belongs to the local version; this function does not compare `sha256`.
///
/// The stored anchor holds if it is on this page, its range lies in the text and the range
/// quotes `exact`. An anchor that `engine`, the engine reading `text`, computed holds even
/// if the quote changed since: the same engine reads the same file the same way, and the
/// quote of an annotation placed anew in a later version names the text there (#37).
#[must_use]
pub fn resolve(
    text: &PageText,
    page: u32,
    quote: &TextQuoteSelector,
    stored: Option<&Anchor>,
    engine: &str,
) -> Resolution {
    if let Some(anchor) = stored
        && anchor.page == page
        && (quotes(text, anchor.chars, &quote.exact)
            || (anchor.engine == engine && in_text(text, anchor.chars)))
    {
        return Resolution::Exact {
            chars: anchor.chars,
        };
    }
    match find_quote(text, quote) {
        Some(chars) => Resolution::Found {
            chars,
            quads: quads(text, chars[0] as usize, chars[1] as usize),
        },
        None => Resolution::NotFound,
    }
}

/// Whether the non-empty range `chars` lies in `text`.
fn in_text(text: &PageText, [start, end]: [u32; 2]) -> bool {
    match (usize::try_from(start), usize::try_from(end)) {
        (Ok(start), Ok(end)) => start < end && end <= text.chars.len(),
        _ => false,
    }
}

/// Whether the characters `chars` of `text` lie in it and their normalised text is the
/// normalised `exact`, both without white space at the ends.
pub(crate) fn quotes(text: &PageText, [start, end]: [u32; 2], exact: &str) -> bool {
    let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else {
        return false;
    };
    if start > end || end > text.chars.len() {
        return false;
    }
    let range: String = text.chars[start..end]
        .iter()
        .map(|c| if c.generated { ' ' } else { c.ch })
        .collect();
    let wanted = normalize(exact);
    let wanted = wanted.trim_matches(' ');
    !wanted.is_empty() && normalize(&range).trim_matches(' ') == wanted
}

#[cfg(test)]
mod tests;
