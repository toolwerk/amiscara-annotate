//! The live exports of this device (#43): `exports.json` in the data folder of the app (data
//! concept, section 10) with the target of each library, its template and what was last
//! written per document.
//!
//! `{"v":1,"exports":[{"library","bookmark","path","template","enabled","documents":{"<doc>":
//! {"file","fingerprint","front_matter"}}}]}`. The bookmark of the target folder is hex (on
//! the Mac security-scoped), `path` the path when it was chosen. Written at once and
//! atomically (temporary file, then rename); a file that cannot be read becomes
//! `exports.json.broken-<ms>` and counts as empty, one of a newer version stays untouched
//! and fails with [`LiveExportsError::Newer`].

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// File of the live exports in the data folder of the app.
pub const EXPORTS_FILE: &str = "exports.json";

/// Format version this build writes and reads.
const FORMAT: u64 = 1;

/// What was last written for one document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRecord {
    /// Name of the export file in the target; empty if the document had nothing to export.
    pub file: String,
    /// Fingerprint of what the export was made from; the same one means nothing to do.
    pub fingerprint: String,
    /// Hash of the front matter the app wrote last ([`crate::live::front_matter_hash`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_matter: Option<String>,
}

/// The live export of one library on this device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTarget {
    /// Id of the library in the shelf of the app.
    pub library: String,
    /// Bookmark of the target folder.
    #[serde(with = "hex")]
    pub bookmark: Vec<u8>,
    /// Path of the target folder when it was chosen or last resolved.
    pub path: String,
    /// Name of the template; [`crate::STANDARD_NAME`] for the built-in one.
    pub template: String,
    /// Whether the export runs.
    pub enabled: bool,
    /// What was last written, by document id (UUID).
    #[serde(default)]
    pub documents: BTreeMap<String, ExportRecord>,
}

impl LiveTarget {
    /// Files in the target this device serves: documents with a written file.
    #[must_use]
    pub fn files(&self) -> usize {
        self.documents
            .values()
            .filter(|r| !r.file.is_empty())
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ExportsFile {
    v: u64,
    exports: Vec<LiveTarget>,
}

impl Default for ExportsFile {
    fn default() -> Self {
        Self {
            v: FORMAT,
            exports: Vec::new(),
        }
    }
}

/// Error of the live exports. Carries only owned data, so it can cross the FFI boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveExportsError {
    /// `exports.json` is of a newer version of the app; nothing is read or written.
    Newer,
    /// No live export for this library.
    UnknownLibrary,
    /// Reading or writing failed.
    Io(String),
}

impl fmt::Display for LiveExportsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Newer => f.write_str("exports.json was written by a newer version of the app"),
            Self::UnknownLibrary => f.write_str("no live export for this library"),
            Self::Io(detail) => write!(f, "exports.json: {detail}"),
        }
    }
}

impl std::error::Error for LiveExportsError {}

/// The live exports of this device, kept in `exports.json`.
#[derive(Debug)]
pub struct LiveExports {
    folder: PathBuf,
    state: Mutex<ExportsFile>,
}

impl LiveExports {
    /// Reads `exports.json` from `data_folder`; a missing file holds no export.
    ///
    /// # Errors
    ///
    /// [`LiveExportsError::Newer`] for a file of a newer version, [`LiveExportsError::Io`] if
    /// it cannot be read or a broken file cannot be set aside.
    pub fn open(data_folder: &Path) -> Result<Self, LiveExportsError> {
        let path = data_folder.join(EXPORTS_FILE);
        let state = match fs::read(&path) {
            Ok(bytes) => match parse(&bytes)? {
                Some(file) => file,
                None => {
                    let millis = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |since| since.as_millis());
                    let mut aside = path.as_os_str().to_owned();
                    aside.push(format!(".broken-{millis}"));
                    fs::rename(&path, &aside).map_err(|err| io_error(&err))?;
                    ExportsFile::default()
                }
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => ExportsFile::default(),
            Err(err) => return Err(io_error(&err)),
        };
        Ok(Self {
            folder: data_folder.to_owned(),
            state: Mutex::new(state),
        })
    }

