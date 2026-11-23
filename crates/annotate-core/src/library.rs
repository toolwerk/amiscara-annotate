//! File access of a library and the state the core keeps about it.
//!
//! The core never touches the file system of a library itself. It asks the shell of the
//! platform through [`LibraryFiles`]: on Apple devices the Swift side implements the trait
//! as a UniFFI foreign trait with `NSFileCoordinator` and `NSFilePresenter`, on Windows,
//! Linux and Android the shell uses the file system directly (`docs/datenkonzept.md`,
//! section 6.4).
//!
//! [`Library`] is the first step towards the merge of M4: it lists the files of a library,
//! remembers how far every log file has been read and hands out the lines that came in
//! since. Which line means what is not its business yet.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

/// Companion folder of a library, relative to its root (`docs/datenkonzept.md`, section 3).
/// Everything the app writes beside the PDFs lies below it.
pub const DATA_FOLDER: &str = "Amiscara Annotate/";

/// Folder of the log files inside a library, every file below it is a log file.
pub const LOG_FOLDER: &str = "Amiscara Annotate/log/";

/// How many lines of a log file a snapshot carries.
const TAIL_LINES: usize = 20;

/// Whether a file of the library lies on the device.
///
/// A file in iCloud Drive is often evicted on the iPad: it shows up in the listing, but its
/// content has to be fetched first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// The content lies on the device and can be read.
    Local,
    /// Only the placeholder lies on the device, the content has to be fetched.
    NotDownloaded,
    /// The download has been asked for and has not arrived yet.
    Downloading,
}

/// One file of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// Size in bytes as the shell reports it, `0` while the file is not downloaded.
    pub size: u64,
    /// Time of the last change in milliseconds since 1970, `0` when the shell cannot tell.
    pub modified_ms: u64,
    pub state: FileState,
}

/// Error of a file access. Carries only owned data, so it can cross the FFI boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// No file lies at this path.
    NotFound,
    /// The file is known but its content is not on the device yet.
    NotDownloaded,
    /// Any other failure of the file system or of the shell.
    Io(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("file not found"),
            Self::NotDownloaded => f.write_str("file not downloaded"),
            Self::Io(detail) => write!(f, "file error: {detail}"),
        }
    }
}

impl std::error::Error for FileError {}

/// File access of one library, implemented by the shell of the platform.
///
/// Every path is relative to the root of the library, parts separated by `/`. The core calls
/// these methods while it holds its own lock, so an implementation must never call back into
/// [`Library`].
pub trait LibraryFiles: Send + Sync {
    /// All files of the library, folders walked recursively, folders themselves left out.
    fn list(&self) -> Result<Vec<FileEntry>, FileError>;

    /// Reads the file from `offset` to its end. An `offset` at or past the end yields no bytes.
    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError>;

    /// Appends `data` to the file, creating it and its folders if needed.
    ///
    /// The bytes are on the disk when the call returns (`docs/datenkonzept.md`, section 6.4).
    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError>;

    /// Asks the system to fetch the content of an evicted file. Returns as soon as the
    /// request is placed, not when the file has arrived.
    fn start_download(&self, path: &str) -> Result<(), FileError>;
}

/// Last lines of one log file and how far it has been read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTail {
    /// Path of the log file relative to the root of the library.
    pub path: String,
    /// The last lines that have been read, oldest first, at most 20.
    pub lines: Vec<String>,
    /// Offset of the first byte that has not been read yet.
    pub read_offset: u64,
}

/// What the library looks like right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibrarySnapshot {
    /// All files, sorted by path.
    pub files: Vec<FileEntry>,
    /// One entry per log file that has been read, sorted by path.
    pub logs: Vec<LogTail>,
}

/// What [`Library::append_line`] did.
///
/// The line is written whenever the call returns `Ok`. `snapshot` is `None` only when the
/// refresh after the write failed; `refresh_error` then carries its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppendResult {
    pub snapshot: Option<LibrarySnapshot>,
    pub refresh_error: Option<String>,
}

/// What the core remembers about one log file between two refreshes.
#[derive(Debug, Default)]
struct LogState {
    lines: VecDeque<String>,
    read_offset: u64,
}

#[derive(Debug, Default)]
struct State {
    logs: BTreeMap<String, LogState>,
    /// Paths whose download has been asked for and which are not local again yet.
    requested: BTreeSet<String>,
}

