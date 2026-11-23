//! What the app remembers about libraries on this device: which libraries it knows, the
//! favorites and the documents opened last.
//!
//! Lies in the data folder of the app (`docs/datenkonzept.md`, section 10), never in a
//! library: `libraries.json` holds the libraries with their bookmark, `shelf.json` favorites
//! and "Recent". Both belong to this device alone and are not synchronised; favorites and
//! "Recent" hang on the path of a document inside its library, so renaming a file loses them.
//!
//! Every change is written at once and atomically (temporary file, then rename). If a write
//! fails, the state in memory stays as it was. A change that touches both files
//! (removing a library) can leave the first one written when the second fails; opening the
//! shelf drops favorites and "Recent" of libraries that are gone. The library itself is then
//! gone from disk although the app still shows it with the error, until the next start.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// File of the known libraries inside the data folder.
pub const LIBRARIES_FILE: &str = "libraries.json";
/// File of favorites and "Recent" inside the data folder.
pub const SHELF_FILE: &str = "shelf.json";
/// Format version this build writes and reads.
const FORMAT: u64 = 1;
/// How many documents "Recent" keeps.
pub const RECENT_LIMIT: usize = 30;

/// A library the app knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRecord {
    /// Identifier, chosen by the shell (a UUID) when the library is added.
    pub id: String,
    /// Name shown in the sidebar.
    pub name: String,
    /// Path of the folder when it was last resolved, absolute.
    pub path: String,
    /// Bookmark of the folder (security-scoped on the Mac), stored as hex.
    #[serde(with = "hex")]
    pub bookmark: Vec<u8>,
}

/// A favorite: a document by its path inside a library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Favorite {
    pub library: String,
    pub path: String,
}

/// What a "Recent" entry points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RecentTarget {
    /// A document of a library, by its path inside it.
    Library { library: String, path: String },
    /// A file opened on its own (⌘O), by its bookmark.
    Single {
        name: String,
        #[serde(with = "hex")]
        bookmark: Vec<u8>,
    },
}

impl RecentTarget {
    /// Whether both point at the same document. Two single files count as the same when
    /// their bookmarks are equal or when name, size and time of the last change agree: a
    /// bookmark made twice for the same file is not always the same data.
    fn same_as(&self, own: &Recent, other: &Recent) -> bool {
        match (self, &other.target) {
            (
                Self::Library { library, path },
                RecentTarget::Library {
                    library: other_library,
                    path: other_path,
                },
            ) => library == other_library && path == other_path,
            (
                Self::Single { name, bookmark },
                RecentTarget::Single {
                    name: other_name,
                    bookmark: other_bookmark,
                },
            ) => {
                bookmark == other_bookmark
                    || (name == other_name
                        && own.size == other.size
                        && own.modified_ms == other.modified_ms)
            }
            _ => false,
        }
    }
}

/// One entry of "Recent".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub target: RecentTarget,
    /// Size in bytes when it was opened.
    pub size: u64,
    /// Time of the last change of the file when it was opened, ms since 1970.
    pub modified_ms: u64,
    /// When it was opened, ms since 1970.
    pub opened_ms: u64,
}

/// Error of the shelf. Carries only owned data, so it can cross the FFI boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShelfError {
    /// A file was written by a newer version of the app; nothing is read or written.
    NewerFormat,
    /// The folder or the identifier is already a library.
    AlreadyKnown,
    /// The folder lies inside the library `name`, or the library `name` inside it.
    Nested { name: String },
    /// No library has this identifier.
    UnknownLibrary,
    /// Reading or writing a file failed.
    Io(String),
}

impl fmt::Display for ShelfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NewerFormat => f.write_str("written by a newer version of the app"),
            Self::AlreadyKnown => f.write_str("library already known"),
            Self::Nested { name } => write!(f, "nested with the library {name}"),
            Self::UnknownLibrary => f.write_str("unknown library"),
            Self::Io(detail) => write!(f, "shelf file error: {detail}"),
        }
    }
}

