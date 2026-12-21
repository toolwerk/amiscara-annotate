//! The settings of this device in [`SETTINGS_FILE`] in the data folder of the app: the author
//! name of new annotations and the page theme (`docs/datenkonzept.md`, section 10;
//! `docs/store.md`, section „Einstellungen“). The tools of [`crate::ToolStore`] share the file.
//!
//! ```toml
//! author = "Frank"
//!
//! [app]
//! version = 1
//! page_theme = "sepia"
//! ```
//!
//! Every write reads the file again under one lock per process and replaces only its own
//! keys, so the settings and the tools never overwrite each other.

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use toml::{Table, Value};

/// Name of the file in the data folder of the app.
pub const SETTINGS_FILE: &str = "settings.toml";
/// Version of the section `[app]` this core reads and writes.
pub const APP_VERSION: i64 = 1;
/// Most characters (Unicode scalar values) of the author name.
pub const MAX_AUTHOR_CHARS: usize = 100;

/// Held while a part of the app reads, changes and writes the file.
static WRITING: Mutex<()> = Mutex::new(());

/// Why a setting was not written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    /// The file could not be read or written.
    Io(String),
    /// The section has a newer version than this core; the file stays untouched.
    NewerFormat,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(detail) => write!(f, "settings not saved: {detail}"),
            Self::NewerFormat => {
                f.write_str("settings not saved: the file has a newer format than this version")
            }
        }
    }
}

impl std::error::Error for SettingsError {}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

/// The file in `dir` as a table, empty without one. A file that is no TOML is renamed to
/// `settings.toml.broken-<ms>` and counts as none. Call with [`WRITING`] held.
fn read_or_set_aside(dir: &Path) -> Result<Table, SettingsError> {
    let path = dir.join(SETTINGS_FILE);
    let text = match fs::read(&path) {
        Ok(bytes) => String::from_utf8(bytes).ok(),
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Table::new()),
        Err(err) => {
            return Err(SettingsError::Io(format!(
                "{SETTINGS_FILE} not readable: {err}"
            )));
        }
    };
    if let Some(table) = text.and_then(|text| text.parse::<Table>().ok()) {
        return Ok(table);
    }
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".broken-{}", now_millis()));
    fs::rename(&path, &aside).map_err(|err| {
        SettingsError::Io(format!(
            "{SETTINGS_FILE} not readable and not set aside: {err}"
        ))
    })?;
    Ok(Table::new())
}

/// Reads the file in `dir`, see [`read_or_set_aside`].
pub(crate) fn read(dir: &Path) -> Result<Table, SettingsError> {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    read_or_set_aside(dir)
}

/// Reads the file in `dir` again, changes it with `change` and replaces it: first a
/// temporary file, then renamed over it. An error of `change` leaves the file as it is.
pub(crate) fn edit(
    dir: &Path,
    change: impl FnOnce(&mut Table) -> Result<(), SettingsError>,
) -> Result<(), SettingsError> {
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut table = read_or_set_aside(dir)?;
    change(&mut table)?;
    let io = |err: std::io::Error| SettingsError::Io(err.to_string());
    let text = toml::to_string(&table).map_err(|err| SettingsError::Io(err.to_string()))?;
    fs::create_dir_all(dir).map_err(io)?;
    let temp = dir.join(format!("{SETTINGS_FILE}.tmp-{}", std::process::id()));
    fs::write(&temp, text).map_err(io)?;
    fs::rename(&temp, dir.join(SETTINGS_FILE)).map_err(io)
}

/// Whether the section `name` of `table` has a version above `version`.
pub(crate) fn is_newer(table: &Table, name: &str, version: i64) -> bool {
    table
        .get(name)
        .and_then(|section| section.get("version"))
        .and_then(Value::as_integer)
        .is_some_and(|found| found > version)
}

/// Changes the section `name` of `table` with `change`; a missing section (or one that is no
/// table) is created with `version`.
pub(crate) fn edit_section(
    table: &mut Table,
    name: &str,
    version: i64,
    change: impl FnOnce(&mut Table),
) {
    let mut section = match table.remove(name) {
        Some(Value::Table(section)) => section,
        _ => Table::new(),
    };
    section
        .entry("version")
        .or_insert_with(|| Value::from(version));
    change(&mut section);
    table.insert(name.into(), Value::Table(section));
}

/// The author name as stored: without control characters and spaces around it, at most
/// [`MAX_AUTHOR_CHARS`] characters; `None` if nothing is left.
fn clean_author(name: &str) -> Option<String> {
    let visible: String = name.chars().filter(|c| !c.is_control()).collect();
    let short: String = visible.trim().chars().take(MAX_AUTHOR_CHARS).collect();
    let short = short.trim_end();
    (!short.is_empty()).then(|| short.to_owned())
}

/// Author name and page theme of this device. It holds nothing in memory: reading takes the
/// file as it is, so two stores of one folder always agree.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    dir: PathBuf,
}

