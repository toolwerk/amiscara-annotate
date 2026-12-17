//! Text of an annotation: PDF text strings, the time `/M`, and a note in Markdown as plain
//! text (`/Contents`) and rich text (`/RC`, XHTML with `<p>`, `<b>` and `<i>`).

use lopdf::{Object, StringFormat};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

/// `text` as a PDF text string: the bytes for printable ASCII and line breaks, else
/// UTF-16BE with a byte order mark.
pub(crate) fn text_string(text: &str) -> Object {
    if text
        .chars()
        .all(|c| c == '\n' || c == '\r' || c == '\t' || (' '..='~').contains(&c))
    {
        return Object::String(text.as_bytes().to_vec(), StringFormat::Literal);
    }
    let mut bytes = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

/// A time as written in the data (`yyyy-mm-ddThh:mm:ssZ`, also with a fraction of a
/// second) as a PDF date `D:YYYYMMDDHHmmSSZ`; `None` for any other text.
pub(crate) fn pdf_date(time: &str) -> Option<String> {
    let bytes = time.as_bytes();
    let shape = b"0000-00-00T00:00:00";
    if bytes.len() < shape.len() || !time.ends_with('Z') {
        return None;
    }
    let mut digits = String::with_capacity(14);
    for (byte, expected) in bytes.iter().zip(shape) {
        match expected {
            b'0' if byte.is_ascii_digit() => digits.push(char::from(*byte)),
            b'0' => return None,
            separator if byte == separator => {}
            _ => return None,
        }
    }
    let rest = &time[shape.len()..time.len() - 1];
    if !(rest.is_empty()
        || rest.strip_prefix('.').is_some_and(|fraction| {
            !fraction.is_empty() && fraction.bytes().all(|b| b.is_ascii_digit())
        }))
    {
        return None;
    }
    Some(format!("D:{digits}Z"))
}

/// Blocks of a note: paragraphs, headings, items and lines, each as text with the markup
/// `rich` asks for.
struct Blocks {
    rich: bool,
    done: Vec<String>,
    current: String,
    /// Open inline tags of the rich text, to close and open again at a line break.
    open: Vec<&'static str>,
}

impl Blocks {
    fn end_block(&mut self) {
        if self.rich {
            for tag in self.open.iter().rev() {
                self.current.push_str("</");
                self.current.push_str(tag);
                self.current.push('>');
            }
        }
        let block = std::mem::take(&mut self.current);
        if !block_is_empty(&block) {
            self.done.push(block);
        }
        if self.rich {
            for tag in &self.open {
                self.current.push('<');
                self.current.push_str(tag);
                self.current.push('>');
            }
        }
    }

    fn text(&mut self, text: &str) {
        if self.rich {
            self.current.push_str(&escape(text));
        } else {
            self.current.push_str(text);
        }
    }

    fn open(&mut self, tag: &'static str) {
        if self.rich {
            self.current.push('<');
            self.current.push_str(tag);
            self.current.push('>');
            self.open.push(tag);
        }
    }

    fn close(&mut self, tag: &'static str) {
        if self.rich && self.open.last() == Some(&tag) {
            self.open.pop();
            self.current.push_str("</");
            self.current.push_str(tag);
            self.current.push('>');
        }
    }
}

/// Whether a block holds no text, tags of the rich text aside.
fn block_is_empty(block: &str) -> bool {
    let mut inside = false;
    for c in block.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside && !c.is_whitespace() => return false,
            _ => {}
        }
    }
    true
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Not allowed in XML 1.0, so `/RC` would no longer be well formed.
            c if (u32::from(c) < 0x20 && !matches!(c, '\t' | '\n' | '\r'))
                || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