/// One library: its files through [`LibraryFiles`] and the read position of every log.
pub struct Library {
    files: Arc<dyn LibraryFiles>,
    state: Mutex<State>,
}

fn lock(state: &Mutex<State>) -> Result<MutexGuard<'_, State>, FileError> {
    state
        .lock()
        .map_err(|_| FileError::Io("library lock poisoned".into()))
}

/// Whether `path` is a log file, that is any file below [`LOG_FOLDER`].
fn is_log(path: &str) -> bool {
    path.starts_with(LOG_FOLDER) && path.len() > LOG_FOLDER.len()
}

impl Library {
    /// Opens a library on the file access of the shell.
    #[must_use]
    pub fn new(files: Arc<dyn LibraryFiles>) -> Self {
        Self {
            files,
            state: Mutex::new(State::default()),
        }
    }

    /// Lists the library and reads what came in since the last refresh.
    ///
    /// A log file that is not downloaded is asked for once; until it is local again its
    /// state is [`FileState::Downloading`]. "Once" holds as long as the path stays in the
    /// listing: a path that drops out of it and comes back is asked for anew. A log file
    /// that has vanished between listing and reading drops out of the state, every other
    /// read failure is passed on.
    ///
    /// Whether a log file has anything new is decided by the size the shell reports. A
    /// shell that cannot tell the size must fail instead of reporting `0`, otherwise its
    /// log counts as read to the end for good.
    pub fn refresh(&self) -> Result<LibrarySnapshot, FileError> {
        // Listing happens under the lock, so two refreshes cannot interleave and apply an
        // older listing to a newer read position.
        let mut state = lock(&self.state)?;
        let mut listed = self.files.list()?;
        listed.sort_by(|a, b| a.path.cmp(&b.path));

        // Only files that are still listed keep their read position.
        let present: BTreeSet<&str> = listed.iter().map(|entry| entry.path.as_str()).collect();
        state.logs.retain(|path, _| present.contains(path.as_str()));
        state
            .requested
            .retain(|path| present.contains(path.as_str()));

        let mut files = Vec::with_capacity(listed.len());
        for entry in listed {
            let state_shown = match entry.state {
                FileState::Local => {
                    let shown = if is_log(&entry.path) {
                        Self::read_log(&*self.files, &mut state, &entry)?
                    } else {
                        FileState::Local
                    };
                    // The mark falls only when the file really was readable. A read that
                    // reports the file as evicted keeps it, otherwise every refresh would
                    // ask for the download again.
                    if shown == FileState::Local {
                        state.requested.remove(&entry.path);
                    }
                    shown
                }
                FileState::NotDownloaded | FileState::Downloading => {
                    if is_log(&entry.path) {
                        Self::request_once(&*self.files, &mut state, &entry.path);
                    }
                    if state.requested.contains(&entry.path) {
                        FileState::Downloading
                    } else {
                        entry.state
                    }
                }
            };
            files.push(FileEntry {
                state: state_shown,
                ..entry
            });
        }

        Ok(Self::snapshot(files, &state))
    }

    /// Appends `text` as one line to the log file at `path` and refreshes afterwards.
    ///
    /// `path` must be a log file, that is any path below [`LOG_FOLDER`]: nothing else in a library
    /// is a file that gets lines appended. `text` must not contain a line break: one call
    /// is one line.
    ///
    /// An `Err` means the line was **not** written. A failure of the refresh afterwards
    /// does not take the write with it: the line is on the disk, and a caller who treated
    /// it as not written would write it twice. It arrives as
    /// [`AppendResult::refresh_error`] with no snapshot instead.
    pub fn append_line(&self, path: &str, text: &str) -> Result<AppendResult, FileError> {
        if !is_log(path) {
            return Err(FileError::Io(format!(
                "{path} is no log file: only a path below {LOG_FOLDER} takes lines"
            )));
        }
        if text.contains('\n') {
            return Err(FileError::Io(
                "a log line must not contain a line break".into(),
            ));
        }
        let mut line = String::with_capacity(text.len() + 1);
        line.push_str(text);
        line.push('\n');
        self.files.append(path, line.as_bytes())?;
        Ok(match self.refresh() {
            Ok(snapshot) => AppendResult {
                snapshot: Some(snapshot),
                refresh_error: None,
            },
            Err(err) => AppendResult {
                snapshot: None,
                refresh_error: Some(err.to_string()),
            },
        })
    }

