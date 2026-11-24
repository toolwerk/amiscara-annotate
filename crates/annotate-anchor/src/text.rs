//! The page text with unified white space, the form quote and context are taken from.
//!
//! Rule (`docs/anker.md`): characters the engine generated and white space are white space,
//! and every run of white space becomes one `' '`. U+0002, which PDFium reports for a
//! hyphen at the end of a line, becomes `'-'`. Other control characters below U+0020 are
//! dropped. Nothing else changes, in particular no Unicode normalisation. The same rule
//! applies to strings, without generated characters.

use annotate_engine::{PageText, TextChar};

/// What a character of the page text contributes to the normalised text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// White space: joins a run that becomes one `' '`.
    Space,
    /// Left out.
    Dropped,
    /// This character.
    Char(char),
}

/// PDFium's code for a hyphen at the end of a line.
const LINE_END_HYPHEN: char = '\u{2}';

/// How `ch` counts in the normalised text.
pub(crate) fn kind_of(ch: char) -> Kind {
    if ch == LINE_END_HYPHEN {
        Kind::Char('-')
    } else if ch.is_whitespace() {
        Kind::Space
    } else if u32::from(ch) < 0x20 {
        Kind::Dropped
    } else {
        Kind::Char(ch)
    }
}

/// How a character of the page text counts: generated ones are white space.
pub(crate) fn kind_of_text_char(c: &TextChar) -> Kind {
    if c.generated {
        Kind::Space
    } else {
        kind_of(c.ch)
    }
}

/// Whether a character of the page text is drawn content: not generated, no white space
/// and not dropped. A selection is cut to such characters.
pub(crate) fn is_content(c: &TextChar) -> bool {
    matches!(kind_of_text_char(c), Kind::Char(_))
}

/// The normalised page text, with the index in [`PageText::chars`] of each character.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Normalized {
    /// The normalised characters.
    pub chars: Vec<char>,
    /// Index in [`PageText::chars`] of each character in `chars`; for a `' '` the first
    /// character of its run.
    pub source: Vec<usize>,
}

impl Normalized {
    /// Normalises the whole page text.
    #[must_use]
    pub fn of_page(text: &PageText) -> Self {
        let mut out = Self::default();
        for (index, c) in text.chars.iter().enumerate() {
            out.push(kind_of_text_char(c), index);
        }
        out
    }

    fn push(&mut self, kind: Kind, index: usize) {
        match kind {
            Kind::Dropped => {}
            Kind::Space => {
                if self.chars.last() != Some(&' ') {
                    self.chars.push(' ');
                    self.source.push(index);
                }
            }
            Kind::Char(ch) => {
                self.chars.push(ch);
                self.source.push(index);
            }
        }
    }

    /// The normalised text as a string.
    #[must_use]
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// Index in `chars` of the character that comes from page index `index`, if one does.
    #[must_use]
    pub fn position_of(&self, index: usize) -> Option<usize> {
        self.source.binary_search(&index).ok()
    }
}

/// Normalises a string by the same rule as the page text.
#[must_use]
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match kind_of(ch) {
            Kind::Dropped => {}
            Kind::Space => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            Kind::Char(ch) => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(ch: char) -> TextChar {
        TextChar {
            ch,
            bounds: None,
            generated: false,
        }
    }

    fn generated(ch: char) -> TextChar {
        TextChar {
            ch,
            bounds: None,
            generated: true,
        }
    }

    #[test]
    fn unifies_white_space_and_keeps_the_way_back() {
        let text = PageText {
            chars: vec![
                drawn('a'),
                generated('\r'),
                generated('\n'),
                drawn(' '),
                drawn('b'),
                drawn('\u{2}'),
                generated('\r'),
                generated('\n'),
                drawn('c'),
                drawn('\u{1}'),
                drawn('\t'),
                drawn('d'),
                generated('x'),
            ],
            frame: Default::default(),
        };
        let normalized = Normalized::of_page(&text);
        assert_eq!(normalized.text(), "a b- c d ");
        assert_eq!(normalized.source, [0, 1, 4, 5, 6, 8, 10, 11, 12]);
        assert_eq!(normalized.position_of(4), Some(2));
        assert_eq!(normalized.position_of(2), None, "inside a run");
        assert_eq!(normalized.position_of(9), None, "dropped");
    }

    #[test]
    fn strings_follow_the_same_rule() {
        assert_eq!(normalize("a\r\n  b\u{2}\nc\u{7}d"), "a b- cd");
        assert_eq!(normalize(" \u{a0}x\u{3000}"), " x ");
        // No Unicode normalisation: a decomposed umlaut stays decomposed.
        assert_eq!(normalize("u\u{308}"), "u\u{308}");
        assert_eq!(normalize(""), "");
    }
}
