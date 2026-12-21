//! The tools of this device: the line width of every tool and the favorites (tool, color
//! and width), kept in the section `[tools]` of [`crate::SETTINGS_FILE`] in the data folder of the
//! app (`docs/datenkonzept.md`, section 10; `docs/app.md`, section „Werkzeugleiste,
//! Palette und Rückgängig“). They stay on this device; [`crate::SettingsStore`] shares the file.
//!
//! ```toml
//! [tools]
//! version = 1
//!
//! [tools.widths]
//! pen = "thick"
//!
//! [[tools.favorites]]
//! tool = "marker"
//! color = "#FFD60A"
//! width = "medium"
//! ```
//!
//! The store reads the file once for its values. Every write reads it again and replaces only
//! what changed inside `[tools]`: other sections, other keys of `[tools]`, widths and
//! favorites of tools of a newer version stay as they are.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use toml::{Table, Value};

use crate::settings::{self, SettingsError};

/// Version of the section `[tools]` this core reads and writes.
pub const TOOLS_VERSION: i64 = 1;
/// Most favorites.
pub const MAX_FAVORITES: usize = 12;

/// A tool with a width or a favorite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tool {
    Pen,
    Marker,
    Fountain,
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Note,
    Textbox,
}

impl Tool {
    /// Every tool, in the order of the toolbar.
    pub const ALL: [Self; 13] = [
        Self::Pen,
        Self::Marker,
        Self::Fountain,
        Self::Highlight,
        Self::Underline,
        Self::Strikeout,
        Self::Squiggly,
        Self::Rect,
        Self::Ellipse,
        Self::Line,
        Self::Arrow,
        Self::Note,
        Self::Textbox,
    ];

    /// The name in the file.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pen => "pen",
            Self::Marker => "marker",
            Self::Fountain => "fountain",
            Self::Highlight => "highlight",
            Self::Underline => "underline",
            Self::Strikeout => "strikeout",
            Self::Squiggly => "squiggly",
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Note => "note",
            Self::Textbox => "textbox",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.as_str() == name)
    }
}

/// The width of a tool, a factor on its base width the shell knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolWidth {
    Thin,
    #[default]
    Medium,
    Thick,
}

impl ToolWidth {
    /// The name in the file.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Thin => "thin",
            Self::Medium => "medium",
            Self::Thick => "thick",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [Self::Thin, Self::Medium, Self::Thick]
            .into_iter()
            .find(|width| width.as_str() == name)
    }
}

/// A favorite: tool, color `#RRGGBB` and width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolFavorite {
    pub tool: Tool,
    pub color: String,
    pub width: ToolWidth,
}

/// What the store knows: the width of every tool with one set, and the favorites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSettings {
    /// Tools without an entry are [`ToolWidth::Medium`].
    pub widths: BTreeMap<Tool, ToolWidth>,
    pub favorites: Vec<ToolFavorite>,
}

impl ToolSettings {
    /// The settings without a `[tools]` section: every width medium, a yellow marker and a
    /// red pen as favorites. The favorites hold as long as the file names none, so setting a
    /// width keeps them; an empty list means none.
    #[must_use]
    pub fn defaults() -> Self {
        Self {
            widths: BTreeMap::new(),
            favorites: vec![
                ToolFavorite {
                    tool: Tool::Marker,
                    color: "#FFD60A".into(),
                    width: ToolWidth::Medium,
                },
                ToolFavorite {
                    tool: Tool::Pen,
                    color: "#FF453A".into(),
                    width: ToolWidth::Medium,
                },
            ],
        }
    }

    /// The width of `tool`.
    #[must_use]
    pub fn width(&self, tool: Tool) -> ToolWidth {
        self.widths.get(&tool).copied().unwrap_or_default()
    }
}

