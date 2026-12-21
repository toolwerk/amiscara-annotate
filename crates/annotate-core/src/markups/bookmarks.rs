//! Bookmarks: an annotation of a whole page with a name (data concept, section 5.3;
//! `docs/app.md`, section „Annotationsliste und Lesezeichen“). The name is the text of the
//! annotation, a `TextualBody` in `text/plain` with `purpose: describing`, like the text of
//! a text box. Bookmarks are no markups: [`LibraryMarkups::markups`] leaves them out, as
//! they have nothing to draw on the page.

use annotate_anchor::page_selector;
use annotate_model::{
    Annotation, Body, Creator, Motivation, ObjectId, ObjectType, Op, PdfOrigin, PdfRef, Selector,
    Style, StyleKind, Target, default_context,
};
use annotate_store::{Change, time_of};
use serde_json::Map;

use super::shapes::annotation_page;
use super::{
    DocumentHandle, DocumentStatus, LibraryMarkups, MarkupError, UndoStep, Written, new_id, pdf_nm,
    to_map,
};

/// One bookmark as the app shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    /// Id of the annotation.
    pub id: ObjectId,
    /// Page index from 0.
    pub page: u32,
    /// The name; empty if the annotation has none (the shell shows the page then).
    pub name: String,
    /// Time of creation (`yyyy-mm-ddThh:mm:ssZ`).
    pub created: String,
    /// Time of the last change, else of creation.
    pub time: String,
    /// Author name, if the annotation carries one.
    pub author: Option<String>,
    /// Whether this device created it.
    pub own: bool,
    /// Tags, ordered by the time each was first added.
    pub tags: Vec<String>,
}

/// A bookmark just set.
#[derive(Debug, Clone, PartialEq)]
pub struct CreatedBookmark {
    pub bookmark: Bookmark,
    pub written: Written,
}

/// Whether `annotation` is a bookmark.
fn is_bookmark(annotation: &Annotation) -> bool {
    annotation.motivation == Motivation::Bookmarking && annotation.style.kind == StyleKind::Bookmark
}

/// The name of a bookmark: the text of its first body with one.
fn name_of(annotation: &Annotation) -> String {
    annotation
        .body
        .iter()
        .flatten()
        .find_map(|body| body.value.clone())
        .unwrap_or_default()
}

/// `name` without white space at the edges, refused if nothing is left.
fn checked_name(name: &str) -> Result<&str, MarkupError> {
    let name = name.trim();
    if name.is_empty() {
        Err(MarkupError::Invalid("empty name of a bookmark".into()))
    } else {
        Ok(name)
    }
}

fn name_body(name: &str) -> Body {
    Body {
        kind: Some("TextualBody".into()),
        format: Some("text/plain".into()),
        purpose: Some("describing".into()),
        value: Some(name.to_owned()),
        extra: Map::new(),
    }
}

