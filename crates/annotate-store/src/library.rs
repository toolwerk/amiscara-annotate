//! Id and explanation of a library: `library.json` and `LIESMICH.txt` in the companion
//! folder (data concept, sections 3 and 16).
//!
//! Both files are written once, when the library is created, and never again. The store
//! creates them when it first opens a library ([`crate::LogStore::open`]).

use uuid::Uuid;

use crate::files::{FileError, LibraryFiles};

/// Id and format version of the library, relative to its root.
pub const LIBRARY_FILE: &str = "Amiscara Annotate/library.json";

/// Short explanation of the companion folder for whoever finds it, relative to the root.
pub const README_FILE: &str = "Amiscara Annotate/LIESMICH.txt";

/// Format version of the library (data concept, section 16).
pub const LIBRARY_FORMAT: u32 = 1;

/// Text of `LIESMICH.txt`.
const README: &str = "\
Dieser Ordner gehört zu Amiscara Annotate.

Hier liegen die Markierungen, Notizen und anderen Begleitdaten zu den PDFs dieser
Bibliothek. Jedes Gerät schreibt seine Änderungen in eigene Dateien, und die Geräte
gleichen sich über diesen Ordner ab.

Bitte den Ordner nicht löschen, umbenennen oder verschieben und keine Datei darin
ändern, sonst gehen die Annotationen auf allen Geräten verloren. Wer die Begleitdaten
nicht mehr braucht, löscht sie in der App beim Entfernen der Bibliothek.
";

/// Whether a file lies in the library, evicted ones included.
pub(crate) fn exists(files: &dyn LibraryFiles, path: &str) -> Result<bool, FileError> {
    match files.read_from(path, 0) {
        Ok(_) | Err(FileError::NotDownloaded) => Ok(true),
        Err(FileError::NotFound) => Ok(false),
        Err(err) => Err(err),
    }
}

/// The id in the first line of `library.json`; `None` if the file is missing or its first
/// line holds no id as text (a half or broken line). Only the first line counts, as
/// [`create_library_files`] describes.
///
/// # Errors
///
/// [`FileError::NotDownloaded`] if the file is evicted, otherwise the error of reading it.
pub fn read_library_id(files: &dyn LibraryFiles) -> Result<Option<String>, FileError> {
    let bytes = match files.read_from(LIBRARY_FILE, 0) {
        Ok(bytes) => bytes,
        Err(FileError::NotFound) => return Ok(None),
        Err(err) => return Err(err),
    };
    let first = bytes
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    let id = serde_json::from_slice::<serde_json::Value>(first)
        .ok()
        .and_then(|value| value.get("id")?.as_str().map(str::to_owned))
        .filter(|id| !id.is_empty());
    Ok(id)
}

