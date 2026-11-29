//! Anchoring again: where an annotation lies in another version of the file (#37,
//! `docs/anker.md`, section „Neu verankern“).

use std::sync::Arc;

use annotate_engine::PageText;
use annotate_model::{Anchor, AnchorSource, InvalidAnchor, ObjectId, TextQuoteSelector};
use serde_json::Map;

use crate::search::{find_quote_loose, find_similar};
use crate::{AnchorError, find_quote, quads, quotes};

/// Pages on each side of the start page that the search for a similar place reads.
pub const SIMILAR_PAGES: u32 = 2;

/// The pages of a version of the file, as [`locate`] reads them.
pub trait PageSource {
    /// Number of pages.
    fn page_count(&self) -> u32;
    /// The text of `page` (from 0); `None` if it cannot be read.
    fn text(&self, page: u32) -> Option<Arc<PageText>>;
}

/// How [`locate`] found a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// The range of an anchor of another version still quotes the text on its page.
    Position,
    /// The quote stands on a page, the context chose among equal places.
    Quote,
    /// The quote stands on a page without white space and hyphens compared.
    Loose,
}

/// Where an annotation lies in a version of the file.
#[derive(Debug, Clone, PartialEq)]
pub enum Located {
    /// Found with the text of the quote: anchoring there is safe.
    Found {
        page: u32,
        chars: [u32; 2],
        quads: Vec<[f64; 8]>,
        how: How,
    },
    /// Not found, but a similar place near the start page: a suggestion only.
    Similar {
        page: u32,
        chars: [u32; 2],
        quads: Vec<[f64; 8]>,
        similarity: f64,
        text: String,
    },
    /// Neither found nor similar.
    NotFound,
}

/// The pages from `start` outward: `start`, `start - 1`, `start + 1`, `start - 2`, … up to
/// `reach` pages on each side, only pages from 0 to `count - 1`.
fn outward(start: u32, count: u32, reach: u32) -> impl Iterator<Item = u32> {
    let below = start;
    let above = count.saturating_sub(start + 1);
    let steps = below.max(above).min(reach);
    std::iter::once(start).chain((1..=steps).flat_map(move |step| {
        let lower = start.checked_sub(step);
        let upper = start.checked_add(step).filter(|page| *page < count);
        lower.into_iter().chain(upper)
    }))
}

/// Looks for the annotation with `quote` in the version of the file that `source` reads.
/// `start` is the page (from 0) it lay on before, `previous` its anchors in other
/// versions. The order:
///
/// 1. An anchor of `previous` whose page exists and whose range quotes the normalised
///    `exact` there ([`How::Position`]).
/// 2. [`find_quote`] on `start`, then on the pages around it outward, the lower page first
///    at the same distance; the first page with a hit wins ([`How::Quote`]).
/// 3. The same with [`find_quote_loose`] ([`How::Loose`]).
/// 4. [`find_similar`] on `start` and [`SIMILAR_PAGES`] pages on each side; the most
///    similar place, on a tie the first in the same order ([`Located::Similar`]).
///
/// A `start` beyond the last page counts as the last page. A page that cannot be read is
/// passed over. Quads are computed from the text of the page found.
#[must_use]
pub fn locate(
    source: &dyn PageSource,
    quote: &TextQuoteSelector,
    start: u32,
    previous: &[Anchor],
) -> Located {
    let count = source.page_count();
    if count == 0 {
        return Located::NotFound;
    }
    let start = start.min(count - 1);
    let found = |page: u32, text: &PageText, chars: [u32; 2], how: How| Located::Found {
        page,
        chars,
        quads: quads(text, chars[0] as usize, chars[1] as usize),
        how,
    };
    for anchor in previous {
        if anchor.page >= count {
            continue;
        }
        if let Some(text) = source.text(anchor.page)
            && quotes(&text, anchor.chars, &quote.exact)
        {
            return found(anchor.page, &text, anchor.chars, How::Position);
        }
    }
    for page in outward(start, count, count) {
        if let Some(text) = source.text(page)
            && let Some(chars) = find_quote(&text, quote)
        {
            return found(page, &text, chars, How::Quote);
        }
    }
    for page in outward(start, count, count) {
        if let Some(text) = source.text(page)
            && let Some(chars) = find_quote_loose(&text, quote)
        {
            return found(page, &text, chars, How::Loose);
        }
    }
    let mut best: Option<Located> = None;
    let mut top = 0.0;
    for page in outward(start, count, SIMILAR_PAGES) {
        let Some(text) = source.text(page) else {
            continue;
        };
        let Some(similar) = find_similar(&text, quote) else {
            continue;
        };
        if best.is_none() || similar.similarity > top {
            top = similar.similarity;
            best = Some(Located::Similar {
                page,
                chars: similar.chars,
                quads: quads(&text, similar.chars[0] as usize, similar.chars[1] as usize),
                similarity: similar.similarity,
                text: similar.text,
            });
        }
    }
    best.unwrap_or(Located::NotFound)
}

/// The anchor of `annotation` at the characters `chars` of `text`, the text of page `page`
/// of the file version `sha256`, computed by `engine`, with `source`.
///
/// # Errors
///
/// [`AnchorError::OutOfRange`] for a range outside the text, [`AnchorError::Invalid`] if
/// the anchor breaks a rule of the data model (for example no character with a box).
pub fn anchor_at(
    text: &PageText,
    page: u32,
    chars: [u32; 2],
    annotation: ObjectId,
    sha256: &str,
    engine: &str,
    source: AnchorSource,
) -> Result<Anchor, AnchorError> {
    let len = text.chars.len();
    let [start, end] = chars;
    let out_of_range = AnchorError::OutOfRange { start, end, len };
    let (from, to) = match (usize::try_from(start), usize::try_from(end)) {
        (Ok(from), Ok(to)) if from <= to && to <= len => (from, to),
        _ => return Err(out_of_range),
    };
    let anchor = Anchor {
        annotation,
        sha256: sha256.to_owned(),
        page,
        quads: quads(text, from, to),
        chars,
        engine: engine.to_owned(),
        source,
        extra: Map::new(),
    };
    anchor
        .validate()
        .map_err(|InvalidAnchor(detail)| AnchorError::Invalid(InvalidAnchor(detail)))?;
    Ok(anchor)
}

#[cfg(test)]
mod tests {
    use super::outward;

    #[test]
    fn pages_go_outward_lower_first() {
        assert_eq!(
            outward(3, 10, 10).collect::<Vec<_>>(),
            [3, 2, 4, 1, 5, 0, 6, 7, 8, 9]
        );
        assert_eq!(outward(0, 3, 10).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(outward(2, 3, 10).collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(outward(5, 10, 2).collect::<Vec<_>>(), [5, 4, 6, 3, 7]);
        assert_eq!(outward(0, 1, 2).collect::<Vec<_>>(), [0]);
    }
}
