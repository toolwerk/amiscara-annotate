//! Helpers of the tests: a folder of their own, a library in memory that can fail on
//! purpose, a clock that is set by hand and a sync service for several devices ([`sync`]).

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::clock::WallClock;
use crate::files::{FileEntry, FileError, FileState, LibraryFiles};

pub(crate) mod sync;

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
    /// Number of `create_new` calls that created a file, failed ones included.
    pub(crate) creates: usize,
    /// Number of `list` calls: the store lists only the folder of the logs (#35).
    pub(crate) lists: usize,
    /// Number of `replace` calls, failed ones included.
    pub(crate) replaces: usize,
    /// The next replaces fail like this and change nothing, one entry per replace.
    pub(crate) replace_faults: VecDeque<FileError>,
    /// Time of the last change the listing reports per path, `0` for the others.
    pub(crate) modified: BTreeMap<String, u64>,
    /// Number of `remove` calls, failed ones included.
    pub(crate) removes: usize,
    /// Paths whose removal fails with this error and changes nothing.
    pub(crate) remove_errors: BTreeMap<String, FileError>,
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

impl FakeFiles {
    fn entries(fake: &FakeState, folder: &str) -> Vec<FileEntry> {
        fake.files
            .iter()
            .filter(|(path, _)| path.starts_with(folder))
            .map(|(path, (bytes, state))| FileEntry {
                path: path.clone(),
                size: if *state == FileState::Local {
                    bytes.len() as u64
                } else {
                    0
                },
                modified: fake.modified.get(path).copied().unwrap_or(0),
                state: *state,
            })
            .collect()
    }
}

impl LibraryFiles for FakeFiles {
    fn list(&self) -> Result<Vec<FileEntry>, FileError> {
        Ok(self.with(|fake| {
            fake.lists += 1;
            Self::entries(fake, "")
        }))
    }

    fn list_folder(&self, folder: &str) -> Result<Vec<FileEntry>, FileError> {
        Ok(self.with(|fake| Self::entries(fake, folder)))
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

    /// A file in any state counts as there. Otherwise it is created like a new file in
    /// `append`, faults included.
    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        self.with(|fake| {
            if fake.files.contains_key(path) {
                return Ok(false);
            }
            fake.creates += 1;
            let fault = fake.faults.pop_front();
            let keep = fault
                .as_ref()
                .map_or(data.len(), |f| f.keep.min(data.len()));
            fake.files
                .insert(path.to_owned(), (data[..keep].to_vec(), FileState::Local));
            match fault {
                Some(fault) => Err(fault.error),
                None => Ok(true),
            }
        })
    }

    /// Puts the content whole, also over an evicted file; a fault changes nothing.
    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.with(|fake| {
            fake.replaces += 1;
            if let Some(err) = fake.replace_faults.pop_front() {
                return Err(err);
            }
            fake.files
                .insert(path.to_owned(), (data.to_vec(), FileState::Local));
            Ok(())
        })
    }

    /// There if any file in any state lies below it; not counted in `lists`.
    fn folder_exists(&self, folder: &str) -> Result<bool, FileError> {
        Ok(self.with(|fake| fake.files.keys().any(|path| path.starts_with(folder))))
    }

    /// Removes the file in any state, an evicted one with its placeholder.
    fn remove(&self, path: &str) -> Result<bool, FileError> {
        self.with(|fake| {
            fake.removes += 1;
            if let Some(err) = fake.remove_errors.get(path) {
                return Err(err.clone());
            }
            fake.modified.remove(path);
            Ok(fake.files.remove(path).is_some())
        })
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        self.with(|fake| fake.downloads.push(path.to_owned()));
        Ok(())
    }
}

/// Lines and objects for the tests of the local state.
pub(crate) mod lines {
    use annotate_model::{
        Anchor, DeviceId, FORMAT_VERSION, Hlc, LogLine, ObjectId, ObjectType, Op,
    };
    use serde_json::{Map, Value, json};

    use crate::clock::month_of;
    use crate::files::LibraryFiles;
    use crate::log::{Change, log_path};