impl std::error::Error for ShelfError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct LibrariesFile {
    v: u64,
    libraries: Vec<LibraryRecord>,
}

impl Default for LibrariesFile {
    fn default() -> Self {
        Self {
            v: FORMAT,
            libraries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ShelfFile {
    v: u64,
    favorites: Vec<Favorite>,
    recent: Vec<Recent>,
}

impl Default for ShelfFile {
    fn default() -> Self {
        Self {
            v: FORMAT,
            favorites: Vec::new(),
            recent: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct State {
    libraries: LibrariesFile,
    shelf: ShelfFile,
}

/// Libraries, favorites and "Recent" of this device, kept in the data folder of the app.
pub struct Shelf {
    folder: PathBuf,
    state: Mutex<State>,
}

fn lock(state: &Mutex<State>) -> Result<MutexGuard<'_, State>, ShelfError> {
    state
        .lock()
        .map_err(|_| ShelfError::Io("shelf lock poisoned".into()))
}

/// Parts of an absolute path, empty parts left out, so `/a/b/` and `/a/b` are the same.
fn parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

/// Whether `inner` lies strictly inside `outer`, compared by whole parts.
fn inside(inner: &[&str], outer: &[&str]) -> bool {
    inner.len() > outer.len() && inner.starts_with(outer)
}

/// What reading one file gave.
enum Loaded<T> {
    Missing,
    Read(T),
    /// Not readable as this format: set aside and start empty.
    Broken,
}

impl Shelf {
    /// Reads the shelf from `data_folder`.
    ///
    /// A missing file counts as empty. A file that is no readable JSON of this format is
    /// renamed to `<name>.broken-<ms>` and counts as empty, so a broken file never blocks
    /// the app and is not lost either. A file of a newer format fails with
    /// [`ShelfError::NewerFormat`] before anything is written.
    pub fn open(data_folder: &Path) -> Result<Self, ShelfError> {
        let libraries_path = data_folder.join(LIBRARIES_FILE);
        let shelf_path = data_folder.join(SHELF_FILE);
        let libraries = read::<LibrariesFile>(&libraries_path)?;
        let shelf = read::<ShelfFile>(&shelf_path)?;
        let libraries = settle(libraries, &libraries_path)?;
        let mut shelf = settle(shelf, &shelf_path)?;
        // A remove whose second write failed can leave entries of a library that is gone.
        let known = |id: &str| libraries.libraries.iter().any(|library| library.id == id);
        shelf.favorites.retain(|favorite| known(&favorite.library));
        shelf.recent.retain(|recent| match &recent.target {
            RecentTarget::Library { library, .. } => known(library),
            RecentTarget::Single { .. } => true,
        });
        Ok(Self {
            folder: data_folder.to_owned(),
            state: Mutex::new(State { libraries, shelf }),
        })
    }

    /// The known libraries, in the order they were added.
    pub fn libraries(&self) -> Result<Vec<LibraryRecord>, ShelfError> {
        Ok(lock(&self.state)?.libraries.libraries.clone())
    }

    /// Adds the folder at `path` as a library.
    ///
    /// Refused if the identifier or the folder is already known ([`ShelfError::AlreadyKnown`])
    /// or if the folder lies inside a known library or holds one ([`ShelfError::Nested`]).
    pub fn add_library(
        &self,
        id: &str,
        name: &str,
        path: &str,
        bookmark: Vec<u8>,
    ) -> Result<(), ShelfError> {
        self.change(|state| {
            if state.libraries.libraries.iter().any(|known| known.id == id) {
                return Err(ShelfError::AlreadyKnown);
            }
            check_place(&state.libraries.libraries, None, path)?;
            state.libraries.libraries.push(LibraryRecord {
                id: id.to_owned(),
                name: name.to_owned(),
                path: path.to_owned(),
                bookmark,
            });
            Ok(())
        })
    }

    /// Stores a new path and bookmark for the library `id`, after a stale bookmark or when
    /// the folder is chosen anew. The same checks as [`Shelf::add_library`] apply.
    pub fn update_library(
        &self,
        id: &str,
        path: &str,
        bookmark: Vec<u8>,
    ) -> Result<(), ShelfError> {
        self.change(|state| {
            let libraries = &mut state.libraries.libraries;
            let index = libraries
                .iter()
                .position(|known| known.id == id)
                .ok_or(ShelfError::UnknownLibrary)?;
            check_place(libraries, Some(id), path)?;
            libraries[index].path = path.to_owned();
            libraries[index].bookmark = bookmark;
            Ok(())
        })
    }

    /// Forgets the library `id` with its favorites and its entries in "Recent". Its folder
    /// and the files in it stay untouched.
    pub fn remove_library(&self, id: &str) -> Result<(), ShelfError> {
        self.change(|state| {
            let before = state.libraries.libraries.len();
            state.libraries.libraries.retain(|known| known.id != id);
            if state.libraries.libraries.len() == before {
                return Err(ShelfError::UnknownLibrary);
            }
            state
                .shelf
                .favorites
                .retain(|favorite| favorite.library != id);
            state.shelf.recent.retain(|recent| {
                !matches!(&recent.target, RecentTarget::Library { library, .. } if library == id)
            });
            Ok(())
        })
    }

    /// Marks the document at `path` of library `library` as favorite, or takes the mark away.
    pub fn set_favorite(
        &self,
        library: &str,
        path: &str,
        favorite: bool,
    ) -> Result<(), ShelfError> {
        self.change(|state| {
            if !state
                .libraries
                .libraries
                .iter()
                .any(|known| known.id == library)
            {
                return Err(ShelfError::UnknownLibrary);
            }
            let favorites = &mut state.shelf.favorites;
            let present = favorites
                .iter()
                .position(|f| f.library == library && f.path == path);
            match (present, favorite) {
                (None, true) => favorites.push(Favorite {
                    library: library.to_owned(),
                    path: path.to_owned(),
                }),
                (Some(index), false) => {
                    favorites.remove(index);
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// The favorites, in the order they were marked.
    pub fn favorites(&self) -> Result<Vec<Favorite>, ShelfError> {
        Ok(lock(&self.state)?.shelf.favorites.clone())
    }

    /// Notes that a document was opened. An entry for the same document is replaced, the
    /// newest comes first, at most [`RECENT_LIMIT`] stay.
    pub fn note_opened(&self, recent: Recent) -> Result<(), ShelfError> {
        self.change(|state| {
            if let RecentTarget::Library { library, .. } = &recent.target
                && !state
                    .libraries
                    .libraries
                    .iter()
                    .any(|known| &known.id == library)
            {
                return Err(ShelfError::UnknownLibrary);
            }
            let list = &mut state.shelf.recent;
            list.retain(|other| !recent.target.same_as(&recent, other));
            list.insert(0, recent);
            // Stable: an entry opened at the same time as another stays in front of it.
            list.sort_by_key(|entry| std::cmp::Reverse(entry.opened_ms));
            list.truncate(RECENT_LIMIT);
            Ok(())
        })
    }

    /// "Recent", newest first.
    pub fn recent(&self) -> Result<Vec<Recent>, ShelfError> {
        Ok(lock(&self.state)?.shelf.recent.clone())
    }

    /// When the documents of library `library` were last opened, by their path, from
    /// "Recent". A document that is not in it has no entry.
    pub fn last_opened(&self, library: &str) -> Result<HashMap<String, u64>, ShelfError> {
        let state = lock(&self.state)?;
        let mut opened = HashMap::new();
        for recent in &state.shelf.recent {
            if let RecentTarget::Library { library: own, path } = &recent.target
                && own == library
            {
                opened.entry(path.clone()).or_insert(recent.opened_ms);
            }
        }
        Ok(opened)
    }

    /// Applies `change` to a copy of the state, writes the files that changed and keeps the
    /// copy only if every write succeeded.
    fn change(
        &self,
        change: impl FnOnce(&mut State) -> Result<(), ShelfError>,
    ) -> Result<(), ShelfError> {
        let mut state = lock(&self.state)?;
        let mut next = state.clone();
        change(&mut next)?;
        if next.libraries != state.libraries {
            write_atomically(&self.folder, LIBRARIES_FILE, &next.libraries)?;
        }
        if next.shelf != state.shelf {
            write_atomically(&self.folder, SHELF_FILE, &next.shelf)?;
        }
        *state = next;
        Ok(())
    }
}

/// Refuses `path` if it is a known library or nested with one. `own` is left out (update).
fn check_place(
    libraries: &[LibraryRecord],
    own: Option<&str>,
    path: &str,
) -> Result<(), ShelfError> {
    let new = parts(path);
    for known in libraries {
        if Some(known.id.as_str()) == own {
            continue;
        }
        let other = parts(&known.path);
        if other == new {
            return Err(ShelfError::AlreadyKnown);
        }
        if inside(&new, &other) || inside(&other, &new) {
            return Err(ShelfError::Nested {
                name: known.name.clone(),
            });
        }
    }
    Ok(())
}

/// Reads one file without writing anything.
fn read<T: DeserializeOwned>(path: &Path) -> Result<Loaded<T>, ShelfError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(err) => return Err(ShelfError::Io(format!("{}: {err}", path.display()))),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Ok(Loaded::Broken);
    };
    match value.get("v").and_then(serde_json::Value::as_u64) {
        Some(version) if version > FORMAT => return Err(ShelfError::NewerFormat),
        Some(FORMAT) => {}
        _ => return Ok(Loaded::Broken),
    }
    Ok(serde_json::from_value(value).map_or(Loaded::Broken, Loaded::Read))
}

/// Turns what was read into a state, setting a broken file aside.
fn settle<T: Default>(loaded: Loaded<T>, path: &Path) -> Result<T, ShelfError> {
    match loaded {
        Loaded::Missing => Ok(T::default()),
        Loaded::Read(value) => Ok(value),
        Loaded::Broken => {
            let millis = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_millis());
            let mut aside = path.as_os_str().to_owned();
            aside.push(format!(".broken-{millis}"));
            fs::rename(path, &aside)
                .map_err(|err| ShelfError::Io(format!("{}: {err}", path.display())))?;
            Ok(T::default())
        }
    }
}

/// Writes `value` as JSON to `folder/name`: first to a temporary file, then renamed over it.
fn write_atomically<T: Serialize>(folder: &Path, name: &str, value: &T) -> Result<(), ShelfError> {
    let io_error = |err: io::Error| ShelfError::Io(format!("{name}: {err}"));
    let mut json =
        serde_json::to_vec_pretty(value).map_err(|err| ShelfError::Io(format!("{name}: {err}")))?;
    json.push(b'\n');
    fs::create_dir_all(folder).map_err(io_error)?;
    let temporary = folder.join(format!("{name}.tmp-{}", std::process::id()));
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(&json)?;
        file.sync_all()
    });
    if let Err(err) = written.and_then(|()| fs::rename(&temporary, folder.join(name))) {
        let _ = fs::remove_file(&temporary);
        return Err(io_error(err));
    }
    Ok(())
}

/// Bytes as lower case hex in JSON.
mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            text.push(char::from(DIGITS[usize::from(byte >> 4)]));
            text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
        }
        serializer.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text.len() % 2 != 0 {
            return Err(de::Error::custom("hex of odd length"));
        }
        (0..text.len())
            .step_by(2)
            .map(|i| {
                text.get(i..i + 2)
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    .ok_or_else(|| de::Error::custom("no hex"))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A data folder of its own in the temp folder, removed again when dropped.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "amiscara-annotate-shelf-{}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn library_target(library: &str, path: &str) -> RecentTarget {
        RecentTarget::Library {
            library: library.into(),
            path: path.into(),
        }
    }

    fn opened(target: RecentTarget, opened_ms: u64) -> Recent {
        Recent {
            target,
            size: 10,
            modified_ms: 5,
            opened_ms,
        }
    }

    #[test]
    fn a_missing_folder_is_an_empty_shelf_and_writes_nothing() {
        let folder = Folder::new("empty");
        let shelf = Shelf::open(&folder.0).expect("open");
        assert!(shelf.libraries().expect("libraries").is_empty());
        assert!(shelf.favorites().expect("favorites").is_empty());
        assert!(shelf.recent().expect("recent").is_empty());
        assert!(!folder.0.exists());
    }

    #[test]
    fn libraries_favorites_and_recent_survive_reopening() {
        let folder = Folder::new("reopen");
        let shelf = Shelf::open(&folder.0).expect("open");
        shelf
            .add_library(
                "id-1",
                "Studium",
                "/Users/a/Studium",
                vec![0, 1, 0xab, 0xff],
            )
            .expect("add");
        shelf
            .set_favorite("id-1", "Statistik/Skript.pdf", true)
            .expect("favorite");
        shelf
            .note_opened(opened(library_target("id-1", "Statistik/Skript.pdf"), 100))
            .expect("opened");
        shelf
            .note_opened(opened(
                RecentTarget::Single {
                    name: "Brief.pdf".into(),
                    bookmark: vec![9, 8],
                },
                200,
            ))
            .expect("opened");
        drop(shelf);

        let again = Shelf::open(&folder.0).expect("reopen");
        let libraries = again.libraries().expect("libraries");
        assert_eq!(libraries.len(), 1);
        assert_eq!(libraries[0].name, "Studium");
        assert_eq!(libraries[0].bookmark, [0, 1, 0xab, 0xff]);
        assert_eq!(
            again.favorites().expect("favorites"),
            [Favorite {
                library: "id-1".into(),
                path: "Statistik/Skript.pdf".into()
            }]
        );
        let recent = again.recent().expect("recent");
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].opened_ms, 200);
        assert_eq!(
            again.last_opened("id-1").expect("last opened"),
            HashMap::from([("Statistik/Skript.pdf".to_owned(), 100)])
        );
        // Only the two files, no temporary file left behind.
        assert_eq!(folder.names(), [LIBRARIES_FILE, SHELF_FILE]);
        let text = fs::read_to_string(folder.file(LIBRARIES_FILE)).expect("read");
        assert!(text.contains("\"bookmark\": \"0001abff\""), "{text}");
        assert!(text.contains("\"v\": 1"), "{text}");
    }

    #[test]
    fn the_same_folder_and_nested_folders_are_refused() {
        let folder = Folder::new("nested");
        let shelf = Shelf::open(&folder.0).expect("open");
        shelf
            .add_library("a", "Studium", "/Users/a/Studium", vec![1])
            .expect("add");
        assert_eq!(
            shelf.add_library("b", "Noch mal", "/Users/a/Studium/", vec![2]),
            Err(ShelfError::AlreadyKnown)
        );
        assert_eq!(
            shelf.add_library("a", "Andere", "/Users/a/Andere", vec![2]),
            Err(ShelfError::AlreadyKnown)
        );
        assert_eq!(
            shelf.add_library("b", "Innen", "/Users/a/Studium/Statistik", vec![2]),
            Err(ShelfError::Nested {
                name: "Studium".into()
            })
        );
        assert_eq!(
            shelf.add_library("b", "Außen", "/Users/a", vec![2]),
            Err(ShelfError::Nested {
                name: "Studium".into()
            })
        );
        // Compared by whole parts: a sibling with the same beginning is fine.
        shelf
            .add_library("b", "Studium alt", "/Users/a/Studium alt", vec![2])
            .expect("sibling");
        assert_eq!(shelf.libraries().expect("libraries").len(), 2);
    }

    #[test]
    fn update_stores_a_new_place_and_checks_it() {
        let folder = Folder::new("update");
        let shelf = Shelf::open(&folder.0).expect("open");
        shelf.add_library("a", "A", "/x/a", vec![1]).expect("add");
        shelf.add_library("b", "B", "/x/b", vec![2]).expect("add");
        shelf.update_library("a", "/y/a", vec![3]).expect("update");
        // Its own old place does not count against it.
        shelf
            .update_library("a", "/y/a", vec![4])
            .expect("same place");
        assert_eq!(
            shelf.update_library("a", "/x/b/innen", vec![5]),
            Err(ShelfError::Nested { name: "B".into() })
        );
        assert_eq!(
            shelf.update_library("c", "/z", vec![5]),
            Err(ShelfError::UnknownLibrary)
        );
        let again = Shelf::open(&folder.0).expect("reopen");
        let a = &again.libraries().expect("libraries")[0];
        assert_eq!(
            (a.path.as_str(), a.bookmark.as_slice()),
            ("/y/a", &[4u8][..])
        );
    }

    #[test]
    fn remove_takes_favorites_and_recent_with_it() {
        let folder = Folder::new("remove");
        let shelf = Shelf::open(&folder.0).expect("open");
        shelf.add_library("a", "A", "/x/a", vec![1]).expect("add");
        shelf.add_library("b", "B", "/x/b", vec![2]).expect("add");
        shelf.set_favorite("a", "eins.pdf", true).expect("favorite");
        shelf.set_favorite("b", "zwei.pdf", true).expect("favorite");
        shelf
            .note_opened(opened(library_target("a", "eins.pdf"), 1))
            .expect("opened");
        shelf
            .note_opened(opened(library_target("b", "zwei.pdf"), 2))
            .expect("opened");
        shelf.remove_library("a").expect("remove");
        assert_eq!(shelf.remove_library("a"), Err(ShelfError::UnknownLibrary));
        let again = Shelf::open(&folder.0).expect("reopen");
        assert_eq!(again.libraries().expect("libraries").len(), 1);
        assert_eq!(again.favorites().expect("favorites").len(), 1);
        assert_eq!(again.recent().expect("recent").len(), 1);
        assert!(again.last_opened("a").expect("last opened").is_empty());
    }

    #[test]
    fn favorites_toggle_and_need_a_known_library() {
        let folder = Folder::new("favorites");
        let shelf = Shelf::open(&folder.0).expect("open");
        shelf.add_library("a", "A", "/x/a", vec![1]).expect("add");
        shelf.set_favorite("a", "eins.pdf", true).expect("on");
        shelf.set_favorite("a", "eins.pdf", true).expect("twice on");
        assert_eq!(shelf.favorites().expect("favorites").len(), 1);
        shelf.set_favorite("a", "eins.pdf", false).expect("off");
        assert!(shelf.favorites().expect("favorites").is_empty());
        assert_eq!(
            shelf.set_favorite("z", "eins.pdf", true),
            Err(ShelfError::UnknownLibrary)
        );
    }

    #[test]
    fn recent_replaces_the_same_target_and_keeps_thirty() {
        let folder = Folder::new("recent");
        let shelf = Shelf::open(&folder.0).expect("open");
        shelf.add_library("a", "A", "/x/a", vec![1]).expect("add");
        for i in 0..40u64 {
            shelf
                .note_opened(opened(library_target("a", &format!("{i}.pdf")), i))
                .expect("opened");
        }
        shelf
            .note_opened(opened(library_target("a", "35.pdf"), 100))
            .expect("again");
        let recent = shelf.recent().expect("recent");
        assert_eq!(recent.len(), RECENT_LIMIT);
        assert_eq!(recent[0].target, library_target("a", "35.pdf"));
        assert_eq!(recent[1].target, library_target("a", "39.pdf"));
        let count = recent
            .iter()
            .filter(|r| r.target == library_target("a", "35.pdf"))
            .count();
        assert_eq!(count, 1);
        // The oldest fell out.
        assert_eq!(recent[29].target, library_target("a", "10.pdf"));

        // A single file counts as the same by its bookmark or by name, size and time.
        let single = |bookmark: Vec<u8>, size: u64| Recent {
            target: RecentTarget::Single {
                name: "Brief.pdf".into(),
                bookmark,
            },
            size,
            modified_ms: 5,
            opened_ms: 200 + size,
        };
        shelf.note_opened(single(vec![1], 10)).expect("single");
        shelf
            .note_opened(single(vec![2], 10))
            .expect("same file, new bookmark");
        shelf
            .note_opened(single(vec![2], 11))
            .expect("same bookmark");
        let singles = shelf
            .recent()
            .expect("recent")
            .into_iter()
            .filter(|r| matches!(r.target, RecentTarget::Single { .. }))
            .count();
        assert_eq!(singles, 1);
        assert_eq!(
            shelf.note_opened(opened(library_target("z", "a.pdf"), 1)),
            Err(ShelfError::UnknownLibrary)
        );
    }

    #[test]
    fn a_broken_file_is_set_aside() {
        let folder = Folder::new("broken");
        fs::create_dir_all(&folder.0).expect("folder");
        fs::write(folder.file(LIBRARIES_FILE), "{ kaputt").expect("write");
        fs::write(folder.file(SHELF_FILE), "{\"v\":1,\"favorites\":3}").expect("write");
        let shelf = Shelf::open(&folder.0).expect("open");
        assert!(shelf.libraries().expect("libraries").is_empty());
        let names = folder.names();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].starts_with("libraries.json.broken-"), "{names:?}");
        assert!(names[1].starts_with("shelf.json.broken-"), "{names:?}");
        // The next change writes fresh files beside the broken ones.
        shelf.add_library("a", "A", "/x/a", vec![1]).expect("add");
        assert!(folder.file(LIBRARIES_FILE).is_file());
    }

