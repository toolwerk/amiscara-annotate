//! The own templates of this device: one Markdown file per template in the folder
//! `templates/` of the data folder of the app (data concept, section 10). They stay on the
//! device; the built-in template [`crate::STANDARD_TEMPLATE`] is no file.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::template::{Template, TemplateError};

/// Folder of the templates in the data folder of the app.
pub const TEMPLATES_FOLDER: &str = "templates";

/// Longest name of a template, in characters.
pub const MAX_NAME_CHARS: usize = 80;

const EXTENSION: &str = "md";

/// Why a template cannot be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateStoreError {
    /// Empty, longer than [`MAX_NAME_CHARS`], with `/`, `\`, `:` or a control character,
    /// starting with `.`, or the name of the built-in template.
    InvalidName,
    /// Another template has the name already.
    Exists,
    /// The text is no valid template.
    Template(TemplateError),
    /// Reading or writing failed.
    Io(String),
}

impl std::fmt::Display for TemplateStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName => write!(f, "invalid template name"),
            Self::Exists => write!(f, "a template of this name exists"),
            Self::Template(err) => write!(f, "{err}"),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for TemplateStoreError {}

fn io_error(err: &io::Error) -> TemplateStoreError {
    TemplateStoreError::Io(err.to_string())
}

/// The templates in one folder.
#[derive(Debug, Clone)]
pub struct TemplateStore {
    folder: PathBuf,
}

/// `name` without white space at the edges, if it may name a template.
fn checked(name: &str) -> Result<&str, TemplateStoreError> {
    let name = name.trim();
    let chars = name.chars().count();
    let bad_char = name
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control());
    if chars == 0
        || chars > MAX_NAME_CHARS
        || bad_char
        || name.starts_with('.')
        || name.to_lowercase() == crate::STANDARD_NAME.to_lowercase()
    {
        return Err(TemplateStoreError::InvalidName);
    }
    Ok(name)
}

impl TemplateStore {
    /// The templates in `templates/` of the data folder `data_folder`.
    #[must_use]
    pub fn new(data_folder: &Path) -> Self {
        Self {
            folder: data_folder.join(TEMPLATES_FOLDER),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}.{EXTENSION}"))
    }

