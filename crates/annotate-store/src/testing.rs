//! Helpers of the tests: a folder of their own, a library in memory that can fail on
//! purpose, and a clock that is set by hand.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::clock::WallClock;
use crate::files::{FileEntry, FileError, FileState, LibraryFiles};

/// A folder of its own in the temp folder, removed again when dropped.
pub(crate) struct Folder(PathBuf);

impl Folder {
    pub(crate) fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "amiscara-annotate-store-{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Names in the folder, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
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

/// A clock that shows what the test sets.
pub(crate) struct ManualClock(AtomicU64);

impl ManualClock {
    pub(crate) fn new(ms: u64) -> Self {
        Self(AtomicU64::new(ms))
    }

    pub(crate) fn set(&self, ms: u64) {
        self.0.store(ms, Ordering::Relaxed);
    }
}

impl WallClock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// An append that fails: the first `keep` bytes land in the file, then `error` is returned.
/// With `keep` at or above the length everything lands and the call still fails, as when
/// `fsync` reports an error after the write.
pub(crate) struct Fault {
    pub(crate) keep: usize,
    pub(crate) error: FileError,
}

#[derive(Default)]
pub(crate) struct FakeState {
    pub(crate) files: BTreeMap<String, (Vec<u8>, FileState)>,
    /// The next appends fail like this, one entry per append.
    pub(crate) faults: VecDeque<Fault>,
    /// Paths whose read fails with this error.
    pub(crate) read_errors: BTreeMap<String, FileError>,
    pub(crate) downloads: Vec<String>,
    /// Number of `append` calls, failed ones included.
    pub(crate) appends: usize,
}

/// A library in memory.
#[derive(Default)]
pub(crate) struct FakeFiles {
    state: Mutex<FakeState>,
}

impl FakeFiles {
    pub(crate) fn with<T>(&self, change: impl FnOnce(&mut FakeState) -> T) -> T {
        change(&mut self.state.lock().expect("fake lock"))
    }

    pub(crate) fn put(&self, path: &str, content: &[u8]) {
        self.with(|fake| {
            fake.files
                .insert(path.to_owned(), (content.to_vec(), FileState::Local))
        });
    }

    /// Adds bytes to a file as another writer would, past the store.
    pub(crate) fn add(&self, path: &str, content: &[u8]) {
        self.with(|fake| {
            fake.files
                .entry(path.to_owned())
                .or_insert_with(|| (Vec::new(), FileState::Local))
                .0
                .extend_from_slice(content);
        });
    }

    pub(crate) fn set_state(&self, path: &str, state: FileState) {
        self.with(|fake| {
            if let Some(file) = fake.files.get_mut(path) {
                file.1 = state;
            }
        });
    }

    pub(crate) fn fail_next(&self, keep: usize, error: FileError) {
        self.with(|fake| fake.faults.push_back(Fault { keep, error }));
    }

    pub(crate) fn content(&self, path: &str) -> String {
        self.with(|fake| {
            let (bytes, _) = fake.files.get(path).expect("file exists");
            String::from_utf8_lossy(bytes).into_owned()
        })
    }

    pub(crate) fn exists(&self, path: &str) -> bool {
        self.with(|fake| fake.files.contains_key(path))
    }

    /// Paths below `prefix`, sorted.
    pub(crate) fn paths(&self, prefix: &str) -> Vec<String> {
        self.with(|fake| {
            fake.files
                .keys()
                .filter(|path| path.starts_with(prefix))
                .cloned()
                .collect()
        })
    }
}

impl LibraryFiles for FakeFiles {
    fn list(&self) -> Result<Vec<FileEntry>, FileError> {
        Ok(self.with(|fake| {
            fake.files
                .iter()
                .map(|(path, (bytes, state))| FileEntry {
                    path: path.clone(),
                    size: if *state == FileState::Local {
                        bytes.len() as u64
                    } else {
                        0
                    },
                    modified: 0,
                    state: *state,
                })
                .collect()
        }))
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        self.with(|fake| {
            if let Some(err) = fake.read_errors.get(path) {
                return Err(err.clone());
            }
            let (bytes, state) = fake.files.get(path).ok_or(FileError::NotFound)?;
            if *state != FileState::Local {
                return Err(FileError::NotDownloaded);
            }
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(bytes.len());
            Ok(bytes[start..].to_vec())
        })
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.with(|fake| {
            fake.appends += 1;
            let fault = fake.faults.pop_front();
            let keep = fault
                .as_ref()
                .map_or(data.len(), |f| f.keep.min(data.len()));
            if let Some((_, state)) = fake.files.get(path)
                && *state != FileState::Local
            {
                return Err(FileError::NotDownloaded);
            }
            fake.files
                .entry(path.to_owned())
                .or_insert_with(|| (Vec::new(), FileState::Local))
                .0
                .extend_from_slice(&data[..keep]);
            match fault {
                Some(fault) => Err(fault.error),
                None => Ok(()),
            }
        })
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        self.with(|fake| fake.downloads.push(path.to_owned()));
        Ok(())
    }
}
