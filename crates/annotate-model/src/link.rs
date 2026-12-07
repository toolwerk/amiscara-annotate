//! Links back into the app: `amiscara-annotate://open?lib=…&doc=…&page=…&annot=…` (data
//! concept, section 12). The export writes them next to every annotation; the app opens
//! the document at the annotation (#45).
//!
//! The ids are UUIDs, written in lower case with hyphens and without `urn:uuid:`; `lib` is
//! the id from `library.json`, `page` counts from 1. Reading is lenient where it costs
//! nothing: the scheme and `open` in any case, ids with or without `urn:uuid:` in any case,
//! unknown parameters passed over, of a parameter given twice the first one.

use std::fmt;

use uuid::Uuid;

/// Scheme of the links.
pub const LINK_SCHEME: &str = "amiscara-annotate";

/// The place a link names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenLink {
    /// Id of the library from `library.json`; missing if the library had none.
    pub lib: Option<Uuid>,
    /// Id of the document.
    pub doc: Uuid,
    /// Page from 1.
    pub page: Option<u32>,
    /// Id of the annotation.
    pub annot: Option<Uuid>,
}

/// Why a text is no link the app opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// Another scheme or another action than `open`.
    NotALink,
    /// No `doc`.
    MissingDocument,
    /// The parameter of this name has no valid value.
    Invalid(String),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotALink => write!(f, "no {LINK_SCHEME}://open link"),
            Self::MissingDocument => write!(f, "link without doc"),
            Self::Invalid(name) => write!(f, "link with invalid {name}"),
        }
    }
}

impl std::error::Error for LinkError {}

/// `text` with `%XX` decoded; `None` if the bytes are no UTF-8. A `%` without two hex
/// digits stays as it is.
fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = bytes.get(i + 1..i + 3)
            && let Ok(hex) = std::str::from_utf8(hex)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn uuid(name: &str, value: &str) -> Result<Uuid, LinkError> {
    parse_id(value).ok_or_else(|| LinkError::Invalid(name.to_owned()))
}

/// An id as links name it: a UUID with or without `urn:uuid:`, in any case; `None` for
/// anything else.
#[must_use]
pub fn parse_id(value: &str) -> Option<Uuid> {
    let bare = value
        .get(..9)
        .filter(|prefix| prefix.eq_ignore_ascii_case("urn:uuid:"))
        .map_or(value, |_| &value[9..]);
    Uuid::try_parse(bare).ok()
}

impl OpenLink {
    /// The link as text.
    #[must_use]
    pub fn to_url(&self) -> String {
        let mut text = format!("{LINK_SCHEME}://open?");
        if let Some(lib) = self.lib {
            text.push_str(&format!("lib={}&", lib.hyphenated()));
        }
        text.push_str(&format!("doc={}", self.doc.hyphenated()));
        if let Some(page) = self.page {
            text.push_str(&format!("&page={page}"));
        }
        if let Some(annot) = self.annot {
            text.push_str(&format!("&annot={}", annot.hyphenated()));
        }
        text
    }

