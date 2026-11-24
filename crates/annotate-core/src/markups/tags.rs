//! Tags of a markup: one `add` or `remove` line per tag, never `aa:tags` as a whole, so
//! that tags set at the same time on two devices both stay (data concept, 6.3; `docs/app.md`,
//! section „Annotationsliste und Lesezeichen“).
//!
//! A tag is written as the user means it: [`normalize_tag`] drops white space at the edges
//! and a leading `#`, and takes the spelling of a known tag that differs only in case, so
//! that „#Klausur“ joins „klausur“ instead of standing beside it.

use annotate_model::{Hlc, ObjectId, ObjectType, Op};
use annotate_store::Change;
use serde_json::{Map, Value};

use super::{LibraryMarkups, MarkupError, UndoStep, Written};

/// `input` as a tag: without white space at the edges and without leading `#`; the
/// spelling of a tag in `known` that differs from it only in case; `None` if nothing is
/// left.
#[must_use]
pub fn normalize_tag(input: &str, known: &[String]) -> Option<String> {
    let tag = input.trim().trim_start_matches('#').trim();
    if tag.is_empty() {
        return None;
    }
    if let Some(same) = known.iter().find(|known| known.as_str() == tag) {
        return Some(same.clone());
    }
    let lower = tag.to_lowercase();
    Some(
        known
            .iter()
            .find(|known| known.to_lowercase() == lower)
            .map_or_else(|| tag.to_owned(), Clone::clone),
    )
}

/// `tag` if it is written as [`normalize_tag`] leaves it.
fn checked(tag: &str) -> Result<&str, MarkupError> {
    if normalize_tag(tag, &[]).as_deref() == Some(tag) {
        Ok(tag)
    } else {
        Err(MarkupError::Invalid(format!("{tag:?} is no tag")))
    }
}

impl LibraryMarkups {
    /// Gives the markup `id` the tag `tag`, as one `add` line. Nothing is written if it has
    /// the tag already; then [`Written::undo`] is `None`. The time of the change
    /// (`modified`) stays: a tag changes no content.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for a tag that [`normalize_tag`] would change (empty, with
    /// white space at an edge or a leading `#`), else as [`LibraryMarkups::set_style`].
    pub fn add_tag(&self, id: ObjectId, tag: &str) -> Result<Written, MarkupError> {
        let tag = checked(tag)?;
        let (annotation, doc, _) = self.annotation(id)?;
        if annotation.tags.unwrap_or_default().iter().any(|t| t == tag) {
            return Ok(Written {
                device_changed: false,
                undo: None,
            });
        }
        let before = self.identity.id();
        let added = self.write_add(id, doc, tag)?;
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: Some(UndoStep::remove_tag(id, doc, tag, vec![added])),
        })
    }

    /// Takes the tag `tag` from the markup `id`: one `remove` line that names every addition
    /// of the tag this device has seen. An addition of another device that is not read
    /// yet stays. Nothing is written if the markup does not have the tag; then
    /// [`Written::undo`] is `None`.
    ///
    /// # Errors
    ///
    /// As [`LibraryMarkups::set_style`].
    pub fn remove_tag(&self, id: ObjectId, tag: &str) -> Result<Written, MarkupError> {
        let (_, doc, _) = self.annotation(id)?;
        let adds = self
            .store
            .object(&ObjectType::Annotation, id)?
            .map(|state| state.tag_adds(tag))
            .unwrap_or_default();
        if adds.is_empty() {
            return Ok(Written {
                device_changed: false,
                undo: None,
            });
        }
        let before = self.identity.id();
        self.write_remove(id, doc, tag, &adds)?;
        Ok(Written {
            device_changed: self.identity.id() != before,
            undo: Some(UndoStep::add_tag(id, doc, tag)),
        })
    }

    /// Writes `add` of `tag` on the annotation `id`; returns the time of the line, the id
    /// of the addition.
    pub(super) fn write_add(
        &self,
        id: ObjectId,
        doc: ObjectId,
        tag: &str,
    ) -> Result<Hlc, MarkupError> {
        let mut data = Map::new();
        data.insert("value".into(), Value::from(tag));
        let written = self.store.write(Change {
            op: Op::Add,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base: None,
            data: Some(data),
        })?;
        Ok(written.appended.line.hlc)
    }

    /// Writes `remove` of the additions `adds` of `tag` on the annotation `id`.
    pub(super) fn write_remove(
        &self,
        id: ObjectId,
        doc: ObjectId,
        tag: &str,
        adds: &[Hlc],
    ) -> Result<(), MarkupError> {
        let mut data = Map::new();
        data.insert("value".into(), Value::from(tag));
        data.insert(
            "adds".into(),
            serde_json::to_value(adds).map_err(|err| MarkupError::Invalid(err.to_string()))?,
        );
        self.store.write(Change {
            op: Op::Remove,
            t: ObjectType::Annotation,
            id,
            doc: Some(doc),
            base: None,
            data: Some(data),
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_written_as_meant() {
        let known = vec!["klausur".to_owned(), "DSGVO".to_owned()];
        let cases = [
            ("klausur", Some("klausur")),
            ("  #Klausur ", Some("klausur")),
            ("##neu", Some("neu")),
            ("# neu ", Some("neu")),
            ("dsgvo", Some("DSGVO")),
            ("Varianz", Some("Varianz")),
            ("Straße", Some("Straße")),
            ("", None),
            ("  # ", None),
            ("#", None),
        ];
        for (input, expected) in cases {
            assert_eq!(
                normalize_tag(input, &known).as_deref(),
                expected,
                "{input:?}"
            );
        }
        // Inside a tag, # and white space stay.
        assert_eq!(normalize_tag("c# kurs", &[]).as_deref(), Some("c# kurs"));
        // An exact match wins over another spelling.
        let both = vec!["Klausur".to_owned(), "klausur".to_owned()];
        assert_eq!(normalize_tag("klausur", &both).as_deref(), Some("klausur"));
    }

    #[test]
    fn only_normalized_tags_are_written() {
        assert!(checked("klausur").is_ok());
        for tag in ["", " klausur", "#klausur", "klausur "] {
            assert!(checked(tag).is_err(), "{tag:?}");
        }
    }
}
