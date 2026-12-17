//! Export of Amiscara Annotate: the annotations of a document as Markdown, written through
//! a template, or as a W3C Annotation Collection in JSON (data concept, section 12;
//! concept, section 6.4; `docs/export.md`).
//!
//! [`ExportDocument`] holds what a template can show of a document and its annotations;
//! the core fills it from the store. [`Template`] is a small template language with
//! placeholders (`{{title}}`), sections (`{{#annotations}}…{{/annotations}}`) and inverted
//! sections; [`Template::render`] writes the Markdown. [`STANDARD_TEMPLATE`] is the
//! template for a note vault with front matter and the source of the document.
//! [`TemplateStore`] keeps the own templates of this device as Markdown files in a folder.
//! [`collection`] writes the annotations of a document as JSON.
//! [`live`] puts an export into the managed region of a file of the live export (#43),
//! [`LiveExports`] keeps its targets in `exports.json`.
//!
//! Pure apart from [`TemplateStore`] and [`LiveExports`]: nothing here reads a PDF or the
//! store.

mod exports;
mod json;
pub mod live;
mod store;
mod template;

use annotate_model::{ObjectId, OpenLink};

pub use annotate_model::LINK_SCHEME;
pub use exports::{EXPORTS_FILE, ExportRecord, LiveExports, LiveExportsError, LiveTarget};
pub use json::collection;
pub use store::{MAX_NAME_CHARS, TEMPLATES_FOLDER, TemplateStore, TemplateStoreError};
pub use template::{MAX_TEMPLATE_BYTES, NAMES, Template, TemplateError, TemplateErrorKind};

/// Name of the built-in template; no own template may have it, in any case.
pub const STANDARD_NAME: &str = "Standard";

/// The built-in template for a note vault: front matter with title, authors, source, file,
/// tags and date, then the source of the document and every annotation with quote, page,
/// meaning of its color, tags and note (`docs/export.md`).
pub const STANDARD_TEMPLATE: &str = include_str!("standard.md");

/// Longest file name [`file_name`] gives, in characters without `.md`.
pub const MAX_FILE_NAME_CHARS: usize = 120;

/// What a template can show of one document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportDocument {
    /// Title from the PDF, else the file name without `.pdf`.
    pub title: String,
    /// Authors from the PDF; empty without.
    pub authors: String,
    /// File name of the PDF with its extension.
    pub file: String,
    /// Link to the document ([`link`]); empty if the file is no document yet.
    pub link: String,
    /// Day of the export, `yyyy-mm-dd`.
    pub date: String,
    /// The annotations in the order they are written.
    pub annotations: Vec<ExportAnnotation>,
    /// Whether the PDF denies copying its text, so every quote is left empty (data concept,
    /// section 12); notes, pages and links stay.
    pub quotes_withheld: bool,
}

/// What a template can show of one annotation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportAnnotation {
    /// The marked text; empty for a note, text box, shape or ink.
    pub quote: String,
    /// The note in Markdown, for a text box its text; empty without.
    pub note: String,
    /// Page from 1; `None` if the annotation names none.
    pub page: Option<u32>,
    /// Color as `#RRGGBB`.
    pub color: String,
    /// Meaning of the color in the library; empty without.
    pub color_meaning: String,
    /// Tags in the order they were added.
    pub tags: Vec<String>,
    /// Name of the author; empty without.
    pub author: String,
    /// Day of the last change, `yyyy-mm-dd`.
    pub date: String,
    /// Link to the annotation ([`link`]).
    pub link: String,
    /// Provider or agent of an accepted suggestion; empty for one made by a person.
    pub generator: String,
    /// Whether the annotation is not found in the file as it is now.
    pub orphaned: bool,
}

/// Link back into the app: `amiscara-annotate://open?lib=…&doc=…&page=…&annot=…` with the
/// ids as UUIDs in lower case with hyphens and the page from 1; missing parts are left out
/// (data concept, section 12). Built by [`OpenLink`], which also reads it.
#[must_use]
pub fn link(
    lib: Option<ObjectId>,
    doc: ObjectId,
    page: Option<u32>,
    annot: Option<ObjectId>,
) -> String {
    OpenLink {
        lib: lib.map(|id| *id.as_uuid()),
        doc: *doc.as_uuid(),
        page,
        annot: annot.map(|id| *id.as_uuid()),
    }
    .to_url()
}

/// File name of the export of a document titled `title`: `/`, `\`, `:` and control
/// characters become `-`, white space at the edges goes, at most [`MAX_FILE_NAME_CHARS`]
/// characters, `Annotationen` if nothing is left, and `.md` at the end. A leading `.`
/// becomes `-`, so the file is not hidden.
#[must_use]
pub fn file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let mut name: String = cleaned.trim().chars().take(MAX_FILE_NAME_CHARS).collect();
    name = name.trim_end().to_owned();
    if name.starts_with('.') {
        name.replace_range(..1, "-");
    }
    if name.is_empty() {
        name = "Annotationen".to_owned();
    }
    name.push_str(".md");
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> ObjectId {
        format!("urn:uuid:{text}").parse().expect("id")
    }

    #[test]
    fn links_name_library_document_page_and_annotation() {
        let lib = id("0190A0B0-0000-7000-8000-000000000001");
        let doc = id("0190a0b0-0000-7000-8000-000000000002");
        let annot = id("0190a0b0-0000-7000-8000-000000000003");
        assert_eq!(
            link(Some(lib), doc, Some(47), Some(annot)),
            "amiscara-annotate://open?lib=0190a0b0-0000-7000-8000-000000000001\
             &doc=0190a0b0-0000-7000-8000-000000000002&page=47\
             &annot=0190a0b0-0000-7000-8000-000000000003"
        );
        assert_eq!(
            link(None, doc, None, None),
            "amiscara-annotate://open?doc=0190a0b0-0000-7000-8000-000000000002"
        );
        assert_eq!(
            OpenLink::parse(&link(Some(lib), doc, Some(47), Some(annot))),
            Ok(OpenLink {
                lib: Some(*lib.as_uuid()),
                doc: *doc.as_uuid(),
                page: Some(47),
                annot: Some(*annot.as_uuid()),
            })
        );
        assert_eq!(
            OpenLink::parse(&link(None, doc, None, None)),
            Ok(OpenLink {
                lib: None,
                doc: *doc.as_uuid(),
                page: None,
                annot: None,
            })
        );
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("Statistik, Kap. 3"), "Statistik, Kap. 3.md");
        assert_eq!(file_name("a/b\\c:d\te"), "a-b-c-d-e.md");
        assert_eq!(file_name("  "), "Annotationen.md");
        assert_eq!(file_name(".hidden"), "-hidden.md");
        let long = "x".repeat(200);
        assert_eq!(
            file_name(&long),
            format!("{}.md", "x".repeat(MAX_FILE_NAME_CHARS))
        );
        assert_eq!(
            file_name(&"ä".repeat(130)).chars().count(),
            MAX_FILE_NAME_CHARS + 3
        );
    }
}