    /// Reads a link.
    ///
    /// # Errors
    ///
    /// [`LinkError::NotALink`] for another scheme or action, [`LinkError::MissingDocument`]
    /// without `doc`, [`LinkError::Invalid`] for an id that is no UUID or a page that is no
    /// number from 1.
    pub fn parse(text: &str) -> Result<Self, LinkError> {
        let text = text.trim();
        let (scheme, rest) = text.split_once("://").ok_or(LinkError::NotALink)?;
        if !scheme.eq_ignore_ascii_case(LINK_SCHEME) {
            return Err(LinkError::NotALink);
        }
        let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
        let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
        if !action.trim_end_matches('/').eq_ignore_ascii_case("open") {
            return Err(LinkError::NotALink);
        }
        let mut lib = None;
        let mut doc = None;
        let mut page = None;
        let mut annot = None;
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let Some(key) = decode(key) else { continue };
            let slot: &mut Option<String> = match key.as_str() {
                "lib" => &mut lib,
                "doc" => &mut doc,
                "page" => &mut page,
                "annot" => &mut annot,
                _ => continue,
            };
            if slot.is_none() {
                *slot = Some(decode(value).ok_or_else(|| LinkError::Invalid(key.clone()))?);
            }
        }
        let doc = uuid("doc", &doc.ok_or(LinkError::MissingDocument)?)?;
        let lib = lib.map(|value| uuid("lib", &value)).transpose()?;
        let annot = annot.map(|value| uuid("annot", &value)).transpose()?;
        let page = page
            .map(|value| {
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|page| *page >= 1)
                    .ok_or_else(|| LinkError::Invalid("page".to_owned()))
            })
            .transpose()?;
        Ok(Self {
            lib,
            doc,
            page,
            annot,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: &str = "0190a0b0-0000-7000-8000-000000000001";
    const DOC: &str = "0190a0b0-0000-7000-8000-000000000002";
    const ANNOT: &str = "0190a0b0-0000-7000-8000-000000000003";

    fn id(text: &str) -> Uuid {
        Uuid::try_parse(text).expect("uuid")
    }

    #[test]
    fn a_link_goes_there_and_back() {
        let link = OpenLink {
            lib: Some(id(LIB)),
            doc: id(DOC),
            page: Some(47),
            annot: Some(id(ANNOT)),
        };
        let url = link.to_url();
        assert_eq!(
            url,
            format!("amiscara-annotate://open?lib={LIB}&doc={DOC}&page=47&annot={ANNOT}")
        );
        assert_eq!(OpenLink::parse(&url), Ok(link));
        let bare = OpenLink {
            lib: None,
            doc: id(DOC),
            page: None,
            annot: None,
        };
        assert_eq!(bare.to_url(), format!("amiscara-annotate://open?doc={DOC}"));
        assert_eq!(OpenLink::parse(&bare.to_url()), Ok(bare));
    }

    #[test]
    fn reading_is_lenient_where_it_costs_nothing() {
        let upper = DOC.to_uppercase();
        let link = OpenLink::parse(&format!(
            " Amiscara-Annotate://OPEN/?x=1&doc=urn:uuid:{upper}&doc={LIB}&annot=URN%3Auuid%3A{ANNOT}#frag "
        ))
        .expect("link");
        assert_eq!(
            link,
            OpenLink {
                lib: None,
                doc: id(DOC),
                page: None,
                annot: Some(id(ANNOT)),
            }
        );
    }

    #[test]
    fn ids_are_read_in_any_case_with_or_without_urn() {
        for text in [
            DOC,
            &DOC.to_uppercase(),
            &format!("URN:UUID:{DOC}"),
            &format!("urn:uuid:{DOC}"),
        ] {
            assert_eq!(parse_id(text), Some(id(DOC)), "{text}");
        }
        assert_eq!(parse_id("7F3A9C"), None);
        assert_eq!(parse_id("urn:uuid:"), None);
    }

    #[test]
    fn errors_name_what_is_wrong() {
        assert_eq!(
            OpenLink::parse("https://example.org"),
            Err(LinkError::NotALink)
        );
        assert_eq!(
            OpenLink::parse("amiscara-annotate://search?q=x"),
            Err(LinkError::NotALink)
        );
        assert_eq!(
            OpenLink::parse("amiscara-annotate:open"),
            Err(LinkError::NotALink)
        );
        assert_eq!(
            OpenLink::parse("amiscara-annotate://open?page=3"),
            Err(LinkError::MissingDocument)
        );
        assert_eq!(
            OpenLink::parse("amiscara-annotate://open?doc=7F3A9C"),
            Err(LinkError::Invalid("doc".into()))
        );
        for page in ["0", "-1", "x", ""] {
            assert_eq!(
                OpenLink::parse(&format!("amiscara-annotate://open?doc={DOC}&page={page}")),
                Err(LinkError::Invalid("page".into())),
                "{page}"
            );
        }
        assert_eq!(
            OpenLink::parse(&format!("amiscara-annotate://open?doc={DOC}&lib=x")),
            Err(LinkError::Invalid("lib".into()))
        );
        assert_eq!(
            OpenLink::parse(&format!("amiscara-annotate://open?doc={DOC}&annot=%FF")),
            Err(LinkError::Invalid("annot".into()))
        );
    }
}
