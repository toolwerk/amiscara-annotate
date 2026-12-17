//! The managed region of the live export (#43, data concept, section 12; `docs/export.md`,
//! "Live-Export"): the app writes only the lines between [`BEGIN`] and [`END`] of an export
//! file anew, everything outside stays byte for byte.
//!
//! The first line inside the region names the device that serves the file and the document
//! it shows ([`id_line`]). A file another device serves, or one of another document, is not
//! touched. The front matter of the template stands before the region, because a note vault
//! reads it only at the start of the file; it is replaced only while it is still the one the
//! app wrote ([`merge`]).
//!
//! Pure: nothing here reads or writes a file.

use sha2::{Digest, Sha256};
use uuid::Uuid;

/// First line of the managed region.
pub const BEGIN: &str = "<!-- amiscara-annotate:begin -->";

/// Last line of the managed region.
pub const END: &str = "<!-- amiscara-annotate:end -->";

const ID_START: &str = "<!-- amiscara-annotate:device=";
const ID_END: &str = " -->";

/// The line after [`BEGIN`]: `<!-- amiscara-annotate:device=<device> doc=<doc> -->`, both
/// ids as UUIDs in lower case with hyphens.
#[must_use]
pub fn id_line(device: Uuid, doc: Uuid) -> String {
    format!(
        "{ID_START}{} doc={}{ID_END}",
        device.hyphenated(),
        doc.hyphenated()
    )
}

/// Device and document of an [`id_line`]; `None` for any other line.
fn parse_id_line(line: &str) -> Option<(Uuid, Uuid)> {
    let inner = line.trim().strip_prefix(ID_START)?.strip_suffix(ID_END)?;
    let (device, doc) = inner.split_once(" doc=")?;
    Some((
        Uuid::try_parse(device.trim()).ok()?,
        Uuid::try_parse(doc.trim()).ok()?,
    ))
}

/// SHA-256 of a front matter as 64 hex digits in lower case, as [`merge`] remembers it.
#[must_use]
pub fn front_matter_hash(front_matter: &str) -> String {
    Sha256::digest(front_matter.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A line without its line break (`\n` or `\r\n`).
fn bare(line: &str) -> &str {
    line.trim_end_matches(['\n', '\r'])
}

/// The front matter at the start of `text`, from a first line `---` to the next line `---`,
/// both with their line breaks, as the template marks it (`template.rs`); `None` without.
/// Returns its length in bytes.
fn front_matter_len(text: &str) -> Option<usize> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if bare(first) != "---" || !first.ends_with('\n') {
        return None;
    }
    let mut len = first.len();
    for line in lines {
        len += line.len();
        if bare(line) == "---" {
            return Some(len);
        }
    }
    None
}

/// `rendered` split into its front matter (empty without) and the rest.
#[must_use]
pub fn split_front_matter(rendered: &str) -> (&str, &str) {
    let len = front_matter_len(rendered).unwrap_or(0);
    rendered.split_at(len)
}

/// What [`merge`] decided for an export file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merge {
    /// Write `text` as the whole file. `front_matter` is the hash of the front matter the
    /// app now counts as its own ([`front_matter_hash`]), to pass as `last_front_matter`
    /// next time.
    Write {
        text: String,
        front_matter: Option<String>,
    },
    /// The file is as it would be written; nothing to do. `front_matter` as for `Write`.
    Unchanged { front_matter: Option<String> },
    /// The file has no managed region: it is no export of the app, leave it.
    NoRegion,
    /// The region shows another document.
    OtherDocument,
    /// The region is served by another device, by its id; nothing is written.
    OtherDevice(Uuid),
    /// The markers are there, but not as one [`BEGIN`] followed by one [`END`] with the
    /// [`id_line`] after [`BEGIN`]: nothing is written, the user repairs it.
    Broken,
}

/// `text` with every line that would read as a marker ([`BEGIN`] or [`END`], also with
/// white space around) escaped with a leading `\`, so a note or title that quotes a marker
/// cannot end the region early or make it broken. Markdown shows the escaped line as text.
fn neutralised(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if matches!(line.trim(), BEGIN | END) {
            out.push('\\');
        }
        out.push_str(line);
    }
    out
}