/// Why a change was not written. The store keeps it for this run either way, except for
/// [`ToolError::Invalid`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolError {
    /// The file could not be read or written.
    Io(String),
    /// The section `[tools]` has a newer version than this core; the file stays untouched.
    NewerFormat,
    /// The change breaks a rule: more than [`MAX_FAVORITES`] favorites, a color that is no
    /// `#RRGGBB`. Nothing changed.
    Invalid(String),
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(detail) => write!(f, "tools not saved: {detail}"),
            Self::NewerFormat => {
                f.write_str("tools not saved: the file has a newer format than this version")
            }
            Self::Invalid(detail) => write!(f, "invalid tools: {detail}"),
        }
    }
}

impl std::error::Error for ToolError {}

impl From<SettingsError> for ToolError {
    fn from(err: SettingsError) -> Self {
        match err {
            SettingsError::Io(detail) => Self::Io(detail),
            SettingsError::NewerFormat => Self::NewerFormat,
        }
    }
}

#[derive(Debug)]
struct State {
    settings: ToolSettings,
    /// Widths changed in this run that are not in the file yet.
    widths: BTreeMap<Tool, ToolWidth>,
    /// Whether the favorites changed in this run and are not in the file yet.
    favorites: bool,
    /// Why the file could not be read at the start: it is not written in this run, because
    /// the defaults would replace favorites nobody saw.
    unread: Option<ToolError>,
}

/// The tools of this device, read once and written after every change.
#[derive(Debug)]
pub struct ToolStore {
    dir: PathBuf,
    state: Mutex<State>,
}

/// Whether `color` is `#RRGGBB`.
fn is_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// The favorite `value` of the file; `None` for one of an unknown tool or with values
/// against the rules.
fn favorite(value: &Value) -> Option<ToolFavorite> {
    let table = value.as_table()?;
    let tool = Tool::parse(table.get("tool")?.as_str()?)?;
    let color = table.get("color")?.as_str()?;
    let width = table
        .get("width")
        .and_then(Value::as_str)
        .and_then(ToolWidth::parse)
        .unwrap_or_default();
    is_color(color).then(|| ToolFavorite {
        tool,
        color: color.to_owned(),
        width,
    })
}

/// Whether the favorite `value` of the file names a tool this core does not know: it stays
/// in the file when the favorites are written.
fn foreign_favorite(value: &Value) -> bool {
    value
        .as_table()
        .and_then(|table| table.get("tool"))
        .and_then(Value::as_str)
        .is_some_and(|name| Tool::parse(name).is_none())
}

fn favorite_value(favorite: &ToolFavorite) -> Value {
    let mut table = Table::new();
    table.insert("tool".into(), Value::from(favorite.tool.as_str()));
    table.insert("color".into(), Value::from(favorite.color.as_str()));
    table.insert("width".into(), Value::from(favorite.width.as_str()));
    Value::Table(table)
}

/// The settings in the section `tools` of `table`.
fn settings_of(table: &Table) -> ToolSettings {
    let Some(tools) = table.get("tools").and_then(Value::as_table) else {
        return ToolSettings::defaults();
    };
    let widths = tools
        .get("widths")
        .and_then(Value::as_table)
        .map(|widths| {
            widths
                .iter()
                .filter_map(|(name, width)| {
                    Some((Tool::parse(name)?, ToolWidth::parse(width.as_str()?)?))
                })
                .collect()
        })
        .unwrap_or_default();
    let favorites = match tools.get("favorites").and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(favorite).collect(),
        None => ToolSettings::defaults().favorites,
    };
    ToolSettings { widths, favorites }
}

/// Puts the favorites into `tools`; those of tools of a newer version stay behind them.
fn write_favorites(tools: &mut Table, favorites: &[ToolFavorite]) {
    let foreign: Vec<Value> = tools
        .get("favorites")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|v| foreign_favorite(v))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let list = favorites
        .iter()
        .map(favorite_value)
        .chain(foreign)
        .collect();
    tools.insert("favorites".into(), Value::Array(list));
}

/// Puts `changed` into the widths of `tools`; the others stay.
fn write_widths(tools: &mut Table, changed: &BTreeMap<Tool, ToolWidth>) {
    let mut widths = match tools.remove("widths") {
        Some(Value::Table(widths)) => widths,
        _ => Table::new(),
    };
    for (tool, width) in changed {
        widths.insert(tool.as_str().into(), Value::from(width.as_str()));
    }
    tools.insert("widths".into(), Value::Table(widths));
}