impl SettingsStore {
    /// The settings in `dir`, the data folder of the app. Reads nothing yet.
    #[must_use]
    pub fn open(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    /// The name new annotations carry; `None` without one or if the file cannot be read.
    #[must_use]
    pub fn author(&self) -> Option<String> {
        let table = read(&self.dir).ok()?;
        table
            .get("author")
            .and_then(Value::as_str)
            .and_then(clean_author)
    }

    /// Sets the name of new annotations: without control characters and spaces around it, cut
    /// at [`MAX_AUTHOR_CHARS`]; an empty one or `None` removes it. Annotations that exist keep
    /// theirs.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Io`] if the file was not written; the old name holds.
    pub fn set_author(&self, name: Option<&str>) -> Result<(), SettingsError> {
        edit(&self.dir, |table| {
            match name.and_then(clean_author) {
                Some(name) => table.insert("author".into(), Value::from(name)),
                None => table.remove("author"),
            };
            Ok(())
        })
    }

    /// The page theme of every document without its own, as the shell named it; `None` if
    /// none is stored.
    #[must_use]
    pub fn page_theme(&self) -> Option<String> {
        let table = read(&self.dir).ok()?;
        let theme = table.get("app")?.get("page_theme")?.as_str()?;
        Some(theme.to_owned())
    }

    /// Stores the page theme.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Io`] if the file was not written, [`SettingsError::NewerFormat`] if
    /// `[app]` comes from a newer version; the old theme holds.
    pub fn set_page_theme(&self, theme: &str) -> Result<(), SettingsError> {
        edit(&self.dir, |table| {
            if is_newer(table, "app", APP_VERSION) {
                return Err(SettingsError::NewerFormat);
            }
            edit_section(table, "app", APP_VERSION, |app| {
                app.insert("page_theme".into(), Value::from(theme));
            });
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Tool, ToolStore, ToolWidth};

    /// Empty folder of one test in the temp folder, removed again on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "amiscara-annotate-settings-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn write(&self, bytes: &[u8]) {
            fs::create_dir_all(&self.0).expect("folder");
            fs::write(self.0.join(SETTINGS_FILE), bytes).expect("file");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn author_and_theme_come_back() -> Result<(), SettingsError> {
        let dir = TempDir::new("roundtrip");
        let store = SettingsStore::open(&dir.0);
        assert_eq!(store.author(), None);
        assert_eq!(store.page_theme(), None);
        store.set_author(Some("  Frank\n "))?;
        store.set_page_theme("sepia")?;
        let again = SettingsStore::open(&dir.0);
        assert_eq!(again.author().as_deref(), Some("Frank"));
        assert_eq!(again.page_theme().as_deref(), Some("sepia"));
        again.set_author(Some(" \t "))?;
        assert_eq!(store.author(), None);
        assert_eq!(store.page_theme().as_deref(), Some("sepia"));
        Ok(())
    }

    #[test]
    fn a_long_name_is_cut_at_characters() -> Result<(), SettingsError> {
        let dir = TempDir::new("long");
        let store = SettingsStore::open(&dir.0);
        store.set_author(Some(&"ä".repeat(MAX_AUTHOR_CHARS + 5)))?;
        assert_eq!(store.author(), Some("ä".repeat(MAX_AUTHOR_CHARS)));
        Ok(())
    }

    #[test]
    fn tools_and_settings_do_not_overwrite_each_other() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempDir::new("shared");
        // The tools are read before the author is there and written after it.
        let tools = ToolStore::open(&dir.0);
        let store = SettingsStore::open(&dir.0);
        store.set_author(Some("Frank"))?;
        tools.set_width(Tool::Pen, ToolWidth::Thick)?;
        store.set_page_theme("night")?;
        tools.set_favorites(&[])?;
        assert_eq!(store.author().as_deref(), Some("Frank"));
        assert_eq!(store.page_theme().as_deref(), Some("night"));
        let settings = ToolStore::open(&dir.0).settings();
        assert_eq!(settings.width(Tool::Pen), ToolWidth::Thick);
        assert!(settings.favorites.is_empty());
        Ok(())
    }

    /// The tools write on their own queue while the user types a name.
    #[test]
    fn writing_at_the_same_time_loses_nothing() {
        let dir = TempDir::new("parallel");
        let tools = ToolStore::open(&dir.0);
        let store = SettingsStore::open(&dir.0);
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                for round in 0..200 {
                    let width = [ToolWidth::Thin, ToolWidth::Thick][round % 2];
                    assert_eq!(tools.set_width(Tool::Pen, width), Ok(()));
                }
            });
            start.wait();
            for round in 0..200 {
                let name = format!("Name {round}");
                assert_eq!(store.set_author(Some(&name)), Ok(()));
                assert_eq!(store.author(), Some(name));
            }
        });
        assert_eq!(
            ToolStore::open(&dir.0).settings().width(Tool::Pen),
            ToolWidth::Thick
        );
        assert_eq!(store.author().as_deref(), Some("Name 199"));
    }

    #[test]
    fn a_broken_file_is_set_aside() -> Result<(), SettingsError> {
        for (name, bytes) in [
            ("toml", &b"[app\n"[..]),
            ("utf8", &b"author = \"\xff\""[..]),
        ] {
            let dir = TempDir::new(&format!("broken-{name}"));
            dir.write(bytes);
            let store = SettingsStore::open(&dir.0);
            store.set_author(Some("Frank"))?;
            assert_eq!(store.author().as_deref(), Some("Frank"));
            let aside = fs::read_dir(&dir.0)
                .expect("folder")
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .filter(|name| name.starts_with("settings.toml.broken-"))
                .count();
            assert_eq!(aside, 1);
        }
        Ok(())
    }

    #[test]
    fn a_newer_app_section_is_read_but_not_written() -> Result<(), SettingsError> {
        let dir = TempDir::new("newer");
        dir.write(b"[app]\nversion = 2\npage_theme = \"night\"\n");
        let store = SettingsStore::open(&dir.0);
        assert_eq!(store.page_theme().as_deref(), Some("night"));
        assert_eq!(
            store.set_page_theme("light"),
            Err(SettingsError::NewerFormat)
        );
        assert_eq!(store.page_theme().as_deref(), Some("night"));
        // The author is no part of the section.
        store.set_author(Some("Frank"))?;
        assert_eq!(store.author().as_deref(), Some("Frank"));
        Ok(())
    }
}