    fn lock(&self) -> MutexGuard<'_, ExportsFile> {
        // A change is applied to a copy first, so a panic leaves no half state behind.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The live export of `library`; `None` without one.
    #[must_use]
    pub fn target(&self, library: &str) -> Option<LiveTarget> {
        self.lock()
            .exports
            .iter()
            .find(|target| target.library == library)
            .cloned()
    }

    /// Sets target folder, template and whether the export runs for `library`. A target at
    /// another path starts without records, so every file is written there anew.
    ///
    /// # Errors
    ///
    /// [`LiveExportsError::Io`] if writing fails; the state stays as it was.
    pub fn set_target(
        &self,
        library: &str,
        bookmark: Vec<u8>,
        path: &str,
        template: &str,
        enabled: bool,
    ) -> Result<(), LiveExportsError> {
        self.change(|file| {
            if let Some(target) = file.exports.iter_mut().find(|t| t.library == library) {
                if target.path != path {
                    target.documents.clear();
                }
                target.bookmark = bookmark;
                path.clone_into(&mut target.path);
                template.clone_into(&mut target.template);
                target.enabled = enabled;
            } else {
                file.exports.push(LiveTarget {
                    library: library.to_owned(),
                    bookmark,
                    path: path.to_owned(),
                    template: template.to_owned(),
                    enabled,
                    documents: BTreeMap::new(),
                });
            }
            Ok(())
        })
    }

    /// Forgets the live export of `library`; the files in its target stay.
    ///
    /// # Errors
    ///
    /// [`LiveExportsError::Io`] if writing fails.
    pub fn remove(&self, library: &str) -> Result<(), LiveExportsError> {
        self.change(|file| {
            file.exports.retain(|target| target.library != library);
            Ok(())
        })
    }

    /// What was last written for the document `doc` (UUID) of `library`.
    #[must_use]
    pub fn record(&self, library: &str, doc: &str) -> Option<ExportRecord> {
        self.lock()
            .exports
            .iter()
            .find(|target| target.library == library)
            .and_then(|target| target.documents.get(doc).cloned())
    }

    /// Stores what was written for the document `doc` (UUID) of `library`.
    ///
    /// # Errors
    ///
    /// [`LiveExportsError::UnknownLibrary`] without a live export of `library`,
    /// [`LiveExportsError::Io`] if writing fails.
    pub fn set_record(
        &self,
        library: &str,
        doc: &str,
        record: ExportRecord,
    ) -> Result<(), LiveExportsError> {
        self.change(|file| {
            let target = file
                .exports
                .iter_mut()
                .find(|target| target.library == library)
                .ok_or(LiveExportsError::UnknownLibrary)?;
            target.documents.insert(doc.to_owned(), record);
            Ok(())
        })
    }

    /// Applies `change` to a copy, writes it and keeps it only if writing succeeded; an
    /// unchanged state is not written.
    fn change(
        &self,
        change: impl FnOnce(&mut ExportsFile) -> Result<(), LiveExportsError>,
    ) -> Result<(), LiveExportsError> {
        let mut state = self.lock();
        let mut next = state.clone();
        change(&mut next)?;
        if next != *state {
            write_atomically(&self.folder, &next)?;
            *state = next;
        }
        Ok(())
    }
}

fn io_error(err: &io::Error) -> LiveExportsError {
    LiveExportsError::Io(err.to_string())
}

/// The file as read; `None` if it is no readable JSON of this format.
fn parse(bytes: &[u8]) -> Result<Option<ExportsFile>, LiveExportsError> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Ok(None);
    };
    match value.get("v").and_then(serde_json::Value::as_u64) {
        Some(version) if version > FORMAT => Err(LiveExportsError::Newer),
        Some(FORMAT) => Ok(serde_json::from_value(value).ok()),
        _ => Ok(None),
    }
}