    /// Asks the system to fetch the content of the file at `path`.
    pub fn download(&self, path: &str) -> Result<(), FileError> {
        self.files.start_download(path)?;
        lock(&self.state)?.requested.insert(path.to_owned());
        Ok(())
    }

    /// Asks for the download of `path` unless that has already happened.
    fn request_once(files: &dyn LibraryFiles, state: &mut State, path: &str) {
        if state.requested.contains(path) {
            return;
        }
        // A failed request is not worth aborting the refresh: the next one tries again.
        if files.start_download(path).is_ok() {
            state.requested.insert(path.to_owned());
        }
    }

    /// Reads the new bytes of one log file and returns the state to show for it.
    fn read_log(
        files: &dyn LibraryFiles,
        state: &mut State,
        entry: &FileEntry,
    ) -> Result<FileState, FileError> {
        let offset = {
            let log = state.logs.entry(entry.path.clone()).or_default();
            // A shorter file means the sync service delivered an older version: read it anew.
            if entry.size < log.read_offset {
                log.read_offset = 0;
                log.lines.clear();
            }
            log.read_offset
        };
        if entry.size == offset {
            return Ok(FileState::Local);
        }
        match files.read_from(&entry.path, offset) {
            Ok(data) => {
                let log = state.logs.entry(entry.path.clone()).or_default();
                // The position stops behind the last line break: a half written line is read
                // again next time.
                let complete = match data.iter().rposition(|byte| *byte == b'\n') {
                    Some(last) => &data[..=last],
                    None => return Ok(FileState::Local),
                };
                let mut parts = complete.split(|byte| *byte == b'\n');
                // `complete` ends with a line break, so the last part is always empty and
                // belongs to no line. Every other part is a line, an empty one included:
                // a line that was written must not vanish from the snapshot.
                parts.next_back();
                for line in parts {
                    if log.lines.len() == TAIL_LINES {
                        log.lines.pop_front();
                    }
                    log.lines
                        .push_back(String::from_utf8_lossy(line).into_owned());
                }
                log.read_offset = offset + complete.len() as u64;
                Ok(FileState::Local)
            }
            // The file vanished between listing and reading; forget it, do not fail.
            Err(FileError::NotFound) => {
                state.logs.remove(&entry.path);
                state.requested.remove(&entry.path);
                Ok(FileState::Local)
            }
            // The listing said local, the read says otherwise: treat it like an evicted file.
            Err(FileError::NotDownloaded) => {
                Self::request_once(files, state, &entry.path);
                if state.requested.contains(&entry.path) {
                    Ok(FileState::Downloading)
                } else {
                    Ok(FileState::NotDownloaded)
                }
            }
            Err(err) => Err(err),
        }
    }

    fn snapshot(files: Vec<FileEntry>, state: &State) -> LibrarySnapshot {
        let logs = state
            .logs
            .iter()
            .map(|(path, log)| LogTail {
                path: path.clone(),
                lines: log.lines.iter().cloned().collect(),
                read_offset: log.read_offset,
            })
            .collect();
        LibrarySnapshot { files, logs }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library in memory: content, state and the calls the core made.
    #[derive(Default)]
    struct FakeState {
        files: BTreeMap<String, (Vec<u8>, FileState)>,
        downloads: Vec<String>,
        /// Paths whose read fails with this error instead of returning bytes.
        read_errors: BTreeMap<String, FileError>,
        /// `start_download` fails for these paths.
        download_errors: BTreeSet<String>,
        /// `list` fails with this error instead of listing.
        list_error: Option<FileError>,
        /// Time of the last change per path, `0` if missing.
        modified: BTreeMap<String, u64>,
    }

    #[derive(Default)]
    struct FakeFiles {
        state: Mutex<FakeState>,
    }

    impl FakeFiles {
        fn with(&self, change: impl FnOnce(&mut FakeState)) {
            change(&mut self.state.lock().expect("fake lock"));
        }

        fn put(&self, path: &str, content: &str, state: FileState) {
            self.with(|fake| {
                fake.files
                    .insert(path.to_owned(), (content.as_bytes().to_vec(), state));
            });
        }

        fn content(&self, path: &str) -> String {
            let fake = self.state.lock().expect("fake lock");
            let (bytes, _) = fake.files.get(path).expect("file exists");
            String::from_utf8_lossy(bytes).into_owned()
        }

        fn downloads(&self) -> Vec<String> {
            self.state.lock().expect("fake lock").downloads.clone()
        }
    }

    impl LibraryFiles for FakeFiles {
        fn list(&self) -> Result<Vec<FileEntry>, FileError> {
            let fake = self.state.lock().expect("fake lock");
            if let Some(err) = &fake.list_error {
                return Err(err.clone());
            }
            Ok(fake
                .files
                .iter()
                .map(|(path, (bytes, state))| FileEntry {
                    path: path.clone(),
                    size: if *state == FileState::Local {
                        bytes.len() as u64
                    } else {
                        0
                    },
                    modified_ms: fake.modified.get(path).copied().unwrap_or(0),
                    state: *state,
                })
                .collect())
        }

        fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
            let fake = self.state.lock().expect("fake lock");
            if let Some(err) = fake.read_errors.get(path) {
                return Err(err.clone());
            }
            let (bytes, _) = fake.files.get(path).ok_or(FileError::NotFound)?;
            let from = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(bytes.len());
            Ok(bytes[from..].to_vec())
        }

        fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
            self.with(|fake| {
                let entry = fake
                    .files
                    .entry(path.to_owned())
                    .or_insert_with(|| (Vec::new(), FileState::Local));
                entry.0.extend_from_slice(data);
            });
            Ok(())
        }

