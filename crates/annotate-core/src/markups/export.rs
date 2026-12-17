//! What the export shows of a document (#42, `docs/export.md`): its title, authors and link,
//! and every annotation with a quote or a note, in the order of the document, with the
//! meaning of its color, its tags and a link back to it. Markups the file shows as they are;
//! what [`LibraryMarkups::markups`] cannot place counts as orphaned and follows at the end.
//! The JSON export (#44) holds every live annotation of the document as it is stored. If the
//! PDF denies copying its text, no export gives out a quote (data concept, section 12).
//! Nothing is written.

use std::collections::HashSet;

use annotate_export::{ExportAnnotation, ExportDocument, collection, link};
use annotate_model::{Annotation, ColorMeaning, Selector, StyleKind};
use serde_json::Value;

use super::reanchor::{Placed, has_note, stamp_of};
use super::shapes::annotation_page;
use super::{DEFAULT_COLOR, DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError};
use crate::session::Document;

/// Day of a time as written (`yyyy-mm-ddThh:mm:ssZ`).
fn day(time: &str) -> String {
    time.get(..10).unwrap_or(time).to_owned()
}

/// Name of the provider or agent of an accepted suggestion: the generator as text, else
/// its field `name`; empty without.
pub(super) fn generator_name(generator: Option<&Value>) -> String {
    match generator {
        Some(Value::String(name)) => name.trim().to_owned(),
        Some(Value::Object(fields)) => fields
            .get("name")
            .and_then(Value::as_str)
            .map(|name| name.trim().to_owned())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The meaning of `color` in `colors`, regardless of the case of its hex digits.
fn meaning(colors: &[ColorMeaning], color: &str) -> String {
    colors
        .iter()
        .find(|entry| entry.color.eq_ignore_ascii_case(color))
        .and_then(|entry| entry.meaning.clone())
        .unwrap_or_default()
}

/// The quote of an annotation on text; empty without.
fn quote_of(annotation: &Annotation) -> String {
    annotation
        .target
        .selector
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find_map(|selector| match selector {
            Selector::TextQuote(quote) => Some(quote.exact.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The note of an annotation: the value of its first body with one; empty without.
fn note_text(annotation: &Annotation) -> String {
    annotation
        .body
        .as_ref()
        .and_then(|bodies| bodies.iter().find_map(|body| body.value.clone()))
        .unwrap_or_default()
}

/// `text` without white space at the edges; `None` if nothing is left.
fn trimmed(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// Title of the export: `Title` of the PDF, else `file` without `.pdf`.
fn title_of(document: &Document, file: &str) -> String {
    trimmed(document.info_text("Title").ok().flatten()).unwrap_or_else(|| {
        let stem = file
            .len()
            .checked_sub(4)
            .filter(|&cut| file.is_char_boundary(cut) && file[cut..].eq_ignore_ascii_case(".pdf"))
            .map_or(file, |cut| &file[..cut]);
        stem.to_owned()
    })
}

/// Whether the PDF allows copying its text; rights that cannot be read count as denied.
fn copy_allowed(document: &Document) -> bool {
    document.copy_allowed().unwrap_or(false)
}

impl LibraryMarkups {
    /// What the export shows of the file of `handle`, open as `document`, named `file`
    /// (with extension), exported on `today` (`yyyy-mm-dd`).
    ///
    /// The title comes from the PDF (`Title`), else from `file` without `.pdf`; the authors
    /// from `Author`. A file that is no document yet has no annotations and no link. The
    /// annotations are the markups in the order of [`Self::markups`], then every other live
    /// annotation with a quote or a note as orphaned, by page and time of creation.
    /// Bookmarks are left out, and so are notes, text boxes, shapes and ink without text.
    ///
    /// If the PDF denies copying its text, every quote is empty and `quotes_withheld` set;
    /// which annotations are shown still follows their quote, so a markup without a note
    /// stays with its page and link.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails. A PDF whose info cannot be read
    /// counts as one without title and authors.
    pub fn export_document(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        file: &str,
        today: &str,
    ) -> Result<ExportDocument, MarkupError> {
        let withheld = !copy_allowed(document);
        let mut export = ExportDocument {
            title: title_of(document, file),
            authors: trimmed(document.info_text("Author").ok().flatten()).unwrap_or_default(),
            file: file.to_owned(),
            link: String::new(),
            date: today.to_owned(),
            annotations: Vec::new(),
            quotes_withheld: withheld,
        };
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok(export);
        };
        let lib = self.library_id();
        export.link = link(lib, doc, None, None);
        let colors = self.colors()?;
        let annotations: Vec<Annotation> = self
            .store
            .annotations(doc)?
            .iter()
            .filter_map(annotate_model::ObjectState::annotation)
            .collect();
        let by_id = |id| annotations.iter().find(|annotation| annotation.id == id);
        let entry = |annotation: Option<&Annotation>,
                     quote: String,
                     note: String,
                     page: Option<u32>,
                     color: String,
                     tags: Vec<String>,
                     author: Option<String>,
                     time: &str,
                     id,
                     orphaned: bool| ExportAnnotation {
            color_meaning: meaning(&colors, &color),
            quote: if withheld { String::new() } else { quote },
            note,
            page: page.map(|page| page + 1),
            color,
            tags,
            author: author
                .map(|name| name.trim().to_owned())
                .unwrap_or_default(),
            date: day(time),
            link: link(lib, doc, page.map(|page| page + 1), Some(id)),
            generator: generator_name(annotation.and_then(|a| a.generator.as_ref())),
            orphaned,
        };

        let mut placed = HashSet::new();
        for markup in self.markups(handle, document)? {
            placed.insert(markup.id);
            let note = markup.note.clone().unwrap_or_default();
            if markup.quote.is_empty() && note.trim().is_empty() {
                continue;
            }
            export.annotations.push(entry(
                by_id(markup.id),
                markup.quote,
                note,
                Some(markup.page),
                markup.color,
                markup.tags,
                markup.author,
                &markup.time,
                markup.id,
                false,
            ));
        }

        // The page an orphan lay on as the list of orphans names it (the anchor of the version
        // the document pointed to first); without one its page selector.
        let computed = self.reanchored_in(&handle.facts().sha256);
        let page_of = |annotation: &Annotation| match computed.get(&annotation.id) {
            Some(Placed::Orphan { orphan, .. }) => Some(orphan.page),
            _ => annotation_page(annotation),
        };
        let mut orphans: Vec<&Annotation> = annotations
            .iter()
            .filter(|annotation| {
                !placed.contains(&annotation.id)
                    && annotation.style.kind != StyleKind::Bookmark
                    && (!quote_of(annotation).is_empty() || has_note(annotation))
            })
            .collect();
        orphans.sort_by(|a, b| {
            page_of(a)
                .cmp(&page_of(b))
                .then_with(|| a.created.cmp(&b.created))
                .then_with(|| a.id.cmp(&b.id))
        });
        for annotation in orphans {
            let time = stamp_of(annotation);
            export.annotations.push(entry(
                Some(annotation),
                quote_of(annotation),
                note_text(annotation),
                page_of(annotation),
                annotation
                    .style
                    .color
                    .clone()
                    .unwrap_or_else(|| DEFAULT_COLOR.to_owned()),
                annotation.tags.clone().unwrap_or_default(),
                annotation.creator.name.clone(),
                &time,
                annotation.id,
                true,
            ));
        }
        Ok(export)
    }

    /// The JSON export of the file of `handle`, open as `document`, named `file` (with
    /// extension), made at `generated` (`yyyy-mm-ddThh:mm:ssZ`): a W3C Annotation
    /// Collection (`annotate_export::collection`) with every live annotation of the
    /// document as stored, bookmarks, shapes and ink included, by page, time of creation
    /// and id. Its id is the link to the document, its label the title as in
    /// [`Self::export_document`]. If the PDF denies copying its text, no annotation has a
    /// quote. `None` if the file is no document yet.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails, [`MarkupError::Invalid`] if the
    /// collection cannot be written as JSON.
    pub fn export_collection(
        &self,
        handle: &DocumentHandle,
        document: &Document,
        file: &str,
        generated: &str,
    ) -> Result<Option<String>, MarkupError> {
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok(None);
        };
        let mut annotations: Vec<Annotation> = self
            .store
            .annotations(doc)?
            .iter()
            .filter_map(annotate_model::ObjectState::annotation)
            .collect();
        annotations.sort_by(|a, b| {
            annotation_page(a)
                .cmp(&annotation_page(b))
                .then_with(|| a.created.cmp(&b.created))
                .then_with(|| a.id.cmp(&b.id))
        });
        collection(
            &link(self.library_id(), doc, None, None),
            &title_of(document, file),
            generated,
            &annotations,
            !copy_allowed(document),
        )
        .map(Some)
        .map_err(|err| MarkupError::Invalid(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generators_name_their_provider() {
        assert_eq!(generator_name(None), "");
        assert_eq!(generator_name(Some(&Value::from(" Ollama "))), "Ollama");
        assert_eq!(
            generator_name(Some(
                &serde_json::json!({"type": "Software", "name": "Claude"})
            )),
            "Claude"
        );
        assert_eq!(
            generator_name(Some(&serde_json::json!({"type": "Software"}))),
            ""
        );
    }

    #[test]
    fn meanings_ignore_the_case_of_the_color() {
        let colors = vec![ColorMeaning {
            color: "#FFD60A".into(),
            meaning: Some("Wichtig".into()),
            extra: serde_json::Map::new(),
        }];
        assert_eq!(meaning(&colors, "#ffd60a"), "Wichtig");
        assert_eq!(meaning(&colors, "#000000"), "");
    }

    #[test]
    fn days_are_cut_from_times() {
        assert_eq!(day("2026-12-07T10:41:00Z"), "2026-12-07");
        assert_eq!(day("kurz"), "kurz");
    }
}