fn blocks(markdown: &str, rich: bool) -> Vec<String> {
    let mut blocks = Blocks {
        rich,
        done: Vec::new(),
        current: String::new(),
        open: Vec::new(),
    };
    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::Item) => {
                blocks.end_block();
                blocks.text("- ");
            }
            Event::Start(Tag::Strong) => blocks.open("b"),
            Event::End(TagEnd::Strong) => blocks.close("b"),
            Event::Start(Tag::Emphasis) => blocks.open("i"),
            Event::End(TagEnd::Emphasis) => blocks.close("i"),
            Event::Start(Tag::Heading { .. }) => blocks.open("b"),
            Event::End(TagEnd::Heading(_)) => {
                blocks.close("b");
                blocks.end_block();
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Item | TagEnd::CodeBlock | TagEnd::BlockQuote(_),
            )
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Rule => blocks.end_block(),
            Event::Text(text)
            | Event::Code(text)
            | Event::Html(text)
            | Event::InlineHtml(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text)
            | Event::FootnoteReference(text) => {
                // A code block ends its lines with a line break of its own.
                let mut lines = text.split('\n').peekable();
                while let Some(line) = lines.next() {
                    blocks.text(line);
                    if lines.peek().is_some() {
                        blocks.end_block();
                    }
                }
            }
            Event::Start(_) | Event::End(_) | Event::TaskListMarker(_) => {}
        }
    }
    blocks.end_block();
    blocks.done
}

/// A note in Markdown as plain text: one line per paragraph, heading, item and line of
/// the note, without the marks of Markdown; empty for a note without text.
#[must_use]
pub(crate) fn markdown_plain(markdown: &str) -> String {
    blocks(markdown, false)
        .iter()
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A note in Markdown as rich text for `/RC`: XHTML with one `<p>` per line as in
/// [`markdown_plain`], bold as `<b>`, italic as `<i>`.
#[must_use]
pub(crate) fn markdown_rich(markdown: &str) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\"?><body xmlns=\"http://www.w3.org/1999/xhtml\" \
         xmlns:xfa=\"http://www.xfa.org/schema/xfa-data/1.0/\" xfa:spec=\"2.0.2\">",
    );
    for block in blocks(markdown, true) {
        out.push_str("<p>");
        out.push_str(block.trim());
        out.push_str("</p>");
    }
    out.push_str("</body>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_stays_bytes_and_anything_else_becomes_utf16() {
        assert_eq!(
            text_string("Notiz (1)"),
            Object::String(b"Notiz (1)".to_vec(), StringFormat::Literal)
        );
        assert_eq!(
            text_string("Ä€"),
            Object::String(
                vec![0xFE, 0xFF, 0x00, 0xC4, 0x20, 0xAC],
                StringFormat::Hexadecimal
            )
        );
    }

    #[test]
    fn times_become_pdf_dates() {
        assert_eq!(
            pdf_date("2026-12-07T10:41:05Z").as_deref(),
            Some("D:20261207104105Z")
        );
        assert_eq!(
            pdf_date("2026-12-07T10:41:05.123Z").as_deref(),
            Some("D:20261207104105Z")
        );
        assert_eq!(pdf_date("2026-12-07 10:41:05Z"), None);
        assert_eq!(pdf_date("2026-12-07T10:41:05"), None);
        assert_eq!(pdf_date("2026-12-07T10:41:05.Z"), None);
        assert_eq!(pdf_date("kurz"), None);
    }

    #[test]
    fn markdown_becomes_plain_and_rich_text() {
        let note = "Hier **nachrechnen**, _bitte_.\n\n- eins\n- zwei <x>\n\n# Titel\nZeile\nzwei";
        assert_eq!(
            markdown_plain(note),
            "Hier nachrechnen, bitte.\n- eins\n- zwei <x>\nTitel\nZeile\nzwei"
        );
        let rich = markdown_rich(note);
        assert!(
            rich.contains("<p>Hier <b>nachrechnen</b>, <i>bitte</i>.</p>"),
            "{rich}"
        );
        assert!(rich.contains("<p>- zwei &lt;x&gt;</p>"), "{rich}");
        assert!(
            rich.contains("<p><b>Titel</b></p><p>Zeile</p><p>zwei</p>"),
            "{rich}"
        );
        assert!(rich.ends_with("</body>"));
        assert_eq!(markdown_plain("   "), "");
    }

    #[test]
    fn a_line_break_inside_bold_keeps_the_rich_text_well_formed() {
        let rich = markdown_rich("**eins\nzwei**");
        assert!(
            rich.contains("<p><b>eins</b></p><p><b>zwei</b></p>"),
            "{rich}"
        );
    }

    #[test]
    fn characters_xml_forbids_are_left_out_of_the_rich_text() {
        let rich = markdown_rich("a\u{0}b\u{7}c\u{1B}d\u{FFFF}e\tf");
        assert!(rich.contains("<p>abcde\tf</p>"), "{rich}");
        assert!(
            !rich.chars().any(|c| u32::from(c) < 0x20 && c != '\t'),
            "{rich}"
        );
    }
}