    pub(crate) const DOC: &str = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b";
    pub(crate) const OTHER_DOC: &str = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6c";
    pub(crate) const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    pub(crate) const SHA2: &str =
        "1f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    pub(crate) fn id(text: &str) -> ObjectId {
        text.parse().expect("id")
    }

    pub(crate) fn doc() -> ObjectId {
        id(DOC)
    }

    /// Annotation number `n`.
    pub(crate) fn annotation(n: u8) -> ObjectId {
        id(&format!(
            "urn:uuid:01937c1e-7a2b-7c3d-9e8f-0a1b2c3d4e{n:02x}"
        ))
    }

    pub(crate) fn device(n: u8) -> DeviceId {
        format!("01937b00-0000-7000-8000-0000000000{n:02x}")
            .parse()
            .expect("device")
    }

    pub(crate) fn object(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            other => panic!("no object: {other}"),
        }
    }

    pub(crate) fn body(text: &str) -> Value {
        json!([{ "type": "TextualBody", "format": "text/markdown", "purpose": "commenting", "value": text }])
    }

    /// A valid annotation of `doc` as `data` of a `put`.
    pub(crate) fn annotation_data(
        annotation: ObjectId,
        doc: ObjectId,
        nm: Option<&str>,
    ) -> Map<String, Value> {
        let mut data = json!({
            "@context": ["http://www.w3.org/ns/anno.jsonld", { "aa": "https://staude.net/ns/amiscara-annotate/v1#" }],
            "id": annotation.to_string(),
            "type": "Annotation",
            "motivation": "highlighting",
            "created": "2026-11-20T14:03:11Z",
            "creator": { "type": "Person", "aa:device": "urn:uuid:01937b00-0000-7000-8000-000000000001" },
            "target": { "source": doc.to_string(), "selector": [{ "type": "FragmentSelector", "value": "page=12" }] },
            "aa:style": { "kind": "highlight", "color": "#ffd400" },
        });
        if let Some(nm) = nm {
            data["aa:pdf"] = json!({ "nm": nm, "origin": "app" });
        }
        object(data)
    }

    /// Id and `data` of the anchor of `annotation` in the file version `sha`.
    pub(crate) fn anchor_data(annotation: ObjectId, sha: &str) -> (ObjectId, Map<String, Value>) {
        let data = object(json!({
            "annotation": annotation.to_string(),
            "sha256": sha,
            "page": 11,
            "quads": [[72.5, 640.25, 231.75, 640.25, 72.5, 628.5, 231.75, 628.5]],
            "chars": [1834, 1855],
            "engine": "chromium/8165",
            "source": "created",
        }));
        (Anchor::id_for(annotation, sha), data)
    }

    pub(crate) fn change(
        op: Op,
        t: ObjectType,
        id: ObjectId,
        data: Option<Map<String, Value>>,
    ) -> Change {
        let doc = matches!(t, ObjectType::Annotation | ObjectType::Anchor).then(doc);
        Change {
            op,
            t,
            id,
            doc,
            base: None,
            data,
        }
    }

    /// Writes logs of other devices into a library, as their stores would.
    pub(crate) struct Writer {
        pub(crate) device: DeviceId,
        pub(crate) seq: u64,
    }

    impl Writer {
        pub(crate) fn new(n: u8) -> Self {
            Self {
                device: device(n),
                seq: 0,
            }
        }

        pub(crate) fn line(&mut self, change: Change, millis: u64) -> LogLine {
            self.seq += 1;
            let line = LogLine {
                v: FORMAT_VERSION,
                seq: self.seq,
                op: change.op,
                t: change.t,
                id: change.id,
                doc: change.doc,
                hlc: Hlc {
                    millis,
                    counter: 0,
                    device: self.device,
                },
                base: change.base,
                data: change.data,
                extra: Map::new(),
            };
            line.validate().expect("valid line");
            line
        }

        /// Appends the line of `change` at `millis` to the log of its month.
        pub(crate) fn write(
            &mut self,
            files: &dyn LibraryFiles,
            change: Change,
            millis: u64,
        ) -> LogLine {
            let line = self.line(change, millis);
            let mut text = line.encode();
            text.push('\n');
            files
                .append(&log_path(self.device, &month_of(millis)), text.as_bytes())
                .expect("append");
            line
        }
    }
}
