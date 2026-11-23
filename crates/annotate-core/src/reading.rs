//! Reading position of every document on this device: page, place in the page, view and
//! zoom, kept in [`READING_FILE`] in the data folder of the app (`docs/datenkonzept.md`,
//! section 10).
//!
//! Documents are known by a key the shell chooses, for now the path of the file. The
//! positions stay on this device; syncing them across devices follows later.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Name of the file in the data folder of the app.
pub const READING_FILE: &str = "reading.json";
/// Format version this core reads and writes.
pub const READING_VERSION: u32 = 1;
/// Most documents kept; beyond that the one read longest ago is dropped.
pub const MAX_READING_ENTRIES: usize = 2000;

/// How the pages stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingView {
    /// All pages below each other, scrolled.
    Continuous,
    /// All pages side by side, scrolled sideways.
    ContinuousHorizontal,
    /// One page at a time, flipped.
    SinglePage,
    /// Two pages side by side, flipped.
    TwoPages,
}

/// Zoom of the view.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingZoom {
    /// The widest row fills the width.
    FitWidth,
    /// The current row fits the window.
    FitPage,
    /// Fixed screen points per PDF point, 1 is 100 %.
    Free(f32),
}

/// Where a document was left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ReadingPosition {
    /// Page at the leading edge of the view (top, side by side left), index from 0.
    pub page: u32,
    /// Leading edge of the view inside `page`, 0 to 1: the top edge in heights of the
    /// page, side by side the left edge in widths of the page.
    pub offset: f32,
    pub view: ReadingView,
    /// Two pages: the first page stands alone.
    pub cover_alone: bool,
    pub zoom: ReadingZoom,
}

impl ReadingPosition {
    /// The position with values that survive JSON and make sense to a shell: `offset`
    /// not finite becomes 0, otherwise it is kept within 0 to 1; a free zoom not finite or
    /// not above 0 becomes 1. `serde_json` would write NaN as `null` and then fail to read
    /// the whole file.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let offset = if self.offset.is_finite() {
            self.offset.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let zoom = match self.zoom {
            ReadingZoom::Free(zoom) if !zoom.is_finite() || zoom <= 0.0 => ReadingZoom::Free(1.0),
            zoom => zoom,
        };
        Self {
            offset,
            zoom,
            ..self
        }
    }
}

/// Error of [`ReadingStore::set_position`]. The store keeps the new value either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadingError {
    /// The file could not be written.
    Io(String),
    /// The file has a newer format than this core; it stays untouched.
    NewerFormat,
}

impl fmt::Display for ReadingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(detail) => write!(f, "reading positions not saved: {detail}"),
            Self::NewerFormat => f.write_str(
                "reading positions not saved: the file has a newer format than this version",
            ),
        }
    }
}

impl std::error::Error for ReadingError {}

/// One document in the file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    position: ReadingPosition,
    /// When the position was set, Unix milliseconds.
    updated: u64,
}

/// The whole file.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ReadingFile {
    version: u32,
    documents: BTreeMap<String, Entry>,
}

/// Only the version, read first so that a newer format is recognised whatever it holds.
#[derive(Deserialize)]
struct Header {
    version: u32,
}

#[derive(Debug)]
struct State {
    documents: BTreeMap<String, Entry>,
    /// Why nothing is written: the file has a newer format or could not be read.
    blocked: Option<ReadingError>,
}

/// The reading positions of this device, read once and written after every change.
#[derive(Debug)]
pub struct ReadingStore {
    dir: PathBuf,
    state: Mutex<State>,
}

impl ReadingStore {
    /// Reads [`READING_FILE`] in `dir`. Never fails: a missing or broken file gives an empty
    /// store that the next save overwrites; a newer format or a file that exists but cannot
    /// be read gives an empty store that never writes, so the file is not lost.
    pub fn open(dir: &Path) -> Self {
        let (documents, blocked) = match fs::read(dir.join(READING_FILE)) {
            Ok(bytes) => Self::parse(&bytes),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (BTreeMap::new(), None),
            Err(err) => (
                BTreeMap::new(),
                Some(ReadingError::Io(format!(
                    "{READING_FILE} not readable: {err}"
                ))),
            ),
        };
        Self {
            dir: dir.to_path_buf(),
            state: Mutex::new(State { documents, blocked }),
        }
    }