impl ToolStore {
    /// Reads [`crate::SETTINGS_FILE`] in `dir`. Never fails: a missing file gives the defaults; a
    /// file that is no TOML is renamed to `settings.toml.broken-<ms>` and gives the
    /// defaults, which the next change writes fresh. A newer version of `[tools]` is read as
    /// far as it is known and never written; a file that exists but cannot be read gives
    /// the defaults and is never written by this store, so its favorites are not lost.
    pub fn open(dir: &Path) -> Self {
        let (settings, unread) = match settings::read(dir) {
            Ok(table) => (settings_of(&table), None),
            Err(err) => (ToolSettings::defaults(), Some(ToolError::from(err))),
        };
        Self {
            dir: dir.to_path_buf(),
            state: Mutex::new(State {
                settings,
                widths: BTreeMap::new(),
                favorites: false,
                unread,
            }),
        }
    }

    /// The widths and favorites of this device.
    pub fn settings(&self) -> ToolSettings {
        self.lock().settings.clone()
    }

    /// Sets the width of `tool` and writes the file.
    ///
    /// # Errors
    ///
    /// [`ToolError::Io`] or [`ToolError::NewerFormat`] if the file was not written; the
    /// width holds for this run.
    pub fn set_width(&self, tool: Tool, width: ToolWidth) -> Result<(), ToolError> {
        let mut state = self.lock();
        state.settings.widths.insert(tool, width);
        state.widths.insert(tool, width);
        self.save(&mut state)
    }