impl LibraryMarkups {
    /// The bookmarks of the document of `handle` on the pages of its file, ordered by
    /// page and time of creation. A bookmark on a page the file does not have is left
    /// out. Nothing is written.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails.
    pub fn bookmarks(&self, handle: &DocumentHandle) -> Result<Vec<Bookmark>, MarkupError> {
        let DocumentStatus::Document(doc) = handle.status() else {
            return Ok(Vec::new());
        };
        let pages = handle.facts.pages;
        let device = self.identity.id().to_urn();
        let mut bookmarks: Vec<Bookmark> = self
            .store
            .annotations(doc)?
            .into_iter()
            .filter_map(|state| state.annotation())
            .filter(is_bookmark)
            .filter_map(|annotation| {
                let page = annotation_page(&annotation).filter(|page| *page < pages)?;
                Some(Bookmark {
                    id: annotation.id,
                    page,
                    name: name_of(&annotation),
                    time: annotation
                        .modified
                        .clone()
                        .unwrap_or_else(|| annotation.created.clone()),
                    author: annotation.creator.name.clone(),
                    own: annotation.creator.device == device,
                    tags: annotation.tags.clone().unwrap_or_default(),
                    created: annotation.created,
                })
            })
            .collect();
        bookmarks.sort_by(|a, b| {
            a.page
                .cmp(&b.page)
                .then_with(|| a.created.cmp(&b.created))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(bookmarks)
    }

    /// Sets a bookmark named `name` on page `page` (from 0) of the file of `handle`. A
    /// file that is no document yet becomes one. Writes one `put`; undoing it moves the
    /// bookmark to the trash. A page may have more than one bookmark; whether a second one
    /// makes sense is the shell's to decide.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for an empty name or a page the file does not have,
    /// [`MarkupError::NotMarkable`] for a copy not taken over and an ambiguous file,
    /// [`MarkupError::Store`] if writing fails.
    pub fn create_bookmark(
        &self,
        handle: &DocumentHandle,
        page: u32,
        name: &str,
    ) -> Result<CreatedBookmark, MarkupError> {
        let name = checked_name(name)?;
        if page >= handle.facts.pages {
            return Err(MarkupError::Invalid(format!("no page {page}")));
        }
        let id = new_id();
        let before = self.identity.id();
        let doc = self.document_for_writing(handle)?;
        let author = self.settings.author();
        let annotation = Annotation {
            context: default_context(),
            id,
            kind: "Annotation".into(),
            motivation: Motivation::Bookmarking,
            created: time_of(self.clock.now_ms()),
            modified: None,
            creator: Creator {
                kind: Some("Person".into()),
                name: author.clone(),
                device: self.identity.id().to_urn(),
                extra: Map::new(),
            },
            body: Some(vec![name_body(name)]),
            tags: None,
            target: Target {
                source: doc,
                selector: Some(vec![Selector::Fragment(page_selector(page))]),
                extra: Map::new(),
            },
            style: Style {
                kind: StyleKind::Bookmark,
                color: None,
                opacity: None,
                width: None,
                font_size: None,
                tool: None,
                extra: Map::new(),
            },
            geometry: None,
            ink: None,
            pdf: Some(PdfRef {
                nm: pdf_nm(id),
                origin: PdfOrigin::App,
                extra: Map::new(),
            }),
            generator: None,
            extra: Map::new(),
        };
        annotation
            .validate()
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        self.store.write(Change {
            op: Op::Put,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base: None,
            data: Some(to_map(&annotation)?),
        })?;
        Ok(CreatedBookmark {
            bookmark: Bookmark {
                id,
                page,
                name: name.to_owned(),
                created: annotation.created.clone(),
                time: annotation.created,
                author,
                own: true,
                tags: Vec::new(),
            },
            written: Written {
                device_changed: self.identity.id() != before,
                undo: Some(UndoStep::delete(id, doc)),
            },
        })
    }

    /// Names the bookmark `id` `name`: a `patch` of `body` in which the name replaces the
    /// first text; other bodies stay. Undoing it sets the name from before again. The
    /// same name writes nothing; then [`Written::undo`] is `None`.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for an empty name, [`MarkupError::UnknownMarkup`] if there
    /// is no such bookmark outside the trash, [`MarkupError::Store`] if writing fails.
    pub fn rename_bookmark(&self, id: ObjectId, name: &str) -> Result<Written, MarkupError> {
        let name = checked_name(name)?;
        let (annotation, doc, fields) = self.annotation(id)?;
        if !is_bookmark(&annotation) {
            return Err(MarkupError::UnknownMarkup);
        }
        if name_of(&annotation) == name {
            return Ok(Written {
                device_changed: false,
                undo: None,
            });
        }
        let mut bodies = annotation.body.unwrap_or_default();
        match bodies.iter().position(|body| body.value.is_some()) {
            Some(at) => bodies[at].value = Some(name.to_owned()),
            None => bodies.push(name_body(name)),
        }
        let mut data = Map::new();
        data.insert(
            "body".into(),
            serde_json::to_value(&bodies).map_err(|err| MarkupError::Invalid(err.to_string()))?,
        );
        self.patch(id, doc, data, None, Some(&fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_not_empty() {
        assert_eq!(checked_name("  t-Tabelle ").ok(), Some("t-Tabelle"));
        assert!(checked_name("").is_err());
        assert!(checked_name(" \n ").is_err());
    }

    #[test]
    fn a_bookmark_body_carries_the_name_as_plain_text() -> Result<(), MarkupError> {
        let body = serde_json::to_value(name_body("Formelsammlung"))
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        assert_eq!(
            body,
            serde_json::json!({
                "type": "TextualBody",
                "format": "text/plain",
                "purpose": "describing",
                "value": "Formelsammlung"
            })
        );
        Ok(())
    }
}