    fn parse(bytes: &[u8]) -> (BTreeMap<String, Entry>, Option<ReadingError>) {
        match serde_json::from_slice::<Header>(bytes) {
            Ok(header) if header.version > READING_VERSION => {
                return (BTreeMap::new(), Some(ReadingError::NewerFormat));
            }
            Ok(_) => {}
            Err(_) => return (BTreeMap::new(), None),
        }
        match serde_json::from_slice::<ReadingFile>(bytes) {
            Ok(file) if file.version == READING_VERSION => (
                file.documents
                    .into_iter()
                    .map(|(key, entry)| {
                        let position = entry.position.sanitized();
                        (key, Entry { position, ..entry })
                    })
                    .collect(),
                None,
            ),
            _ => (BTreeMap::new(), None),
        }
    }

    /// Position of the document `key`, if one is known.
    pub fn position(&self, key: &str) -> Option<ReadingPosition> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.documents.get(key).map(|entry| entry.position)
    }

    /// Sets the position of the document `key` (sanitized, see
    /// [`ReadingPosition::sanitized`]) and writes the file.
    ///
    /// Beyond [`MAX_READING_ENTRIES`] the document set longest ago is dropped. The file is
    /// written to a temporary file first and renamed, so a crash leaves the old one.
    pub fn set_position(&self, key: &str, position: ReadingPosition) -> Result<(), ReadingError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = Entry {
            position: position.sanitized(),
            updated: now_millis(),
        };
        state.documents.insert(key.to_owned(), entry);
        while state.documents.len() > MAX_READING_ENTRIES {
            let oldest = state
                .documents
                .iter()
                .filter(|(other, _)| other.as_str() != key)
                .min_by_key(|(_, entry)| entry.updated)
                .map(|(other, _)| other.clone());
            match oldest {
                Some(oldest) => state.documents.remove(&oldest),
                None => break,
            };
        }
        if let Some(blocked) = &state.blocked {
            return Err(blocked.clone());
        }
        self.write(&state.documents)
    }

    fn write(&self, documents: &BTreeMap<String, Entry>) -> Result<(), ReadingError> {
        let io = |err: std::io::Error| ReadingError::Io(err.to_string());
        let file = ReadingFile {
            version: READING_VERSION,
            documents: documents.clone(),
        };
        let bytes = serde_json::to_vec(&file).map_err(|err| ReadingError::Io(err.to_string()))?;
        fs::create_dir_all(&self.dir).map_err(io)?;
        let temp = self.dir.join(format!("{READING_FILE}.tmp"));
        fs::write(&temp, bytes).map_err(io)?;
        fs::rename(&temp, self.dir.join(READING_FILE)).map_err(io)
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Empty folder of one test in the temp folder, removed again on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "amiscara-annotate-reading-{name}-{}",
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

    fn position(page: u32, offset: f32) -> ReadingPosition {
        ReadingPosition {
            page,
            offset,
            view: ReadingView::TwoPages,
            cover_alone: false,
            zoom: ReadingZoom::Free(1.5),
        }
    }

    #[test]
    fn saved_position_comes_back_in_a_new_store() -> Result<(), ReadingError> {
        let dir = TempDir::new("roundtrip");
        // The folder does not exist yet: the first save creates it.
        let store = ReadingStore::open(&dir.0);
        assert_eq!(store.position("/a.pdf"), None);
        store.set_position("/a.pdf", position(39, 0.5))?;
        store.set_position(
            "/b.pdf",
            ReadingPosition {
                zoom: ReadingZoom::FitWidth,
                view: ReadingView::Continuous,
                ..position(2, 0.25)
            },
        )?;

        let again = ReadingStore::open(&dir.0);
        assert_eq!(again.position("/a.pdf"), Some(position(39, 0.5)));
        assert_eq!(
            again.position("/b.pdf").map(|p| (p.view, p.zoom, p.page)),
            Some((ReadingView::Continuous, ReadingZoom::FitWidth, 2))
        );
        assert_eq!(again.position("/c.pdf"), None);
        Ok(())
    }

    #[test]
    fn missing_or_broken_file_gives_an_empty_store_that_saves() -> Result<(), ReadingError> {
        let dir = TempDir::new("broken");
        fs::create_dir_all(&dir.0).map_err(|err| ReadingError::Io(err.to_string()))?;
        let file = dir.0.join(READING_FILE);
        for broken in [
            "{nicht json",
            r#"{"version":1,"documents":{"/a.pdf":{"page":"x"}}}"#,
        ] {
            fs::write(&file, broken).map_err(|err| ReadingError::Io(err.to_string()))?;
            let store = ReadingStore::open(&dir.0);
            assert_eq!(store.position("/a.pdf"), None);
            store.set_position("/b.pdf", position(1, 0.0))?;
            assert_eq!(
                ReadingStore::open(&dir.0).position("/b.pdf"),
                Some(position(1, 0.0))
            );
        }
        Ok(())
    }

    #[test]
    fn newer_format_stays_untouched() -> Result<(), ReadingError> {
        let dir = TempDir::new("newer");
        fs::create_dir_all(&dir.0).map_err(|err| ReadingError::Io(err.to_string()))?;
        let file = dir.0.join(READING_FILE);
        let newer = r#"{"version":2,"documents":{"/a.pdf":{"anders":true}}}"#;
        fs::write(&file, newer).map_err(|err| ReadingError::Io(err.to_string()))?;

        let store = ReadingStore::open(&dir.0);
        assert_eq!(store.position("/a.pdf"), None);
        assert_eq!(
            store.set_position("/a.pdf", position(3, 0.1)),
            Err(ReadingError::NewerFormat)
        );
        // The store keeps the value for this run, the file stays as it was.
        assert_eq!(store.position("/a.pdf"), Some(position(3, 0.1)));
        let after = fs::read_to_string(&file).map_err(|err| ReadingError::Io(err.to_string()))?;
        assert_eq!(after, newer);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_stays_untouched() -> Result<(), ReadingError> {
        use std::os::unix::fs::PermissionsExt;
        let io = |err: std::io::Error| ReadingError::Io(err.to_string());
        let dir = TempDir::new("unreadable");
        fs::create_dir_all(&dir.0).map_err(io)?;
        let file = dir.0.join(READING_FILE);
        let saved = r#"{"version":1,"documents":{}}"#;
        fs::write(&file, saved).map_err(io)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).map_err(io)?;
        // As root the file stays readable; then there is nothing to test.
        if fs::read(&file).is_ok() {
            return Ok(());
        }

        let store = ReadingStore::open(&dir.0);
        assert!(matches!(
            store.set_position("/a.pdf", position(3, 0.1)),
            Err(ReadingError::Io(_))
        ));
        assert_eq!(store.position("/a.pdf"), Some(position(3, 0.1)));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).map_err(io)?;
        assert_eq!(fs::read_to_string(&file).map_err(io)?, saved);
        Ok(())
    }

    #[test]
    fn beyond_the_limit_the_oldest_falls_out() -> Result<(), ReadingError> {
        let dir = TempDir::new("limit");
        let store = ReadingStore::open(&dir.0);
        {
            let mut state = store.state.lock().unwrap_or_else(PoisonError::into_inner);
            for index in 0..MAX_READING_ENTRIES {
                let updated = 1000 + index as u64;
                state.documents.insert(
                    format!("/{index:04}.pdf"),
                    Entry {
                        position: position(0, 0.0),
                        updated,
                    },
                );
            }
            // The oldest is not the first by key.
            if let Some(entry) = state.documents.get_mut("/1234.pdf") {
                entry.updated = 1;
            }
        }
        store.set_position("/neu.pdf", position(5, 0.0))?;

        let again = ReadingStore::open(&dir.0);
        assert_eq!(again.position("/neu.pdf"), Some(position(5, 0.0)));
        assert_eq!(again.position("/1234.pdf"), None);
        assert!(again.position("/0000.pdf").is_some());
        let count = again
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .documents
            .len();
        assert_eq!(count, MAX_READING_ENTRIES);

        // Setting a known document again drops nothing.
        again.set_position("/0000.pdf", position(1, 0.0))?;
        assert!(again.position("/0001.pdf").is_some());
        Ok(())
    }

    #[test]
    fn offset_and_free_zoom_are_kept_in_range() -> Result<(), ReadingError> {
        let dir = TempDir::new("range");
        let store = ReadingStore::open(&dir.0);
        let cases = [
            (f32::NAN, 0.0),
            (f32::INFINITY, 0.0),
            (-0.5, 0.0),
            (1.5, 1.0),
            (0.75, 0.75),
        ];
        for (offset, expected) in cases {
            store.set_position("/a.pdf", position(0, offset))?;
            let saved = ReadingStore::open(&dir.0).position("/a.pdf");
            assert_eq!(saved.map(|p| p.offset), Some(expected), "offset {offset}");
        }
        for (zoom, expected) in [
            (f32::NAN, 1.0),
            (f32::NEG_INFINITY, 1.0),
            (0.0, 1.0),
            (-2.0, 1.0),
            (2.5, 2.5),
        ] {
            store.set_position(
                "/a.pdf",
                ReadingPosition {
                    zoom: ReadingZoom::Free(zoom),
                    ..position(0, 0.0)
                },
            )?;
            let saved = ReadingStore::open(&dir.0).position("/a.pdf");
            assert_eq!(
                saved.map(|p| p.zoom),
                Some(ReadingZoom::Free(expected)),
                "zoom {zoom}"
            );
        }
        Ok(())
    }

    #[test]
    fn saving_leaves_no_temporary_file() -> Result<(), ReadingError> {
        let dir = TempDir::new("temp");
        let store = ReadingStore::open(&dir.0);
        store.set_position("/a.pdf", position(0, 0.0))?;
        store.set_position("/a.pdf", position(1, 0.0))?;
        let names: Vec<String> = fs::read_dir(&dir.0)
            .map_err(|err| ReadingError::Io(err.to_string()))?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![READING_FILE.to_owned()]);
        Ok(())
    }

    #[test]
    fn file_has_the_documented_shape() -> Result<(), ReadingError> {
        let dir = TempDir::new("shape");
        let store = ReadingStore::open(&dir.0);
        store.set_position("/a.pdf", position(4, 0.5))?;
        let text = fs::read_to_string(dir.0.join(READING_FILE))
            .map_err(|err| ReadingError::Io(err.to_string()))?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|err| ReadingError::Io(err.to_string()))?;
        assert_eq!(value["version"], 1);
        let entry = &value["documents"]["/a.pdf"];
        assert_eq!(entry["page"], 4);
        assert_eq!(entry["offset"], 0.5);
        assert_eq!(entry["view"], "two_pages");
        assert_eq!(entry["cover_alone"], false);
        assert_eq!(entry["zoom"]["free"], 1.5);
        assert!(entry["updated"].as_u64().is_some_and(|ms| ms > 0));
        Ok(())
    }

    #[test]
    fn side_by_side_view_comes_back() -> Result<(), ReadingError> {
        let dir = TempDir::new("horizontal");
        let store = ReadingStore::open(&dir.0);
        let saved = ReadingPosition {
            view: ReadingView::ContinuousHorizontal,
            zoom: ReadingZoom::FitPage,
            ..position(7, 0.4)
        };
        store.set_position("/a.pdf", saved)?;
        let text = fs::read_to_string(dir.0.join(READING_FILE))
            .map_err(|err| ReadingError::Io(err.to_string()))?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|err| ReadingError::Io(err.to_string()))?;
        assert_eq!(value["version"], READING_VERSION);
        assert_eq!(
            value["documents"]["/a.pdf"]["view"],
            "continuous_horizontal"
        );
        assert_eq!(ReadingStore::open(&dir.0).position("/a.pdf"), Some(saved));
        Ok(())
    }
}
