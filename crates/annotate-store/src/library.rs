//! Id and explanation of a library: `library.json` and `LIESMICH.txt` in the companion
//! folder (data concept, sections 3 and 16).
//!
//! Both files are written once, when the library is created, and never again. The store
//! creates them when it first writes in a library whose companion folder holds nothing of
//! any device yet ([`crate::LogStore::open_with`], #193), or when the user asks for it.

use annotate_model::DeviceId;
use uuid::Uuid;

use crate::files::{DATA_FOLDER, DEVICES_FOLDER, FileError, LOG_FOLDER, LibraryFiles};
use crate::log::log_file;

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

/// Device of an entry `devices/<device>.json` with the id written as the store writes it.
pub(crate) fn entry_file(path: &str) -> Option<DeviceId> {
    let name = path.strip_prefix(DEVICES_FOLDER)?.strip_suffix(".json")?;
    let id: DeviceId = name.parse().ok()?;
    (id.to_string() == name).then_some(id)
}

/// Whether a device has written in the companion folder already: a device entry
/// `devices/<device>.json` or a log in `log/`, evicted ones included, of any device, this
/// one too (#193). Then a missing `library.json` is on its way or lost, and the store
/// does not create one by itself ([`crate::LibraryCreation::IfUnused`]).
///
/// # Errors
///
/// The error of listing one of the two folders.
pub fn companion_data(files: &dyn LibraryFiles) -> Result<bool, FileError> {
    if files
        .list_folder(DEVICES_FOLDER)?
        .iter()
        .any(|entry| entry_file(&entry.path).is_some())
    {
        return Ok(true);
    }
    Ok(files
        .list_folder(LOG_FOLDER)?
        .iter()
        .any(|entry| log_file(&entry.path).is_some()))
}

/// Names of the conflict copies of `library.json` that sync services leave beside it
/// (`library (conflicted copy …).json`, `library.sync-conflict-….json`,
/// `library 2.json`): files right in the companion folder whose name starts with
/// `library` and ends in `.json`, `library.json` itself left out, sorted (#193). The app
/// explains them; nobody reads them.
///
/// # Errors
///
/// The error of listing the companion folder.
pub fn library_copies(files: &dyn LibraryFiles) -> Result<Vec<String>, FileError> {
    let mut copies: Vec<String> = files
        .list_folder(DATA_FOLDER)?
        .into_iter()
        .filter_map(|entry| {
            let name = entry.path.strip_prefix(DATA_FOLDER)?;
            let copy = !name.contains('/')
                && name.starts_with("library")
                && name.ends_with(".json")
                && name != "library.json";
            copy.then(|| name.to_owned())
        })
        .collect();
    copies.sort();
    copies.dedup();
    Ok(copies)
}

/// The id in the first line of `library.json`; `None` if the file is missing or its first
/// line holds no id as text (a half or broken line). Only the first line counts, as
/// [`create_library_files`] describes.
///
/// # Errors
///
/// [`FileError::NotDownloaded`] if the file is evicted, otherwise the error of reading it.
pub fn read_library_id(files: &dyn LibraryFiles) -> Result<Option<String>, FileError> {
    let id = first_line(files)?
        .and_then(|value| value.get("id")?.as_str().map(str::to_owned))
        .filter(|id| !id.is_empty());
    Ok(id)
}

/// The format version `v` in the first line of `library.json`; `None` if the file is
/// missing or its first line holds no whole number of 1 or more in `v` (a half or broken
/// line, a version as text). Only such a number counts, so a damaged file never shuts a
/// library for good (#158). A version above [`LIBRARY_FORMAT`] is newer than this app:
/// the store opens the library read-only ([`crate::LogStore::newer_format`]).
///
/// # Errors
///
/// [`FileError::NotDownloaded`] if the file is evicted, otherwise the error of reading it.
pub fn read_library_format(files: &dyn LibraryFiles) -> Result<Option<u64>, FileError> {
    let format = first_line(files)?
        .and_then(|value| value.get("v")?.as_u64())
        .filter(|v| *v >= 1);
    Ok(format)
}