/// The managed region of `rendered` (front matter left out) for `device` and `doc`, with
/// line breaks `eol`.
fn region_body(rest: &str, device: Uuid, doc: Uuid, eol: &str) -> String {
    let mut body = id_line(device, doc);
    body.push('\n');
    body.push_str(rest);
    if !body.ends_with('\n') {
        body.push('\n');
    }
    if eol == "\n" {
        body
    } else {
        body.replace("\r\n", "\n").replace('\n', eol)
    }
}

/// Puts the export `rendered` (the output of a template) into the file `existing` (`None` if
/// there is none yet) for the document `doc` on the device `device`; `own` are the ids this
/// device wrote under (its current one included), `last_front_matter` the hash the last
/// merge gave for this file.
///
/// - A new file is the front matter of `rendered`, then [`BEGIN`], the [`id_line`], the rest
///   of `rendered` and [`END`].
/// - An existing file needs exactly one line [`BEGIN`] and after it exactly one line [`END`]
///   (white space and `\r` around them count for nothing), the line after [`BEGIN`] an
///   [`id_line`]; else [`Merge::Broken`], without both markers [`Merge::NoRegion`].
///   The document must be `doc` ([`Merge::OtherDocument`]), the device one of `own`
///   ([`Merge::OtherDevice`]); an earlier id of this device becomes the current one.
/// - Only the lines between the markers change, in the line breaks of the [`BEGIN`] line.
///   Everything else stays as it is, except the front matter at the start of the file: it
///   becomes the one of `rendered` if its hash is `last_front_matter`, so a front matter
///   the user changed stays. A file without one gets none.
#[must_use]
pub fn merge(
    existing: Option<&str>,
    rendered: &str,
    device: Uuid,
    own: &[Uuid],
    doc: Uuid,
    last_front_matter: Option<&str>,
) -> Merge {
    let rendered = neutralised(rendered);
    let (front, rest) = split_front_matter(&rendered);
    let Some(existing) = existing else {
        let mut text = front.to_owned();
        text.push_str(BEGIN);
        text.push('\n');
        text.push_str(&region_body(rest, device, doc, "\n"));
        text.push_str(END);
        text.push('\n');
        return Merge::Write {
            text,
            front_matter: (!front.is_empty()).then(|| front_matter_hash(front)),
        };
    };

    // Byte offsets of the marker lines: start of the line, end with its line break.
    let mut begins = Vec::new();
    let mut ends = Vec::new();
    let mut offset = 0;
    for line in existing.split_inclusive('\n') {
        match line.trim() {
            BEGIN => begins.push((offset, offset + line.len())),
            END => ends.push((offset, offset + line.len())),
            _ => {}
        }
        offset += line.len();
    }
    let (begin, end) = match (begins.as_slice(), ends.as_slice()) {
        ([], []) => return Merge::NoRegion,
        ([begin], [end]) if end.0 >= begin.1 => (*begin, *end),
        _ => return Merge::Broken,
    };
    let inside = &existing[begin.1..end.0];
    let Some((found_device, found_doc)) =
        inside.split_inclusive('\n').next().and_then(parse_id_line)
    else {
        return Merge::Broken;
    };
    if found_doc != doc {
        return Merge::OtherDocument;
    }
    if !own.contains(&found_device) {
        return Merge::OtherDevice(found_device);
    }

    let begin_line = &existing[begin.0..begin.1];
    let eol = if begin_line.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    // A byte order mark stays first; the front matter follows it.
    let bom = if existing.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let mut prefix = &existing[bom..begin.1];
    let mut front_matter = last_front_matter.map(str::to_owned);
    let mut new_front = "";
    if let Some(len) = front_matter_len(&existing[bom..]).filter(|&len| bom + len <= begin.0) {
        let current = &existing[bom..bom + len];
        if !front.is_empty() && last_front_matter == Some(front_matter_hash(current).as_str()) {
            new_front = front;
            prefix = &existing[bom + len..begin.1];
            front_matter = Some(front_matter_hash(front));
        }
    }
    let mut text = String::with_capacity(existing.len() + rendered.len());
    text.push_str(&existing[..bom]);
    text.push_str(new_front);
    text.push_str(prefix);
    if !prefix.ends_with('\n') {
        // [`BEGIN`] on the last line without a line break: [`END`] cannot follow, so this
        // is unreachable; kept for safety.
        text.push_str(eol);
    }
    text.push_str(&region_body(rest, device, doc, eol));
    text.push_str(&existing[end.0..]);
    if text == existing {
        Merge::Unchanged { front_matter }
    } else {
        Merge::Write { text, front_matter }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uuid(n: u8) -> Uuid {
        Uuid::from_bytes([n; 16])
    }

    const RENDERED: &str = "---\ntitle: \"A\"\n---\n\n# A\n\n> Zitat\n";

    fn new_file() -> (String, String) {
        match merge(None, RENDERED, uuid(1), &[uuid(1)], uuid(9), None) {
            Merge::Write {
                text,
                front_matter: Some(hash),
            } => (text, hash),
            other => panic!("expected a write, got {other:?}"),
        }
    }

    #[test]
    fn a_new_file_has_front_matter_then_the_region() {
        let (text, hash) = new_file();
        assert_eq!(
            text,
            format!(
                "---\ntitle: \"A\"\n---\n{BEGIN}\n{}\n\n# A\n\n> Zitat\n{END}\n",
                id_line(uuid(1), uuid(9))
            )
        );
        assert_eq!(hash, front_matter_hash("---\ntitle: \"A\"\n---\n"));
        assert!(id_line(uuid(1), uuid(9)).contains("device=01010101-0101-0101-0101-010101010101"));
    }

    #[test]
    fn the_same_text_is_unchanged() {
        let (text, hash) = new_file();
        assert_eq!(
            merge(
                Some(&text),
                RENDERED,
                uuid(1),
                &[uuid(1)],
                uuid(9),
                Some(&hash)
            ),
            Merge::Unchanged {
                front_matter: Some(hash)
            }
        );
    }

    #[test]
    fn own_text_outside_the_region_stays() {
        let (text, hash) = new_file();
        let edited = text
            .replace(BEGIN, &format!("Eigener Text davor\n{BEGIN}"))
            .replace(&format!("{END}\n"), &format!("{END}\nEigener Text danach"));
        let Merge::Write { text: merged, .. } = merge(
            Some(&edited),
            "---\ntitle: \"A\"\n---\n# A\n\n> Neu\n",
            uuid(1),
            &[uuid(1)],
            uuid(9),
            Some(&hash),
        ) else {
            panic!("expected a write");
        };
        assert!(merged.contains("Eigener Text davor\n<!-- amiscara-annotate:begin -->"));
        assert!(merged.ends_with("<!-- amiscara-annotate:end -->\nEigener Text danach"));
        assert!(merged.contains("> Neu\n"));
        assert!(!merged.contains("> Zitat"));
    }

    #[test]
    fn the_front_matter_is_replaced_only_while_unchanged() {
        let (text, hash) = new_file();
        let next = "---\ntitle: \"B\"\n---\n# B\n";
        let Merge::Write {
            text: merged,
            front_matter,
        } = merge(Some(&text), next, uuid(1), &[uuid(1)], uuid(9), Some(&hash))
        else {
            panic!("expected a write");
        };
        assert!(merged.starts_with("---\ntitle: \"B\"\n---\n<!--"));
        assert_eq!(
            front_matter,
            Some(front_matter_hash("---\ntitle: \"B\"\n---\n"))
        );

        // A property of the user: the front matter stays, the region changes.
        let own = text.replace("title: \"A\"\n", "title: \"A\"\nrating: 5\n");
        let Merge::Write {
            text: merged,
            front_matter,
        } = merge(Some(&own), next, uuid(1), &[uuid(1)], uuid(9), Some(&hash))
        else {
            panic!("expected a write");
        };
        assert!(merged.starts_with("---\ntitle: \"A\"\nrating: 5\n---\n"));
        assert!(merged.contains("# B\n"));
        assert_eq!(front_matter, Some(hash));
    }

    #[test]
    fn a_file_without_front_matter_gets_none() {
        let text = format!(
            "Notizen\n{BEGIN}\n{}\nalt\n{END}\n",
            id_line(uuid(1), uuid(9))
        );
        let Merge::Write { text: merged, .. } =
            merge(Some(&text), RENDERED, uuid(1), &[uuid(1)], uuid(9), None)
        else {
            panic!("expected a write");
        };
        assert!(merged.starts_with("Notizen\n<!--"));
        assert!(!merged.contains("title:"));
    }

    #[test]
    fn other_devices_and_documents_are_not_touched() {
        let (text, hash) = new_file();
        assert_eq!(
            merge(
                Some(&text),
                RENDERED,
                uuid(2),
                &[uuid(2)],
                uuid(9),
                Some(&hash)
            ),
            Merge::OtherDevice(uuid(1))
        );
        assert_eq!(
            merge(
                Some(&text),
                RENDERED,
                uuid(1),
                &[uuid(1)],
                uuid(8),
                Some(&hash)
            ),
            Merge::OtherDocument
        );
        assert_eq!(
            merge(
                Some("# Eigene Notiz\n"),
                RENDERED,
                uuid(1),
                &[uuid(1)],
                uuid(9),
                None
            ),
            Merge::NoRegion
        );
    }

    #[test]
    fn an_earlier_own_id_becomes_the_current_one() {
        let (text, hash) = new_file();
        let Merge::Write { text: merged, .. } = merge(
            Some(&text),
            RENDERED,
            uuid(3),
            &[uuid(3), uuid(1)],
            uuid(9),
            Some(&hash),
        ) else {
            panic!("expected a write");
        };
        assert!(merged.contains(&id_line(uuid(3), uuid(9))));
    }

    #[test]
    fn broken_markers_are_left_alone() {
        let id = id_line(uuid(1), uuid(9));
        for text in [
            format!("{BEGIN}\n{id}\n"),
            format!("{id}\n{END}\n"),
            format!("{END}\n{BEGIN}\n{id}\n"),
            format!("{BEGIN}\n{id}\n{END}\n{BEGIN}\n{id}\n{END}\n"),
            format!("{BEGIN}\nkeine Kennung\n{END}\n"),
            format!("{BEGIN}\n{END}\n"),
        ] {
            assert_eq!(
                merge(Some(&text), RENDERED, uuid(1), &[uuid(1)], uuid(9), None),
                Merge::Broken,
                "{text:?}"
            );
        }
    }

    #[test]
    fn crlf_files_keep_their_line_breaks() {
        let text = format!(
            "davor\r\n{BEGIN}\r\n{}\r\nalt\r\n{END}\r\ndanach\r\n",
            id_line(uuid(1), uuid(9))
        );
        let Merge::Write { text: merged, .. } = merge(
            Some(&text),
            "# A\nneu\n",
            uuid(1),
            &[uuid(1)],
            uuid(9),
            None,
        ) else {
            panic!("expected a write");
        };
        assert_eq!(
            merged,
            format!(
                "davor\r\n{BEGIN}\r\n{}\r\n# A\r\nneu\r\n{END}\r\ndanach\r\n",
                id_line(uuid(1), uuid(9))
            )
        );
        assert_eq!(
            merge(
                Some(&merged),
                "# A\nneu\n",
                uuid(1),
                &[uuid(1)],
                uuid(9),
                None
            ),
            Merge::Unchanged { front_matter: None }
        );
    }

    #[test]
    fn front_matter_is_split_off() {
        assert_eq!(
            split_front_matter("---\na: 1\n---\nrest"),
            ("---\na: 1\n---\n", "rest")
        );
        assert_eq!(split_front_matter("# Titel\n---\n"), ("", "# Titel\n---\n"));
        assert_eq!(split_front_matter("---\nnie zu\n"), ("", "---\nnie zu\n"));
    }

    #[test]
    fn marker_lines_in_the_export_are_escaped() {
        let rendered = format!("# A\n{END}\n  {BEGIN}\n> {END}\n");
        let Merge::Write { text, .. } = merge(None, &rendered, uuid(1), &[uuid(1)], uuid(9), None)
        else {
            panic!("expected a write");
        };
        assert!(text.contains(&format!("\\{END}\n\\  {BEGIN}\n> {END}\n")));
        // The file stays one region: the next run finds it unchanged.
        assert_eq!(
            merge(Some(&text), &rendered, uuid(1), &[uuid(1)], uuid(9), None),
            Merge::Unchanged { front_matter: None }
        );
    }

    #[test]
    fn a_byte_order_mark_stays_and_the_front_matter_is_still_found() {
        let (text, hash) = new_file();
        let with_bom = format!("\u{feff}{text}");
        let Merge::Write { text: merged, .. } = merge(
            Some(&with_bom),
            "---\ntitle: \"B\"\n---\n# B\n",
            uuid(1),
            &[uuid(1)],
            uuid(9),
            Some(&hash),
        ) else {
            panic!("expected a write");
        };
        assert!(merged.starts_with("\u{feff}---\ntitle: \"B\"\n---\n<!--"));
    }
}