    #[test]
    fn a_newer_format_is_refused_and_nothing_is_written() {
        let folder = Folder::new("newer");
        fs::create_dir_all(&folder.0).expect("folder");
        fs::write(folder.file(SHELF_FILE), "{\"v\":2,\"anders\":true}").expect("write");
        fs::write(folder.file(LIBRARIES_FILE), "{ kaputt").expect("write");
        assert!(matches!(
            Shelf::open(&folder.0),
            Err(ShelfError::NewerFormat)
        ));
        // Not even the broken file was renamed.
        assert_eq!(folder.names(), [LIBRARIES_FILE, SHELF_FILE]);
    }

    #[test]
    fn a_failed_write_keeps_the_old_state() {
        let folder = Folder::new("failed");
        let shelf = Shelf::open(&folder.0).expect("open");
        shelf.add_library("a", "A", "/x/a", vec![1]).expect("add");
        // A folder where the file should be makes the rename fail.
        fs::remove_file(folder.file(SHELF_FILE)).ok();
        fs::create_dir_all(folder.file(SHELF_FILE)).expect("block");
        fs::write(folder.file(SHELF_FILE).join("x"), "").expect("fill");
        let result = shelf.set_favorite("a", "eins.pdf", true);
        assert!(matches!(result, Err(ShelfError::Io(_))), "{result:?}");
        assert!(shelf.favorites().expect("favorites").is_empty());
        // No temporary file is left behind.
        assert!(
            folder.names().iter().all(|name| !name.contains(".tmp-")),
            "{:?}",
            folder.names()
        );
    }

    #[test]
    fn hex_round_trips_and_rejects_garbage() {
        let record = LibraryRecord {
            id: "a".into(),
            name: "A".into(),
            path: "/a".into(),
            bookmark: (0..=255).collect(),
        };
        let json = serde_json::to_string(&record).expect("json");
        let back: LibraryRecord = serde_json::from_str(&json).expect("back");
        assert_eq!(back, record);
        assert!(
            serde_json::from_str::<LibraryRecord>(
                r#"{"id":"a","name":"A","path":"/a","bookmark":"0g"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<LibraryRecord>(
                r#"{"id":"a","name":"A","path":"/a","bookmark":"abc"}"#
            )
            .is_err()
        );
    }
}