/// The first line of `library.json` as JSON, `None` if the file is missing or the line is
/// no JSON.
fn first_line(files: &dyn LibraryFiles) -> Result<Option<serde_json::Value>, FileError> {
    let bytes = match files.read_from(LIBRARY_FILE, 0) {
        Ok(bytes) => bytes,
        Err(FileError::NotFound) => return Ok(None),
        Err(err) => return Err(err),
    };
    let first = bytes
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    Ok(serde_json::from_slice(first).ok())
}

/// Creates `LIESMICH.txt` and `library.json` with a new id (UUIDv7), unless `library.json`
/// is there, evicted or not. Then nothing is written, whatever it holds.
///
/// Both files are created with [`LibraryFiles::create_new`], never appended to (#157). Of
/// two creators on one device, or a `library.json` of another device that arrives between
/// the check and the write, exactly one file wins: `library.json` keeps one line and one
/// id, and the creator that lost takes over the id that is there. `LIESMICH.txt` comes
/// first, so `library.json` of a single creator marks a library that is complete; of two
/// creators at once, the one that lost `LIESMICH.txt` may create `library.json` while the
/// other still writes it. A creation that broke off
/// between the two only adds `library.json` on the next call. `library.json` is one line,
/// `{"v":1,"id":"<uuid>"}`; only the first line counts, should a file ever hold more.
///
/// Across devices no sync service creates exclusively: two devices that create the library
/// before the service has brought the other one's file both write one. Then the
/// `library.json` the service keeps is valid, the other one stays as a conflict copy that
/// is never read (`docs/store.md`, section "Grenzen"). So the store calls this by itself
/// only while the companion folder holds nothing of any device ([`companion_data`]).
///
/// Returns whether this call created `library.json`.
///
/// # Errors
///
/// The error of the file access; reading `library.json` failed or writing did.
pub fn create_library_files(files: &dyn LibraryFiles) -> Result<bool, FileError> {
    if exists(files, LIBRARY_FILE)? {
        return Ok(false);
    }
    // Another creator may have written the explanation already: that is no error.
    files.create_new(README_FILE, README.as_bytes())?;
    let id = Uuid::now_v7();
    let mut json = serde_json::json!({ "v": LIBRARY_FORMAT, "id": id.to_string() }).to_string();
    json.push('\n');
    files.create_new(LIBRARY_FILE, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::files::FileState;
    use crate::testing::FakeFiles;

    /// Files written: `create_new` calls that created a file, and appends.
    fn writes(files: &FakeFiles) -> usize {
        files.with(|fake| fake.creates + fake.appends)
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
        assert_eq!(create_library_files(&files), Ok(true));
        let id = library_id(&files);
        assert_eq!(files.content(README_FILE), README);
        assert!(!README.contains('\u{2014}'));
        // Both files are created, never appended to.
        assert_eq!(files.with(|fake| (fake.creates, fake.appends)), (2, 0));

        assert_eq!(create_library_files(&files), Ok(false));
        assert_eq!(writes(&files), 2);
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
            assert_eq!(create_library_files(&files), Ok(false));
            assert_eq!(files.content(LIBRARY_FILE), content);
            // The explanation belongs to the creation, which happened elsewhere.
            assert!(!files.exists(README_FILE));
            assert_eq!(writes(&files), 0);
        }
    }

    #[test]
    fn an_evicted_library_json_counts_as_there() {
        let files = FakeFiles::default();
        files.put(LIBRARY_FILE, b"{}\n");
        files.set_state(LIBRARY_FILE, FileState::NotDownloaded);
        assert_eq!(create_library_files(&files), Ok(false));
        assert_eq!(writes(&files), 0);
        assert!(files.with(|fake| fake.downloads.is_empty()));
    }

    #[test]
    fn two_devices_creating_at_once_never_overwrite_a_library_json() {
        // Both devices create the library before the sync service has brought the other
        // one's files: each writes its own, the service keeps one as `library.json`.
        let ipad = FakeFiles::default();
        let mac = FakeFiles::default();
        assert_eq!(create_library_files(&ipad), Ok(true));
        assert_eq!(create_library_files(&mac), Ok(true));
        let kept = ipad.content(LIBRARY_FILE);
        assert_ne!(library_id(&ipad), library_id(&mac));

        // The Mac gets the file of the iPad and opens the library again.
        mac.put(LIBRARY_FILE, kept.as_bytes());
        let before = writes(&mac);
        assert_eq!(create_library_files(&mac), Ok(false));
        assert_eq!(writes(&mac), before);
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

        fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
            self.inner.create_new(path, data)
        }

        fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
            self.inner.replace(path, data)
        }

        fn remove(&self, path: &str) -> Result<bool, FileError> {
            self.inner.remove(path)
        }

        fn start_download(&self, path: &str) -> Result<(), FileError> {
            self.inner.start_download(path)
        }
    }

    #[test]
    fn a_library_json_arriving_between_check_and_write_is_taken_over() {
        let foreign = "{\"v\":1,\"id\":\"01937b00-0000-7000-8000-00000000000a\"}\n";
        let files = ArrivesLate {
            inner: FakeFiles::default(),
            foreign,
        };
        assert_eq!(create_library_files(&files), Ok(false));
        // The line of the other device stays the only one, its id is the id of the library.
        assert_eq!(files.inner.content(LIBRARY_FILE), foreign);
        assert_eq!(
            read_library_id(&files),
            Ok(Some("01937b00-0000-7000-8000-00000000000a".to_owned()))
        );
        assert_eq!(files.inner.with(|fake| fake.appends), 0);
    }

    #[test]
    fn two_creators_at_once_get_one_id() {
        use std::sync::Barrier;

        use crate::fs::FsFiles;
        use crate::testing::Folder;

        for round in 0..100 {
            let folder = Folder::new(&format!("library-race-{round}"));
            let files = FsFiles::new(folder.path());
            let start = Barrier::new(2);
            // Each creator: whether it created `library.json`, and the id it reads then. The
            // one that lost may read before the other has written its line (the file is
            // created empty first), then it sees no id yet, never another one.
            let runs: Vec<(bool, Option<String>)> = std::thread::scope(|scope| {
                let runs: Vec<_> = (0..2)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            let created = create_library_files(&files).expect("create");
                            (created, read_library_id(&files).expect("id"))
                        })
                    })
                    .collect();
                runs.into_iter()
                    .map(|run| run.join().expect("thread"))
                    .collect()
            });
            assert_eq!(
                runs.iter().filter(|(created, _)| *created).count(),
                1,
                "round {round}: {runs:?}"
            );
            let content =
                String::from_utf8(files.read_from(LIBRARY_FILE, 0).expect("read")).expect("utf-8");
            assert_eq!(content.lines().count(), 1, "round {round}: {content}");
            assert_eq!(
                files.read_from(README_FILE, 0).expect("readme"),
                README.as_bytes()
            );
            let id = read_library_id(&files).expect("id");
            assert!(id.is_some());
            assert!(
                runs.iter()
                    .all(|(created, read)| *read == id || (!created && read.is_none())),
                "round {round}: {runs:?}"
            );
        }
    }

    #[test]
    fn a_creation_that_broke_off_adds_only_library_json() {
        let files = FakeFiles::default();
        files.put(README_FILE, b"alt");
        assert_eq!(create_library_files(&files), Ok(true));
        assert_eq!(files.content(README_FILE), "alt");
        library_id(&files);
        assert_eq!(writes(&files), 1);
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
    fn the_format_comes_from_a_whole_number_in_the_first_line() {
        let files = FakeFiles::default();
        assert_eq!(read_library_format(&files), Ok(None));
        create_library_files(&files).expect("create");
        assert_eq!(
            read_library_format(&files),
            Ok(Some(u64::from(LIBRARY_FORMAT)))
        );

        let id = "01937b00-0000-7000-8000-00000000000a";
        for (content, expected) in [
            (format!("{{\"v\":1,\"id\":\"{id}\"}}\n"), Some(1)),
            (format!("{{\"v\":2,\"id\":\"{id}\",\"neu\":true}}"), Some(2)),
            (
                format!("{{\"v\":1,\"id\":\"{id}\"}}\n{{\"v\":3,\"id\":\"{id}\"}}\n"),
                Some(1),
            ),
            (format!("{{\"v\":2.5,\"id\":\"{id}\"}}\n"), None),
            (format!("{{\"v\":\"2\",\"id\":\"{id}\"}}\n"), None),
            (format!("{{\"v\":0,\"id\":\"{id}\"}}\n"), None),
            (format!("{{\"v\":-2,\"id\":\"{id}\"}}\n"), None),
            (format!("{{\"id\":\"{id}\"}}\n"), None),
            ("{\"v\":2,\"id\":\"0193".to_owned(), None),
            ("kein json".to_owned(), None),
            (String::new(), None),
        ] {
            let files = FakeFiles::default();
            files.put(LIBRARY_FILE, content.as_bytes());
            assert_eq!(read_library_format(&files), Ok(expected), "{content}");
        }

        let files = FakeFiles::default();
        files.put(LIBRARY_FILE, b"{\"v\":2}\n");
        files.set_state(LIBRARY_FILE, FileState::NotDownloaded);
        assert_eq!(read_library_format(&files), Err(FileError::NotDownloaded));
    }

    const DEVICE: &str = "01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e";

    #[test]
    fn companion_data_is_an_entry_or_a_log_of_any_device() {
        let files = FakeFiles::default();
        assert_eq!(companion_data(&files), Ok(false));
        // The explanation and a broken creation are no data of a device.
        files.put(README_FILE, README.as_bytes());
        files.put("Amiscara Annotate/devices/kein-geraet.json", b"{}");
        files.put(&format!("Amiscara Annotate/log/{DEVICE}/.tmp.jsonl"), b"");
        files.put("Amiscara Annotate/state/x.jsonl.zst", b"");
        assert_eq!(companion_data(&files), Ok(false));

        for path in [
            format!("Amiscara Annotate/devices/{DEVICE}.json"),
            format!("Amiscara Annotate/log/{DEVICE}/2026-11.jsonl"),
            format!("Amiscara Annotate/log/{DEVICE}/2026-11 (Konflikt).jsonl"),
        ] {
            let files = FakeFiles::default();
            files.put(&path, b"{}\n");
            assert_eq!(companion_data(&files), Ok(true), "{path}");
            // Evicted counts as well.
            files.set_state(&path, FileState::NotDownloaded);
            assert_eq!(companion_data(&files), Ok(true), "{path}");
        }
    }

    #[test]
    fn copies_of_library_json_are_found_by_name() {
        let files = FakeFiles::default();
        assert_eq!(library_copies(&files), Ok(Vec::new()));
        files.put(LIBRARY_FILE, b"{}\n");
        files.put(README_FILE, b"x");
        files.put(&format!("Amiscara Annotate/devices/{DEVICE}.json"), b"{}");
        files.put("Amiscara Annotate/log/library 2.json", b"{}");
        files.put("Amiscara Annotate/library.txt", b"{}");
        assert_eq!(library_copies(&files), Ok(Vec::new()));
        for name in [
            "library (conflicted copy 2026-11-29 101010).json",
            "library.sync-conflict-20261129-101010-ABCDEFG.json",
            "library 2.json",
        ] {
            files.put(&format!("Amiscara Annotate/{name}"), b"{}");
        }
        files.set_state("Amiscara Annotate/library 2.json", FileState::NotDownloaded);
        assert_eq!(
            library_copies(&files),
            Ok(vec![
                "library (conflicted copy 2026-11-29 101010).json".to_owned(),
                "library 2.json".to_owned(),
                "library.sync-conflict-20261129-101010-ABCDEFG.json".to_owned(),
            ])
        );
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
        assert_eq!(writes(&files), 0);
    }
}