    /// The names of the templates, ordered regardless of case. A missing folder holds none;
    /// a file that is not UTF-8 or no valid name is left out.
    ///
    /// # Errors
    ///
    /// [`TemplateStoreError::Io`] if the folder cannot be listed.
    pub fn list(&self) -> Result<Vec<String>, TemplateStoreError> {
        let entries = match fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(io_error(&err)),
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension()? != EXTENSION {
                    return None;
                }
                let name = path.file_stem()?.to_str()?.to_owned();
                (checked(&name).ok() == Some(name.as_str())).then_some(name)
            })
            .collect();
        names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b)));
        Ok(names)
    }

    /// The text of the template `name`.
    ///
    /// # Errors
    ///
    /// [`TemplateStoreError::InvalidName`] for a name no template can have,
    /// [`TemplateStoreError::Io`] if it is missing or cannot be read.
    pub fn text(&self, name: &str) -> Result<String, TemplateStoreError> {
        let name = checked(name)?;
        fs::read_to_string(self.path(name)).map_err(|err| io_error(&err))
    }

    /// Stores `text` as the template `name`, replacing one of the same name: first into a
    /// temporary file, then renamed over it. Creates the folder.
    ///
    /// # Errors
    ///
    /// [`TemplateStoreError::InvalidName`], [`TemplateStoreError::Template`] for a text that
    /// is no template, [`TemplateStoreError::Io`] if writing fails.
    pub fn save(&self, name: &str, text: &str) -> Result<(), TemplateStoreError> {
        let name = checked(name)?;
        Template::parse(text).map_err(TemplateStoreError::Template)?;
        fs::create_dir_all(&self.folder).map_err(|err| io_error(&err))?;
        let temporary = self
            .folder
            .join(format!(".{name}.tmp-{}", std::process::id()));
        let written = fs::File::create(&temporary).and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        });
        if let Err(err) = written.and_then(|()| fs::rename(&temporary, self.path(name))) {
            let _ = fs::remove_file(&temporary);
            return Err(io_error(&err));
        }
        Ok(())
    }

    /// Gives the template `old` the name `new`. The same name, also in another case, only
    /// changes the case.
    ///
    /// # Errors
    ///
    /// [`TemplateStoreError::InvalidName`] for either name, [`TemplateStoreError::Exists`] if
    /// another template is called `new`, [`TemplateStoreError::Io`] if `old` is missing or
    /// renaming fails.
    pub fn rename(&self, old: &str, new: &str) -> Result<(), TemplateStoreError> {
        let old = checked(old)?;
        let new = checked(new)?;
        let same = old.to_lowercase() == new.to_lowercase();
        if !same
            && self
                .list()?
                .iter()
                .any(|name| name.to_lowercase() == new.to_lowercase())
        {
            return Err(TemplateStoreError::Exists);
        }
        fs::rename(self.path(old), self.path(new)).map_err(|err| io_error(&err))
    }

    /// Removes the template `name`; a missing one is no error.
    ///
    /// # Errors
    ///
    /// [`TemplateStoreError::InvalidName`], [`TemplateStoreError::Io`] if removing fails.
    pub fn delete(&self, name: &str) -> Result<(), TemplateStoreError> {
        let name = checked(name)?;
        match fs::remove_file(self.path(name)) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(io_error(&err)),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::TemplateErrorKind;

    /// Empty folder of one test in the temp folder, removed again on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "amiscara-annotate-templates-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_folder_holds_no_templates() {
        let dir = TempDir::new("missing");
        assert_eq!(TemplateStore::new(&dir.0).list(), Ok(Vec::new()));
    }

    #[test]
    fn templates_are_saved_listed_renamed_and_deleted() {
        let dir = TempDir::new("cycle");
        let store = TemplateStore::new(&dir.0);
        store.save("zettel", "# {{title}}\n").expect("save");
        store
            .save(" Literatur ", "{{#annotations}}{{quote}}{{/annotations}}")
            .expect("save");
        assert_eq!(
            store.list(),
            Ok(vec!["Literatur".to_owned(), "zettel".to_owned()])
        );
        assert_eq!(store.text("zettel").as_deref(), Ok("# {{title}}\n"));
        store.save("zettel", "{{file}}").expect("overwrite");
        assert_eq!(store.text("zettel").as_deref(), Ok("{{file}}"));
        assert_eq!(
            store.rename("zettel", "literatur"),
            Err(TemplateStoreError::Exists)
        );
        store.rename("zettel", "Karten").expect("rename");
        store.rename("Karten", "karten").expect("case only");
        assert_eq!(
            store.list(),
            Ok(vec!["karten".to_owned(), "Literatur".to_owned()])
        );
        store.delete("karten").expect("delete");
        store.delete("karten").expect("missing is fine");
        assert_eq!(store.list(), Ok(vec!["Literatur".to_owned()]));
        let leftovers = fs::read_dir(dir.0.join(TEMPLATES_FOLDER))
            .expect("folder")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn names_and_texts_are_checked() {
        let dir = TempDir::new("checks");
        let store = TemplateStore::new(&dir.0);
        for bad in [
            "", "  ", "a/b", "a\\b", "a:b", ".x", "Standard", "standard", "x\ty",
        ] {
            assert_eq!(
                store.save(bad, "x"),
                Err(TemplateStoreError::InvalidName),
                "{bad:?}"
            );
        }
        assert_eq!(
            store.save(&"x".repeat(MAX_NAME_CHARS + 1), "x"),
            Err(TemplateStoreError::InvalidName)
        );
        assert!(store.save(&"ä".repeat(MAX_NAME_CHARS), "x").is_ok());
        assert!(matches!(
            store.save("kaputt", "{{titel}}"),
            Err(TemplateStoreError::Template(TemplateError {
                kind: TemplateErrorKind::UnknownName(_),
                ..
            }))
        ));
        assert!(store.text("fehlt").is_err());
    }

    #[test]
    fn other_files_are_left_out() {
        let dir = TempDir::new("others");
        let folder = dir.0.join(TEMPLATES_FOLDER);
        fs::create_dir_all(folder.join("ordner.md")).expect("folder");
        fs::write(folder.join("notiz.txt"), "x").expect("txt");
        fs::write(folder.join(".versteckt.md"), "x").expect("hidden");
        fs::write(folder.join("gut.md"), "x").expect("md");
        assert_eq!(
            TemplateStore::new(&dir.0).list(),
            Ok(vec!["gut".to_owned()])
        );
    }
}