        fn start_download(&self, path: &str) -> Result<(), FileError> {
            let mut fake = self.state.lock().expect("fake lock");
            if fake.download_errors.contains(path) {
                return Err(FileError::Io("download refused".into()));
            }
            fake.downloads.push(path.to_owned());
            Ok(())
        }
    }

    fn library() -> (Arc<FakeFiles>, Library) {
        let files = Arc::new(FakeFiles::default());
        let library = Library::new(Arc::clone(&files) as Arc<dyn LibraryFiles>);
        (files, library)
    }

    fn tail<'a>(snapshot: &'a LibrarySnapshot, path: &str) -> &'a LogTail {
        snapshot
            .logs
            .iter()
            .find(|log| log.path == path)
            .expect("log in snapshot")
    }

    fn entry<'a>(snapshot: &'a LibrarySnapshot, path: &str) -> &'a FileEntry {
        snapshot
            .files
            .iter()
            .find(|file| file.path == path)
            .expect("file in snapshot")
    }

    #[test]
    fn files_are_sorted_and_non_logs_keep_their_state() {
        let (files, library) = library();
        files.put("b.pdf", "zwei", FileState::Local);
        files.put("a.pdf", "eins", FileState::NotDownloaded);
        let snapshot = library.refresh().expect("refresh");
        let paths: Vec<&str> = snapshot
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["a.pdf", "b.pdf"]);
        // Only log files are fetched on their own; a PDF waits for the user.
        assert_eq!(entry(&snapshot, "a.pdf").state, FileState::NotDownloaded);
        assert!(files.downloads().is_empty());
        assert_eq!(entry(&snapshot, "b.pdf").size, 4);
        assert!(snapshot.logs.is_empty());
    }

    #[test]
    fn the_time_of_the_last_change_passes_through() {
        let (files, library) = library();
        files.put("a.pdf", "eins", FileState::Local);
        files.put("b.pdf", "zwei", FileState::NotDownloaded);
        files.with(|fake| {
            fake.modified.insert("a.pdf".into(), 1_700_000_000_123);
        });
        let snapshot = library.refresh().expect("refresh");
        assert_eq!(entry(&snapshot, "a.pdf").modified_ms, 1_700_000_000_123);
        // Unknown stays 0.
        assert_eq!(entry(&snapshot, "b.pdf").modified_ms, 0);
    }

    #[test]
    fn reads_only_the_new_lines_of_a_log() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\nzwei\n",
            FileState::Local,
        );
        let first = library.refresh().expect("refresh");
        let log = tail(&first, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert_eq!(log.lines, ["eins", "zwei"]);
        assert_eq!(log.read_offset, 10);

        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\nzwei\ndrei\n",
            FileState::Local,
        );
        let second = library.refresh().expect("refresh");
        let log = tail(&second, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert_eq!(log.lines, ["eins", "zwei", "drei"]);
        assert_eq!(log.read_offset, 15);
    }

    #[test]
    fn a_half_written_line_is_read_again() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\nzwe",
            FileState::Local,
        );
        let first = library.refresh().expect("refresh");
        let log = tail(&first, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert_eq!(log.lines, ["eins"]);
        // The position stops behind the last line break, not at the end of the file.
        assert_eq!(log.read_offset, 5);

        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\nzwei\n",
            FileState::Local,
        );
        let second = library.refresh().expect("refresh");
        let log = tail(&second, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert_eq!(log.lines, ["eins", "zwei"]);
        assert_eq!(log.read_offset, 10);
    }

    #[test]
    fn a_log_without_a_line_break_yields_no_line() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "ohne Ende",
            FileState::Local,
        );
        let snapshot = library.refresh().expect("refresh");
        let log = tail(&snapshot, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert!(log.lines.is_empty());
        assert_eq!(log.read_offset, 0);
    }

    #[test]
    fn only_the_last_twenty_lines_are_kept() {
        let (files, library) = library();
        let content: String = (1..=25).map(|n| format!("Zeile {n}\n")).collect();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            &content,
            FileState::Local,
        );
        let snapshot = library.refresh().expect("refresh");
        let log = tail(&snapshot, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert_eq!(log.lines.len(), TAIL_LINES);
        assert_eq!(log.lines.first().map(String::as_str), Some("Zeile 6"));
        assert_eq!(log.lines.last().map(String::as_str), Some("Zeile 25"));
        assert_eq!(log.read_offset, content.len() as u64);
    }

    #[test]
    fn a_shorter_file_is_read_from_the_start() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\nzwei\n",
            FileState::Local,
        );
        let first = library.refresh().expect("refresh");
        assert_eq!(
            tail(&first, "Amiscara Annotate/log/geraet-a/spike.txt").read_offset,
            10
        );

        // The sync service delivered an older, shorter version of the file.
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "neu\n",
            FileState::Local,
        );
        let second = library.refresh().expect("refresh");
        let log = tail(&second, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert_eq!(log.lines, ["neu"]);
        assert_eq!(log.read_offset, 4);
    }

    #[test]
    fn an_evicted_log_is_fetched_once_and_shown_as_downloading() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-b/spike.txt",
            "fremd\n",
            FileState::NotDownloaded,
        );
        let first = library.refresh().expect("refresh");
        assert_eq!(
            entry(&first, "Amiscara Annotate/log/geraet-b/spike.txt").state,
            FileState::Downloading
        );
        assert_eq!(
            files.downloads(),
            ["Amiscara Annotate/log/geraet-b/spike.txt"]
        );

        // Still not here: no second request.
        let second = library.refresh().expect("refresh");
        assert_eq!(
            entry(&second, "Amiscara Annotate/log/geraet-b/spike.txt").state,
            FileState::Downloading
        );
        assert_eq!(
            files.downloads(),
            ["Amiscara Annotate/log/geraet-b/spike.txt"]
        );

        files.put(
            "Amiscara Annotate/log/geraet-b/spike.txt",
            "fremd\n",
            FileState::Local,
        );
        let third = library.refresh().expect("refresh");
        assert_eq!(
            entry(&third, "Amiscara Annotate/log/geraet-b/spike.txt").state,
            FileState::Local
        );
        assert_eq!(
            tail(&third, "Amiscara Annotate/log/geraet-b/spike.txt").lines,
            ["fremd"]
        );

        // Evicted again, so it is asked for again.
        files.put(
            "Amiscara Annotate/log/geraet-b/spike.txt",
            "fremd\n",
            FileState::NotDownloaded,
        );
        library.refresh().expect("refresh");
        assert_eq!(files.downloads().len(), 2);
    }

    #[test]
    fn a_refused_download_is_asked_for_again() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-b/spike.txt",
            "fremd\n",
            FileState::NotDownloaded,
        );
        files.with(|fake| {
            fake.download_errors
                .insert("Amiscara Annotate/log/geraet-b/spike.txt".into());
        });
        let snapshot = library.refresh().expect("refresh");
        // The request failed, so the file stays what the shell reported.
        assert_eq!(
            entry(&snapshot, "Amiscara Annotate/log/geraet-b/spike.txt").state,
            FileState::NotDownloaded
        );
        files.with(|fake| {
            fake.download_errors.clear();
        });
        library.refresh().expect("refresh");
        assert_eq!(
            files.downloads(),
            ["Amiscara Annotate/log/geraet-b/spike.txt"]
        );
    }

    #[test]
    fn a_vanished_log_drops_out_without_an_error() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\n",
            FileState::Local,
        );
        let first = library.refresh().expect("refresh");
        assert_eq!(
            tail(&first, "Amiscara Annotate/log/geraet-a/spike.txt").lines,
            ["eins"]
        );

        // Listed and grown, but gone by the time it is read.
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\nzwei\n",
            FileState::Local,
        );
        files.with(|fake| {
            fake.read_errors.insert(
                "Amiscara Annotate/log/geraet-a/spike.txt".into(),
                FileError::NotFound,
            );
        });
        let second = library.refresh().expect("refresh");
        assert!(second.logs.is_empty());
        assert_eq!(
            entry(&second, "Amiscara Annotate/log/geraet-a/spike.txt").state,
            FileState::Local
        );
    }

    #[test]
    fn a_log_that_is_no_longer_listed_loses_its_position() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\n",
            FileState::Local,
        );
        library.refresh().expect("refresh");
        files.with(|fake| {
            fake.files
                .remove("Amiscara Annotate/log/geraet-a/spike.txt");
        });
        let snapshot = library.refresh().expect("refresh");
        assert!(snapshot.logs.is_empty());
        assert!(snapshot.files.is_empty());
    }

    #[test]
    fn a_read_that_reports_an_evicted_file_shows_it_as_downloading() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\n",
            FileState::Local,
        );
        files.with(|fake| {
            fake.read_errors.insert(
                "Amiscara Annotate/log/geraet-a/spike.txt".into(),
                FileError::NotDownloaded,
            );
        });
        let snapshot = library.refresh().expect("refresh");
        assert_eq!(
            entry(&snapshot, "Amiscara Annotate/log/geraet-a/spike.txt").state,
            FileState::Downloading
        );
        assert_eq!(
            files.downloads(),
            ["Amiscara Annotate/log/geraet-a/spike.txt"]
        );
    }

    #[test]
    fn a_read_that_reports_an_evicted_file_asks_only_once() {
        let (files, library) = library();
        let path = "Amiscara Annotate/log/geraet-a/spike.txt";
        files.put(path, "eins\n", FileState::Local);
        files.with(|fake| {
            fake.read_errors
                .insert(path.into(), FileError::NotDownloaded);
        });
        for _ in 0..3 {
            let snapshot = library.refresh().expect("refresh");
            assert_eq!(entry(&snapshot, path).state, FileState::Downloading);
        }
        // The listing keeps saying local, so the mark must survive the read.
        assert_eq!(files.downloads(), [path]);

        files.with(|fake| {
            fake.read_errors.clear();
        });
        let after = library.refresh().expect("refresh");
        assert_eq!(entry(&after, path).state, FileState::Local);
        assert_eq!(tail(&after, path).lines, ["eins"]);
    }

    #[test]
    fn another_read_error_fails_the_refresh() {
        let (files, library) = library();
        files.put(
            "Amiscara Annotate/log/geraet-a/spike.txt",
            "eins\n",
            FileState::Local,
        );
        files.with(|fake| {
            fake.read_errors.insert(
                "Amiscara Annotate/log/geraet-a/spike.txt".into(),
                FileError::Io("Platte weg".into()),
            );
        });
        assert_eq!(
            library.refresh(),
            Err(FileError::Io("Platte weg".into())),
            "an unexpected read error must not be swallowed"
        );
    }

    #[test]
    fn append_line_writes_one_line_and_refreshes() {
        let (files, library) = library();
        let snapshot = library
            .append_line("Amiscara Annotate/log/geraet-a/spike.txt", "erste Zeile")
            .expect("append")
            .snapshot
            .expect("snapshot");
        assert_eq!(
            files.content("Amiscara Annotate/log/geraet-a/spike.txt"),
            "erste Zeile\n"
        );
        let log = tail(&snapshot, "Amiscara Annotate/log/geraet-a/spike.txt");
        assert_eq!(log.lines, ["erste Zeile"]);
        assert_eq!(log.read_offset, 12);

        let second = library
            .append_line("Amiscara Annotate/log/geraet-a/spike.txt", "zweite Zeile")
            .expect("append")
            .snapshot
            .expect("snapshot");
        assert_eq!(
            tail(&second, "Amiscara Annotate/log/geraet-a/spike.txt").lines,
            ["erste Zeile", "zweite Zeile"]
        );
    }

    #[test]
    fn an_empty_line_stays_in_the_snapshot() {
        let (files, library) = library();
        // Written, confirmed and therefore visible: an empty line must not vanish.
        let written = library
            .append_line("Amiscara Annotate/log/geraet-a/spike.txt", "")
            .expect("append")
            .snapshot
            .expect("snapshot");
        assert_eq!(
            tail(&written, "Amiscara Annotate/log/geraet-a/spike.txt").lines,
            [""]
        );
        assert_eq!(
            files.content("Amiscara Annotate/log/geraet-a/spike.txt"),
            "\n"
        );

        let second = library
            .append_line("Amiscara Annotate/log/geraet-a/spike.txt", "danach")
            .expect("append")
            .snapshot
            .expect("snapshot");
        assert_eq!(
            tail(&second, "Amiscara Annotate/log/geraet-a/spike.txt").lines,
            ["", "danach"]
        );
        assert_eq!(
            tail(&second, "Amiscara Annotate/log/geraet-a/spike.txt").read_offset,
            8
        );
    }

    #[test]
    fn a_written_line_stays_written_when_the_refresh_fails() {
        let (files, library) = library();
        let path = "Amiscara Annotate/log/geraet-a/spike.txt";
        files.with(|fake| {
            fake.list_error = Some(FileError::Io("Ordner weg".into()));
        });
        let result = library.append_line(path, "trotzdem").expect("line written");
        // Geschrieben heißt geschrieben: Wer das als Fehler nähme, schriebe sie doppelt.
        assert_eq!(files.content(path), "trotzdem\n");
        assert!(result.snapshot.is_none());
        assert_eq!(
            result.refresh_error.as_deref(),
            Some("file error: Ordner weg")
        );

        files.with(|fake| {
            fake.list_error = None;
        });
        let snapshot = library.refresh().expect("refresh");
        assert_eq!(tail(&snapshot, path).lines, ["trotzdem"]);
    }

    #[test]
    fn only_a_log_file_takes_a_line() {
        let (files, library) = library();
        let err = library
            .append_line("buch.pdf", "kein Log")
            .expect_err("no log file");
        assert!(matches!(err, FileError::Io(_)), "got {err:?}");
        // Nothing was written to the PDF.
        assert!(library.refresh().expect("refresh").files.is_empty());
        assert!(files.downloads().is_empty());
    }

    #[test]
    fn a_line_break_in_the_text_is_refused() {
        let (files, library) = library();
        let err = library
            .append_line("Amiscara Annotate/log/geraet-a/spike.txt", "eins\nzwei")
            .expect_err("line break refused");
        assert!(matches!(err, FileError::Io(_)), "got {err:?}");
        // Nothing was written.
        assert!(library.refresh().expect("refresh").files.is_empty());
        assert!(files.downloads().is_empty());
    }

    #[test]
    fn invalid_utf8_becomes_a_lossy_line() {
        let (files, library) = library();
        files.with(|fake| {
            fake.files.insert(
                "Amiscara Annotate/log/geraet-a/spike.txt".into(),
                (vec![b'a', 0xff, b'b', b'\n'], FileState::Local),
            );
        });
        let snapshot = library.refresh().expect("refresh");
        assert_eq!(
            tail(&snapshot, "Amiscara Annotate/log/geraet-a/spike.txt").lines,
            ["a\u{fffd}b"]
        );
    }

    #[test]
    fn download_marks_a_file_as_downloading() {
        let (files, library) = library();
        files.put("a.pdf", "eins", FileState::NotDownloaded);
        library.download("a.pdf").expect("download");
        assert_eq!(files.downloads(), ["a.pdf"]);
        let snapshot = library.refresh().expect("refresh");
        assert_eq!(entry(&snapshot, "a.pdf").state, FileState::Downloading);

        files.put("a.pdf", "eins", FileState::Local);
        let second = library.refresh().expect("refresh");
        assert_eq!(entry(&second, "a.pdf").state, FileState::Local);
    }

    #[test]
    fn the_log_folder_itself_is_no_log_file() {
        let (files, library) = library();
        files.put(LOG_FOLDER, "", FileState::Local);
        let snapshot = library.refresh().expect("refresh");
        assert!(snapshot.logs.is_empty());
    }
}