/// Creates `LIESMICH.txt` and `library.json` with a new id (UUIDv7), unless `library.json`
/// is there, evicted or not. Then nothing is written, whatever it holds.
///
/// `LIESMICH.txt` comes first, so `library.json` marks a library that is complete. A
/// creation that broke off between the two only adds `library.json` on the next call.
/// `library.json` is one line, `{"v":1,"id":"<uuid>"}`; should a second device append its
/// own in the moment between checking and writing, the first line stays the valid one.
///
/// # Errors
///
/// The error of the file access; reading `library.json` failed or writing did.
pub fn create_library_files(files: &dyn LibraryFiles) -> Result<(), FileError> {
    if exists(files, LIBRARY_FILE)? {
        return Ok(());
    }
    if !exists(files, README_FILE)? {
        files.append(README_FILE, README.as_bytes())?;
    }
    let id = Uuid::now_v7();
    let mut json = serde_json::json!({ "v": LIBRARY_FORMAT, "id": id.to_string() }).to_string();
    json.push('\n');
    files.append(LIBRARY_FILE, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::files::FileState;
    use crate::testing::FakeFiles;

    fn appends(files: &FakeFiles) -> usize {
        files.with(|fake| fake.appends)
    }

    /// Id of the `library.json` in `files`, checked against the format.
    fn library_id(files: &FakeFiles) -> Uuid {
        let content = files.content(LIBRARY_FILE);
        assert_eq!(content.lines().count(), 1, "{content}");
        assert!(content.ends_with('\n'));
        let value: Value = serde_json::from_str(&content).expect("json");
        assert_eq!(value.as_object().map(serde_json::Map::len), Some(2));
        assert_eq!(value["v"], Value::from(1));
        let id: Uuid = value["id"].as_str().expect("id").parse().expect("uuid");
        assert_eq!(id.get_version_num(), 7);
        assert_eq!(value["id"], Value::from(id.to_string()));
        id
    }

    #[test]
    fn a_new_library_gets_both_files_once() {
        let files = FakeFiles::default();
        create_library_files(&files).expect("create");
        let id = library_id(&files);
        assert_eq!(files.content(README_FILE), README);
        assert!(!README.contains('\u{2014}'));
        assert_eq!(appends(&files), 2);

        create_library_files(&files).expect("again");
        assert_eq!(appends(&files), 2);
        assert_eq!(library_id(&files), id);
    }

    #[test]
    fn a_library_json_that_is_there_stays_untouched() {
        for content in [
            r#"{"v":1,"id":"01937b00-0000-7000-8000-00000000000a"}"#.to_owned() + "\n",
            r#"{"v":2,"id":"01937b00-0000-7000-8000-00000000000a","neu":true}"#.to_owned(),
            "kein json".to_owned(),
            String::new(),
        ] {
            let files = FakeFiles::default();
            files.put(LIBRARY_FILE, content.as_bytes());
            create_library_files(&files).expect("create");
            assert_eq!(files.content(LIBRARY_FILE), content);
            // The explanation belongs to the creation, which happened elsewhere.
            assert!(!files.exists(README_FILE));
            assert_eq!(appends(&files), 0);
        }
    }

    #[test]
    fn an_evicted_library_json_counts_as_there() {
        let files = FakeFiles::default();
        files.put(LIBRARY_FILE, b"{}\n");
        files.set_state(LIBRARY_FILE, FileState::NotDownloaded);
        create_library_files(&files).expect("create");
        assert_eq!(appends(&files), 0);
        assert!(files.with(|fake| fake.downloads.is_empty()));
    }

    #[test]
    fn two_devices_creating_at_once_never_overwrite_a_library_json() {
        // Both devices create the library before the sync service has brought the other
        // one's files: each writes its own, the service keeps one as `library.json`.
        let ipad = FakeFiles::default();
        let mac = FakeFiles::default();
        create_library_files(&ipad).expect("ipad");
        create_library_files(&mac).expect("mac");
        let kept = ipad.content(LIBRARY_FILE);
        assert_ne!(library_id(&ipad), library_id(&mac));

        // The Mac gets the file of the iPad and opens the library again.
        mac.put(LIBRARY_FILE, kept.as_bytes());
        let before = appends(&mac);
        create_library_files(&mac).expect("mac again");
        assert_eq!(appends(&mac), before);
        assert_eq!(mac.content(LIBRARY_FILE), kept);
    }

    /// A library whose `library.json` from another device arrives right after the first
    /// check, before the store writes its own.
    struct ArrivesLate {
        inner: FakeFiles,
        foreign: &'static str,
    }

    impl LibraryFiles for ArrivesLate {
        fn list(&self) -> Result<Vec<crate::files::FileEntry>, FileError> {
            self.inner.list()
        }

        fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
            let read = self.inner.read_from(path, offset);
            if path == LIBRARY_FILE && read == Err(FileError::NotFound) {
                self.inner.put(LIBRARY_FILE, self.foreign.as_bytes());
            }
            read
        }

        fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
            self.inner.append(path, data)
        }

        fn start_download(&self, path: &str) -> Result<(), FileError> {
            self.inner.start_download(path)
        }
    }

    #[test]
    fn a_library_json_arriving_between_check_and_write_keeps_its_first_line() {
        let foreign = "{\"v\":1,\"id\":\"01937b00-0000-7000-8000-00000000000a\"}\n";
        let files = ArrivesLate {
            inner: FakeFiles::default(),
            foreign,
        };
        create_library_files(&files).expect("create");
        let content = files.inner.content(LIBRARY_FILE);
        // The store appends, it never truncates: the line of the other device stays first.
        assert!(content.starts_with(foreign), "{content}");
        assert_eq!(content.lines().count(), 2);
    }

    #[test]
    fn a_creation_that_broke_off_adds_only_library_json() {
        let files = FakeFiles::default();
        files.put(README_FILE, b"alt");
        create_library_files(&files).expect("create");
        assert_eq!(files.content(README_FILE), "alt");
        library_id(&files);
        assert_eq!(appends(&files), 1);
    }

    #[test]
    fn the_id_comes_from_the_first_line() {
        let files = FakeFiles::default();
        assert_eq!(read_library_id(&files), Ok(None));
        create_library_files(&files).expect("create");
        assert_eq!(
            read_library_id(&files),
            Ok(Some(library_id(&files).to_string()))
        );

        let id = "01937b00-0000-7000-8000-00000000000a";
        for (content, expected) in [
            (
                format!("{{\"v\":1,\"id\":\"{id}\"}}\n{{\"v\":1,\"id\":\"x\"}}\n"),
                Some(id),
            ),
            (
                format!("{{\"v\":2,\"id\":\"{id}\",\"neu\":true}}"),
                Some(id),
            ),
            ("{\"v\":1,\"id\":\"0193".to_owned(), None),
            ("{\"v\":1,\"id\":\"\"}\n".to_owned(), None),
            ("{\"v\":1,\"id\":7}\n".to_owned(), None),
            ("kein json".to_owned(), None),
            (String::new(), None),
        ] {
            let files = FakeFiles::default();
            files.put(LIBRARY_FILE, content.as_bytes());
            assert_eq!(
                read_library_id(&files),
                Ok(expected.map(str::to_owned)),
                "{content}"
            );
        }

        let files = FakeFiles::default();
        files.put(LIBRARY_FILE, b"{}\n");
        files.set_state(LIBRARY_FILE, FileState::NotDownloaded);
        assert_eq!(read_library_id(&files), Err(FileError::NotDownloaded));
    }

    #[test]
    fn a_failed_read_writes_nothing() {
        let files = FakeFiles::default();
        files.with(|fake| {
            fake.read_errors
                .insert(LIBRARY_FILE.to_owned(), FileError::Io("gesperrt".into()))
        });
        assert_eq!(
            create_library_files(&files),
            Err(FileError::Io("gesperrt".into()))
        );
        assert_eq!(appends(&files), 0);
    }
}