    /// Replaces the favorites with `favorites` and writes the file; favorites of tools of a
    /// newer version stay behind them in the file.
    ///
    /// # Errors
    ///
    /// [`ToolError::Invalid`] for more than [`MAX_FAVORITES`] favorites or a color that is no
    /// `#RRGGBB`, nothing changes then; [`ToolError::Io`] or [`ToolError::NewerFormat`] if
    /// the file was not written, the favorites hold for this run.
    pub fn set_favorites(&self, favorites: &[ToolFavorite]) -> Result<(), ToolError> {
        if favorites.len() > MAX_FAVORITES {
            return Err(ToolError::Invalid(format!(
                "{} favorites, at most {MAX_FAVORITES}",
                favorites.len()
            )));
        }
        if let Some(bad) = favorites.iter().find(|favorite| !is_color(&favorite.color)) {
            return Err(ToolError::Invalid(format!(
                "color {:?} is no #RRGGBB",
                bad.color
            )));
        }
        let mut state = self.lock();
        state.settings.favorites = favorites.to_vec();
        state.favorites = true;
        self.save(&mut state)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the file again and writes what is not in it yet; after a failure the next write
    /// tries it once more.
    fn save(&self, state: &mut State) -> Result<(), ToolError> {
        if let Some(unread) = &state.unread {
            return Err(unread.clone());
        }
        settings::edit(&self.dir, |table| {
            if settings::is_newer(table, "tools", TOOLS_VERSION) {
                return Err(SettingsError::NewerFormat);
            }
            settings::edit_section(table, "tools", TOOLS_VERSION, |tools| {
                if !state.widths.is_empty() {
                    write_widths(tools, &state.widths);
                }
                if state.favorites {
                    write_favorites(tools, &state.settings.favorites);
                }
            });
            Ok(())
        })?;
        state.widths.clear();
        state.favorites = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SETTINGS_FILE;
    use std::fs;

    /// Empty folder of one test in the temp folder, removed again on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "amiscara-annotate-tools-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join(SETTINGS_FILE)
        }

        fn write(&self, text: &str) {
            fs::create_dir_all(&self.0).expect("folder");
            fs::write(self.file(), text).expect("file");
        }

        fn read(&self) -> String {
            fs::read_to_string(self.file()).expect("file")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn favorite(tool: Tool, color: &str, width: ToolWidth) -> ToolFavorite {
        ToolFavorite {
            tool,
            color: color.into(),
            width,
        }
    }

    #[test]
    fn without_a_file_the_defaults_hold_and_a_change_comes_back() -> Result<(), ToolError> {
        let dir = TempDir::new("roundtrip");
        let store = ToolStore::open(&dir.0);
        assert_eq!(store.settings(), ToolSettings::defaults());
        assert_eq!(store.settings().width(Tool::Pen), ToolWidth::Medium);
        store.set_width(Tool::Pen, ToolWidth::Thick)?;
        store.set_favorites(&[favorite(Tool::Rect, "#0A84FF", ToolWidth::Thin)])?;

        let again = ToolStore::open(&dir.0);
        let settings = again.settings();
        assert_eq!(settings.width(Tool::Pen), ToolWidth::Thick);
        assert_eq!(settings.width(Tool::Marker), ToolWidth::Medium);
        assert_eq!(
            settings.favorites,
            vec![favorite(Tool::Rect, "#0A84FF", ToolWidth::Thin)]
        );
        assert!(dir.read().contains("version = 1"), "{}", dir.read());
        Ok(())
    }

    #[test]
    fn favorites_hold_until_the_file_names_its_own() -> Result<(), ToolError> {
        let dir = TempDir::new("empty");
        // Setting a width writes `[tools]` without favorites: those from the start stay.
        ToolStore::open(&dir.0).set_width(Tool::Pen, ToolWidth::Thick)?;
        let store = ToolStore::open(&dir.0);
        assert_eq!(
            store.settings().favorites,
            ToolSettings::defaults().favorites
        );
        // Removing all of them is a list of none.
        store.set_favorites(&[])?;
        assert!(ToolStore::open(&dir.0).settings().favorites.is_empty());
        Ok(())
    }

    #[test]
    fn other_sections_and_unknown_tools_stay() -> Result<(), ToolError> {
        let dir = TempDir::new("foreign");
        dir.write(
            r##"author = "Frank"

[ai]
provider = "local"

[tools]
version = 1
future = true

[tools.widths]
pen = "thin"
chalk = "thick"
marker = "huge"

[[tools.favorites]]
tool = "chalk"
color = "#FFFFFF"

[[tools.favorites]]
tool = "pen"
color = "#FF453A"
width = "thick"

[[tools.favorites]]
tool = "pen"
color = "red"
"##,
        );
        let store = ToolStore::open(&dir.0);
        let settings = store.settings();
        assert_eq!(settings.width(Tool::Pen), ToolWidth::Thin);
        // An unknown width counts as medium.
        assert_eq!(settings.width(Tool::Marker), ToolWidth::Medium);
        assert_eq!(
            settings.favorites,
            vec![favorite(Tool::Pen, "#FF453A", ToolWidth::Thick)]
        );

        store.set_width(Tool::Line, ToolWidth::Thick)?;
        store.set_favorites(&[favorite(Tool::Marker, "#30D158", ToolWidth::Medium)])?;
        let text = dir.read();
        let table: Table = text
            .parse()
            .map_err(|err| ToolError::Io(format!("{err}")))?;
        assert_eq!(table.get("author").and_then(Value::as_str), Some("Frank"));
        assert!(table.get("ai").is_some_and(Value::is_table));
        let tools = table
            .get("tools")
            .and_then(Value::as_table)
            .ok_or(ToolError::NewerFormat)?;
        assert_eq!(tools.get("future").and_then(Value::as_bool), Some(true));
        let widths = tools
            .get("widths")
            .and_then(Value::as_table)
            .ok_or(ToolError::NewerFormat)?;
        assert_eq!(widths.get("chalk").and_then(Value::as_str), Some("thick"));
        assert_eq!(widths.get("line").and_then(Value::as_str), Some("thick"));
        let favorites = tools
            .get("favorites")
            .and_then(Value::as_array)
            .ok_or(ToolError::NewerFormat)?;
        let names: Vec<&str> = favorites
            .iter()
            .filter_map(|f| f.get("tool").and_then(Value::as_str))
            .collect();
        assert_eq!(names, vec!["marker", "chalk"]);
        Ok(())
    }

    #[test]
    fn a_broken_file_is_set_aside() -> Result<(), ToolError> {
        let dir = TempDir::new("broken");
        dir.write("[tools\nversion = ");
        let store = ToolStore::open(&dir.0);
        assert_eq!(store.settings(), ToolSettings::defaults());
        let names: Vec<String> = fs::read_dir(&dir.0)
            .expect("folder")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(names[0].starts_with("settings.toml.broken-"), "{names:?}");
        // The next change writes a fresh file beside it.
        store.set_width(Tool::Pen, ToolWidth::Thin)?;
        assert_eq!(
            ToolStore::open(&dir.0).settings().width(Tool::Pen),
            ToolWidth::Thin
        );
        Ok(())
    }

    #[test]
    fn a_file_not_readable_at_the_start_is_not_written() -> std::io::Result<()> {
        let dir = TempDir::new("unread");
        // A folder in its place cannot be read, on every platform and for every user.
        fs::create_dir_all(dir.file())?;
        let store = ToolStore::open(&dir.0);
        assert_eq!(store.settings(), ToolSettings::defaults());
        fs::remove_dir(dir.file())?;
        let text = "[tools]\nversion = 1\nfavorites = []\n";
        dir.write(text);
        assert!(matches!(
            store.set_width(Tool::Pen, ToolWidth::Thick),
            Err(ToolError::Io(_))
        ));
        assert_eq!(dir.read(), text);
        assert_eq!(store.settings().width(Tool::Pen), ToolWidth::Thick);
        Ok(())
    }

    #[test]
    fn a_failed_write_is_made_up_for_by_the_next() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempDir::new("pending");
        let store = ToolStore::open(&dir.0);
        let marker = favorite(Tool::Marker, "#30D158", ToolWidth::Thin);
        // A folder in place of the file lets every write fail.
        fs::create_dir_all(dir.file())?;
        assert!(store.set_width(Tool::Pen, ToolWidth::Thick).is_err());
        assert!(store.set_favorites(std::slice::from_ref(&marker)).is_err());
        fs::remove_dir(dir.file())?;
        store.set_width(Tool::Marker, ToolWidth::Thin)?;
        let settings = ToolStore::open(&dir.0).settings();
        assert_eq!(settings.width(Tool::Pen), ToolWidth::Thick);
        assert_eq!(settings.width(Tool::Marker), ToolWidth::Thin);
        assert_eq!(settings.favorites, vec![marker]);
        Ok(())
    }

    #[test]
    fn a_newer_version_is_read_but_never_written() {
        let dir = TempDir::new("newer");
        let text = "[tools]\nversion = 2\n\n[tools.widths]\npen = \"thick\"\n";
        dir.write(text);
        let store = ToolStore::open(&dir.0);
        assert_eq!(store.settings().width(Tool::Pen), ToolWidth::Thick);
        assert_eq!(
            store.set_width(Tool::Pen, ToolWidth::Thin),
            Err(ToolError::NewerFormat)
        );
        // For this run the change holds, the file stays.
        assert_eq!(store.settings().width(Tool::Pen), ToolWidth::Thin);
        assert_eq!(dir.read(), text);
    }

    #[test]
    fn too_many_favorites_and_bad_colors_are_refused() {
        let dir = TempDir::new("invalid");
        let store = ToolStore::open(&dir.0);
        let many = vec![favorite(Tool::Pen, "#000000", ToolWidth::Thin); MAX_FAVORITES + 1];
        assert!(matches!(
            store.set_favorites(&many),
            Err(ToolError::Invalid(_))
        ));
        assert!(matches!(
            store.set_favorites(&[favorite(Tool::Pen, "#00000G", ToolWidth::Thin)]),
            Err(ToolError::Invalid(_))
        ));
        assert_eq!(store.settings(), ToolSettings::defaults());
        assert!(!dir.file().exists());
        let full = vec![favorite(Tool::Pen, "#000000", ToolWidth::Thin); MAX_FAVORITES];
        assert_eq!(store.set_favorites(&full), Ok(()));
    }
}