fn write_atomically(folder: &Path, file: &ExportsFile) -> Result<(), LiveExportsError> {
    let mut json =
        serde_json::to_vec_pretty(file).map_err(|err| LiveExportsError::Io(err.to_string()))?;
    json.push(b'\n');
    fs::create_dir_all(folder).map_err(|err| io_error(&err))?;
    let temporary = folder.join(format!("{EXPORTS_FILE}.tmp-{}", std::process::id()));
    let written = fs::File::create(&temporary).and_then(|mut out| {
        out.write_all(&json)?;
        out.sync_all()
    });
    if let Err(err) = written.and_then(|()| fs::rename(&temporary, folder.join(EXPORTS_FILE))) {
        let _ = fs::remove_file(&temporary);
        return Err(io_error(&err));
    }
    Ok(())
}

/// Bytes as lower case hex in JSON.
mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        let text: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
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

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "amiscara-annotate-exports-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn record(file: &str) -> ExportRecord {
        ExportRecord {
            file: file.into(),
            fingerprint: "f1".into(),
            front_matter: Some("h1".into()),
        }
    }

    #[test]
    fn targets_and_records_survive_a_restart() {
        let dir = TempDir::new("roundtrip");
        let exports = LiveExports::open(&dir.0).expect("open");
        assert_eq!(exports.target("lib"), None);
        exports
            .set_target(
                "lib",
                vec![0xab, 0x01],
                "/Vault/Literatur",
                "Standard",
                true,
            )
            .expect("target");
        exports
            .set_record("lib", "doc", record("A.md"))
            .expect("record");
        assert_eq!(
            exports.set_record("other", "doc", record("A.md")),
            Err(LiveExportsError::UnknownLibrary)
        );

        let again = LiveExports::open(&dir.0).expect("reopen");
        let target = again.target("lib").expect("target");
        assert_eq!(target.bookmark, vec![0xab, 0x01]);
        assert_eq!(target.template, "Standard");
        assert!(target.enabled);
        assert_eq!(again.record("lib", "doc"), Some(record("A.md")));
        let json = fs::read_to_string(dir.0.join(EXPORTS_FILE)).expect("file");
        assert!(json.contains("\"bookmark\": \"ab01\""));

        // Same path: records stay; another path: they go.
        again
            .set_target("lib", vec![1], "/Vault/Literatur", "Eigene", false)
            .expect("same path");
        assert_eq!(again.record("lib", "doc"), Some(record("A.md")));
        again
            .set_target("lib", vec![1], "/Vault/Neu", "Eigene", true)
            .expect("new path");
        assert_eq!(again.record("lib", "doc"), None);
        again.remove("lib").expect("remove");
        assert_eq!(again.target("lib"), None);
    }

    #[test]
    fn a_broken_file_is_set_aside() {
        let dir = TempDir::new("broken");
        fs::write(dir.0.join(EXPORTS_FILE), b"{kaputt").expect("write");
        let exports = LiveExports::open(&dir.0).expect("open");
        assert_eq!(exports.target("lib"), None);
        let aside = fs::read_dir(&dir.0)
            .expect("list")
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("exports.json.broken-")
            });
        assert!(aside);
        assert!(!dir.0.join(EXPORTS_FILE).exists());
    }

    #[test]
    fn a_newer_file_stays_untouched() {
        let dir = TempDir::new("newer");
        let text = b"{\"v\":2,\"exports\":[]}";
        fs::write(dir.0.join(EXPORTS_FILE), text).expect("write");
        assert_eq!(
            LiveExports::open(&dir.0).map(|_| ()),
            Err(LiveExportsError::Newer)
        );
        assert_eq!(fs::read(dir.0.join(EXPORTS_FILE)).expect("read"), text);
    }
}
