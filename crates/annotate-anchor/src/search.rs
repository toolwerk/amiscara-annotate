//! Searching a quote on a page beyond the exact match (#37, `docs/anker.md`, section
//! „Neu verankern“): without white space and hyphens, and a similar place as a suggestion.

use annotate_engine::PageText;
use annotate_model::TextQuoteSelector;

use crate::text::{Normalized, normalize};

/// Similarity a similar place needs at least to be suggested: 1 minus the edit distance
/// over the length of the quote.
pub const SIMILAR_MIN: f64 = 0.8;

/// Quotes shorter than this (normalised, without white space at the edges) get no similar
/// place: a short word is similar to too much.
pub const SIMILAR_MIN_CHARS: usize = 4;

/// Quotes longer than this get no similar place: the search costs the length of the quote
/// times the length of the page.
pub const SIMILAR_MAX_CHARS: usize = 1000;

/// The place among all where `exact` stands in `page` whose surroundings agree most with
/// the context: the number of characters that end it like `prefix` plus those that follow
/// it like `suffix`. On a tie the first place wins. `None` if `exact` is empty or not in
/// `page`.
pub(crate) fn best_place(
    page: &[char],
    exact: &[char],
    prefix: &[char],
    suffix: &[char],
) -> Option<usize> {
    if exact.is_empty() {
        return None;
    }
    let mut best: Option<(usize, usize)> = None;
    for at in 0..page.len().saturating_sub(exact.len() - 1) {
        if page[at..at + exact.len()] != exact[..] {
            continue;
        }
        let before = page[..at]
            .iter()
            .rev()
            .zip(prefix.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let after = page[at + exact.len()..]
            .iter()
            .zip(suffix.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let score = before + after;
        if best.is_none_or(|(_, top)| score > top) {
            best = Some((at, score));
        }
    }
    best.map(|(at, _)| at)
}

/// Whether `ch` counts in the loose comparison: white space and hyphens do not.
fn loose(ch: char) -> bool {
    ch != ' ' && ch != '-'
}

fn loose_chars(text: &str) -> Vec<char> {
    normalize(text).chars().filter(|ch| loose(*ch)).collect()
}

/// Finds the quote like [`crate::find_quote`], but compares quote, context and page without
/// white space and hyphens. So a word divided at the end of a line (`com-pile`) finds the
/// word in one piece (`compile`) and the other way round, and words joined by a line break
/// find themselves where the break moved. Returns the character range in
/// [`PageText::chars`], end exclusive, from the first to the last compared character.
#[must_use]
pub fn find_quote_loose(text: &PageText, quote: &TextQuoteSelector) -> Option<[u32; 2]> {
    let exact = loose_chars(&quote.exact);
    if exact.is_empty() {
        return None;
    }
    let prefix = loose_chars(quote.prefix.as_deref().unwrap_or_default());
    let suffix = loose_chars(quote.suffix.as_deref().unwrap_or_default());
    let normalized = Normalized::of_page(text);
    // Index in the normalised text of every character that counts.
    let kept: Vec<usize> = normalized
        .chars
        .iter()
        .enumerate()
        .filter(|(_, ch)| loose(**ch))
        .map(|(index, _)| index)
        .collect();
    let page: Vec<char> = kept.iter().map(|&index| normalized.chars[index]).collect();
    let at = best_place(&page, &exact, &prefix, &suffix)?;
    let start = normalized.source[kept[at]];
    let end = normalized.source[kept[at + exact.len() - 1]] + 1;
    Some([u32::try_from(start).ok()?, u32::try_from(end).ok()?])
}

/// A place on a page whose text is similar to a quote.
#[derive(Debug, Clone, PartialEq)]
pub struct Similar {
    /// Character range in [`PageText::chars`], end exclusive.
    pub chars: [u32; 2],
    /// 1 minus the edit distance over the length of the quote, from [`SIMILAR_MIN`] to 1.
    pub similarity: f64,
    /// The normalised text of the place.
    pub text: String,
}

/// One cell of the search: the edit distance and where the matching part of the page
/// starts.
#[derive(Clone, Copy)]
struct Cell {
    distance: usize,
    start: usize,
}

/// Finds the place of the page most similar to the normalised `exact` of `quote`, without
/// white space at its edges: the part of the page with the smallest edit distance
/// (Levenshtein: inserting, dropping or changing one character costs 1) to it. Only for
/// quotes of [`SIMILAR_MIN_CHARS`] to [`SIMILAR_MAX_CHARS`] characters, and only if the
/// similarity reaches [`SIMILAR_MIN`]. The place is cut to characters that are no white
/// space. On a tie the first place wins. `None` otherwise, also for an empty page.
#[must_use]
pub fn find_similar(text: &PageText, quote: &TextQuoteSelector) -> Option<Similar> {
    let raw = normalize(&quote.exact);
    let exact: Vec<char> = raw.trim_matches(' ').chars().collect();
    if !(SIMILAR_MIN_CHARS..=SIMILAR_MAX_CHARS).contains(&exact.len()) {
        return None;
    }
    let normalized = Normalized::of_page(text);
    let page = &normalized.chars;
    let m = exact.len();
    // Column over the quote for the page position before `j`; row 0 matches anywhere.
    let mut column: Vec<Cell> = (0..=m)
        .map(|i| Cell {
            distance: i,
            start: 0,
        })
        .collect();
    let mut best: Option<(usize, usize, usize)> = None;
    for (j, ch) in page.iter().enumerate() {
        let mut next = Vec::with_capacity(m + 1);
        next.push(Cell {
            distance: 0,
            start: j + 1,
        });
        for i in 1..=m {
            let cost = usize::from(exact[i - 1] != *ch);
            let diagonal = Cell {
                distance: column[i - 1].distance + cost,
                start: column[i - 1].start,
            };
            let up = Cell {
                distance: next[i - 1].distance + 1,
                start: next[i - 1].start,
            };
            let left = Cell {
                distance: column[i].distance + 1,
                start: column[i].start,
            };
            let mut cell = diagonal;
            for other in [up, left] {
                if other.distance < cell.distance {
                    cell = other;
                }
            }
            next.push(cell);
        }
        let end = next[m];
        if best.is_none_or(|(distance, _, _)| end.distance < distance) {
            best = Some((end.distance, end.start, j + 1));
        }
        column = next;
    }
    let (distance, mut start, mut end) = best?;
    #[allow(
        clippy::cast_precision_loss,
        reason = "lengths of at most a thousand characters"
    )]
    let similarity = 1.0 - distance as f64 / m as f64;
    if similarity < SIMILAR_MIN {
        return None;
    }
    while start < end && page[start] == ' ' {
        start += 1;
    }
    while end > start && page[end - 1] == ' ' {
        end -= 1;
    }
    if start == end {
        return None;
    }
    let first = normalized.source[start];
    let last = normalized.source[end - 1] + 1;
    Some(Similar {
        chars: [u32::try_from(first).ok()?, u32::try_from(last).ok()?],
        similarity,
        text: page[start..end].iter().collect(),
    })
}
