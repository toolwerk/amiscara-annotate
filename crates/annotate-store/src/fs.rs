//! [`LibraryFiles`] on the file system, for Windows, Linux and the tests (data concept,
//! section 6.4). On Apple devices the Swift shell implements the trait itself.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::files::{FileEntry, FileError, FileState, LibraryFiles};

/// A library as a folder on the file system. Every file is local.
#[derive(Debug, Clone)]
pub struct FsFiles {
    root: PathBuf,
}

impl FsFiles {
    /// The library with its root at `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The root of the library.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The full path of `path`, which must stay inside the root.
    fn full(&self, path: &str) -> Result<PathBuf, FileError> {
        let relative = Path::new(path);
        let inside = !path.is_empty()
            && relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
        if !inside {
            return Err(FileError::Io(format!(
                "{path:?} is no path inside the library"
            )));
        }
        Ok(self.root.join(relative))
    }

    /// Errs if a folder on the way to `path` below the root is a symbolic link; `false`
    /// if one of them is missing (nothing lies there yet), `true` otherwise.
    fn check_no_link(&self, path: &str) -> Result<bool, FileError> {
        let mut folder = self.root.clone();
        let parts: Vec<_> = Path::new(path).components().collect();
        for part in parts.iter().take(parts.len().saturating_sub(1)) {
            folder.push(part);
            match fs::symlink_metadata(&folder) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(err) => return Err(io_error(path)(err)),
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(FileError::Io(format!("{path}: a link on the way")));
                }
                Ok(_) => {}
            }
        }
        Ok(true)
    }

    fn walk(&self, folder: &Path, prefix: &str, out: &mut Vec<FileEntry>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                // A name that is no UTF-8 cannot be passed on as a path.
                continue;
            };
            let path = format!("{prefix}{name}");
            // Symbolic links are not followed, so a link to a parent cannot loop.
            let kind = entry.file_type()?;
            if kind.is_dir() {
                self.walk(&entry.path(), &format!("{path}/"), out)?;
            } else if kind.is_file() {
                let meta = entry.metadata()?;
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |since| {
                        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
                    });
                out.push(FileEntry {
                    path,
                    size: meta.len(),
                    modified,
                    state: FileState::Local,
                });
            }
        }
        Ok(())
    }
}

fn io_error(path: &str) -> impl Fn(io::Error) -> FileError + '_ {
    move |err| match err.kind() {
        io::ErrorKind::NotFound => FileError::NotFound,
        _ => FileError::Io(format!("{path}: {err}")),
    }
}

/// Flushes the entries of `folders`, innermost first. Only possible on Unix; a failure is
/// ignored, the file itself is on the disk already.
fn sync_folders(folders: &[PathBuf]) {
    #[cfg(unix)]
    for folder in folders {
        let _ = fs::File::open(folder).and_then(|dir| dir.sync_all());
    }
    #[cfg(not(unix))]
    let _ = folders;
}

/// The folders that hold a new entry once `full` is written: the folder of a new file and
/// the folder above each folder created for it. Empty if the file is there already.
fn new_entries(full: &Path) -> Vec<PathBuf> {
    let mut changed: Vec<PathBuf> = Vec::new();
    if !full.exists() {
        let mut entry = full;
        while let Some(above) = entry.parent() {
            // A relative root ends in an empty path, which stands for the current folder.
            let above = if above.as_os_str().is_empty() {
                Path::new(".")
            } else {
                above
            };
            changed.push(above.to_owned());
            if above.exists() {
                break;
            }
            entry = above;
        }
    }
    changed
}

/// Creates the folder of `full` and the folders above it.
fn create_folder(full: &Path, path: &str) -> Result<(), FileError> {
    let folder = full
        .parent()
        .ok_or_else(|| FileError::Io(format!("{path}: no folder")))?;
    fs::create_dir_all(folder).map_err(io_error(path))
}

impl LibraryFiles for FsFiles {
    fn list(&self) -> Result<Vec<FileEntry>, FileError> {
        let mut out = Vec::new();
        match self.walk(&self.root, "", &mut out) {
            Ok(()) => Ok(out),
            Err(err) => Err(FileError::Io(format!("{}: {err}", self.root.display()))),
        }
    }

    /// Walks only `folder`. A path that leaves the library is an error, a missing folder
    /// yields no files. Anything that fails during the walk is an error, as in `list`: a
    /// file or folder that vanishes then must not make the logs look empty.
    fn list_folder(&self, folder: &str) -> Result<Vec<FileEntry>, FileError> {
        let full = self.full(folder.trim_end_matches('/'))?;
        match fs::symlink_metadata(&full) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(FileError::Io(format!("{folder}: {err}"))),
            Ok(_) => {}
        }
        let prefix = format!("{}/", folder.trim_end_matches('/'));
        let mut out = Vec::new();
        match self.walk(&full, &prefix, &mut out) {
            Ok(()) => Ok(out),
            Err(err) => Err(FileError::Io(format!("{folder}: {err}"))),
        }
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        let full = self.full(path)?;
        let mut file = fs::File::open(full).map_err(io_error(path))?;
        let len = file.metadata().map_err(io_error(path))?.len();
        let mut data = Vec::new();
        if offset < len {
            file.seek(SeekFrom::Start(offset)).map_err(io_error(path))?;
            file.read_to_end(&mut data).map_err(io_error(path))?;
        }
        Ok(data)
    }

    /// Appends and flushes the file to the disk (`fsync`, on Apple `F_FULLFSYNC`) before it
    /// returns. A new file also has its folder flushed on Unix, and every folder created
    /// for it the folder above, so its name survives a power loss as well.
    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        let full = self.full(path)?;
        let changed = new_entries(&full);
        create_folder(&full, path)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&full)
            .map_err(io_error(path))?;
        file.write_all(data).map_err(io_error(path))?;
        file.sync_all().map_err(io_error(path))?;
        sync_folders(&changed);
        Ok(())
    }

    /// Opens with `create_new` (`O_CREAT | O_EXCL`), so the file system decides which of
    /// two callers creates the file. Written and flushed like a new file in `append`.
    /// Creates nothing behind a symbolic link to a folder on the way (#58), which could
    /// point out of the library: files of taken over lines are written there when their
    /// folder seems empty.
    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        let full = self.full(path)?;
        self.check_no_link(path)?;
        let changed = new_entries(&full);
        create_folder(&full, path)?;
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&full)
        {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                // Folders this call created still get their entries flushed: the caller
                // that won may have found them there already and flushes only its own.
                sync_folders(changed.get(1..).unwrap_or_default());
                return Ok(false);
            }
            Err(err) => return Err(io_error(path)(err)),
        };
        file.write_all(data).map_err(io_error(path))?;
        file.sync_all().map_err(io_error(path))?;
        sync_folders(&changed);
        Ok(true)
    }

    /// Writes `.<name>.tmp-<pid>` in the same folder, flushes it and renames it over the
    /// file, then flushes the folder (and every folder created for it the folder above),
    /// so the new name survives a power loss. A temporary file left by a crash is passed
    /// over by every reader: its name starts with `.`. The new file gets the permissions of
    /// the one it replaces, so a private file stays private; a read-only file is not
    /// replaced.
    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        let full = self.full(path)?;
        let mut changed = new_entries(&full);
        create_folder(&full, path)?;
        let folder = full
            .parent()
            .ok_or_else(|| FileError::Io(format!("{path}: no folder")))?;
        let name = full
            .file_name()
            .ok_or_else(|| FileError::Io(format!("{path}: no name")))?
            .to_string_lossy();
        let temporary = folder.join(format!(".{name}.tmp-{}", std::process::id()));
        let before = fs::metadata(&full).ok().map(|meta| meta.permissions());
        // A file the user made read-only stays as it is.
        if before.as_ref().is_some_and(fs::Permissions::readonly) {
            return Err(FileError::Io(format!("{path}: read-only")));
        }
        // Never through what lies at the temporary name (a leftover, or a symbolic link
        // someone put there): removed first, then created anew only.
        let _ = fs::remove_file(&temporary);
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .and_then(|mut file| {
                if let Some(permissions) = before {
                    file.set_permissions(permissions)?;
                }
                file.write_all(data)?;
                file.sync_all()
            });
        if let Err(err) = written.and_then(|()| fs::rename(&temporary, &full)) {
            let _ = fs::remove_file(&temporary);
            return Err(io_error(path)(err));
        }
        // The folder holds a new name even if the file was there before.
        if changed.is_empty() {
            changed.push(folder.to_owned());
        }
        sync_folders(&changed);
        Ok(())
    }

    /// Looks at the folder alone: there if it is a folder, also behind a symbolic link;
    /// missing (the root included) is `false`, a file in its place `false` as well.
    fn folder_exists(&self, folder: &str) -> Result<bool, FileError> {
        let full = self.full(folder.trim_end_matches('/'))?;
        match fs::metadata(&full) {
            Ok(meta) => Ok(meta.is_dir()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(FileError::Io(format!("{folder}: {err}"))),
        }
    }

    /// Removes the file and flushes its folder, so the deletion survives a power loss as
    /// well. A folder at `path` is not removed, nor anything behind a symbolic link to a
    /// folder on the way, which could point out of the library.
    fn remove(&self, path: &str) -> Result<bool, FileError> {
        let full = self.full(path)?;
        if !self.check_no_link(path)? {
            return Ok(false);
        }
        match fs::symlink_metadata(&full) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(io_error(path)(err)),
            Ok(meta) if meta.is_dir() => {
                return Err(FileError::Io(format!("{path}: is a folder")));
            }
            Ok(_) => {}
        }
        match fs::remove_file(&full) {
            Ok(()) => {}
            // Gone in between: another caller removed it.
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(io_error(path)(err)),
        }
        if let Some(folder) = full.parent() {
            sync_folders(&[folder.to_owned()]);
        }
        Ok(true)
    }

    fn start_download(&self, _path: &str) -> Result<(), FileError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn appends_reads_and_lists() {
        let folder = Folder::new("fs");
        let files = FsFiles::new(folder.path());
        assert_eq!(files.root(), folder.path());
        files.append("a/b/c.jsonl", b"eins\n").expect("append");
        files.append("a/b/c.jsonl", b"zwei\n").expect("append");
        files.append("d.txt", b"x").expect("append");
        assert_eq!(
            files.read_from("a/b/c.jsonl", 0).expect("read"),
            b"eins\nzwei\n"
        );
        assert_eq!(files.read_from("a/b/c.jsonl", 5).expect("read"), b"zwei\n");
        assert!(files.read_from("a/b/c.jsonl", 10).expect("end").is_empty());
        assert!(files.read_from("a/b/c.jsonl", 99).expect("past").is_empty());
        assert_eq!(files.read_from("fehlt", 0), Err(FileError::NotFound));
        let mut listed = files.list().expect("list");
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        let paths: Vec<(&str, u64)> = listed.iter().map(|e| (e.path.as_str(), e.size)).collect();
        assert_eq!(paths, [("a/b/c.jsonl", 10), ("d.txt", 1)]);
        assert!(
            listed
                .iter()
                .all(|e| e.state == FileState::Local && e.modified > 0)
        );
        assert_eq!(files.start_download("d.txt"), Ok(()));
    }

    #[test]
    fn creates_a_new_file_only_once() {
        let folder = Folder::new("fs-create");
        let files = FsFiles::new(folder.path());
        assert_eq!(files.create_new("a/b/c.json", b"eins\n"), Ok(true));
        assert_eq!(files.read_from("a/b/c.json", 0).expect("read"), b"eins\n");
        // A second call writes nothing, with the same content or another.
        assert_eq!(files.create_new("a/b/c.json", b"eins\n"), Ok(false));
        assert_eq!(files.create_new("a/b/c.json", b"zwei\n"), Ok(false));
        assert_eq!(files.read_from("a/b/c.json", 0).expect("read"), b"eins\n");
        // A file appended to before counts as there.
        files.append("d.txt", b"x").expect("append");
        assert_eq!(files.create_new("d.txt", b"y"), Ok(false));
        assert_eq!(files.read_from("d.txt", 0).expect("read"), b"x");
        for path in ["", "../x", "a/../../x", "/etc/hosts", "./a"] {
            assert!(
                matches!(files.create_new(path, b"x"), Err(FileError::Io(_))),
                "{path}"
            );
        }
    }

    #[test]
    fn replaces_a_file_whole() {
        let folder = Folder::new("fs-replace");
        let files = FsFiles::new(folder.path());
        files.replace("a/b/c.json", b"eins\n").expect("create");
        assert_eq!(files.read_from("a/b/c.json", 0).expect("read"), b"eins\n");
        files
            .replace("a/b/c.json", "zwei, länger\n".as_bytes())
            .expect("replace");
        assert_eq!(
            files.read_from("a/b/c.json", 0).expect("read"),
            "zwei, länger\n".as_bytes()
        );
        files.replace("a/b/c.json", b"x").expect("shorter");
        assert_eq!(files.read_from("a/b/c.json", 0).expect("read"), b"x");
        // A private file stays private.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let full = folder.path().join("a/b/c.json");
            fs::set_permissions(&full, fs::Permissions::from_mode(0o600)).expect("private");
            files.replace("a/b/c.json", b"y").expect("again");
            let mode = fs::metadata(&full).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            fs::set_permissions(&full, fs::Permissions::from_mode(0o444)).expect("read-only");
            assert!(matches!(
                files.replace("a/b/c.json", b"z"),
                Err(FileError::Io(_))
            ));
            assert_eq!(files.read_from("a/b/c.json", 0).expect("read"), b"y");
            fs::set_permissions(&full, fs::Permissions::from_mode(0o600)).expect("back");
            // A symbolic link at the temporary name is not written through.
            let outside = Folder::new("fs-replace-outside");
            fs::create_dir_all(outside.path()).expect("outside folder");
            let target = outside.path().join("fremd.txt");
            fs::write(&target, b"fremd").expect("outside");
            let temporary = folder
                .path()
                .join(format!("a/b/.c.json.tmp-{}", std::process::id()));
            std::os::unix::fs::symlink(&target, &temporary).expect("link");
            files.replace("a/b/c.json", b"w").expect("past the link");
            assert_eq!(fs::read(&target).expect("outside"), b"fremd");
            assert_eq!(files.read_from("a/b/c.json", 0).expect("read"), b"w");
        }
        // No temporary file stays behind.
        let listed: Vec<String> = files
            .list()
            .expect("list")
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(listed, ["a/b/c.json"]);
        for path in ["", "../x", "a/../../x", "/etc/hosts", "./a"] {
            assert!(
                matches!(files.replace(path, b"x"), Err(FileError::Io(_))),
                "{path}"
            );
        }
    }

    #[test]
    fn tells_whether_a_folder_exists() {
        let folder = Folder::new("fs-folder-exists");
        let files = FsFiles::new(folder.path().join("Bib"));
        // The root itself is missing, as on an unmounted volume.
        assert_eq!(files.folder_exists("Amiscara Annotate/"), Ok(false));
        files
            .append("Amiscara Annotate/log/a.jsonl", b"x")
            .expect("append");
        assert_eq!(files.folder_exists("Amiscara Annotate/"), Ok(true));
        assert_eq!(files.folder_exists("Amiscara Annotate/log/"), Ok(true));
        assert_eq!(files.folder_exists("fehlt/"), Ok(false));
        // A file is no folder.
        assert_eq!(
            files.folder_exists("Amiscara Annotate/log/a.jsonl/"),
            Ok(false)
        );
        for path in ["", "/", "../", "/etc/"] {
            assert!(
                matches!(files.folder_exists(path), Err(FileError::Io(_))),
                "{path}"
            );
        }
    }

    #[test]
    fn removes_a_file() {
        let folder = Folder::new("fs-remove");
        let files = FsFiles::new(folder.path());
        files.append("a/b/c.jsonl", b"eins\n").expect("append");
        files.append("a/b/d.jsonl", b"zwei\n").expect("append");
        assert_eq!(files.remove("a/b/c.jsonl"), Ok(true));
        assert_eq!(files.read_from("a/b/c.jsonl", 0), Err(FileError::NotFound));
        // Missing, or removed before: nothing to do.
        assert_eq!(files.remove("a/b/c.jsonl"), Ok(false));
        assert_eq!(files.remove("fehlt/x.jsonl"), Ok(false));
        // The other file and the folders stay, also an empty folder.
        assert_eq!(files.remove("a/b/d.jsonl"), Ok(true));
        assert!(folder.path().join("a/b").is_dir());
        // A folder is no file.
        assert!(matches!(files.remove("a/b"), Err(FileError::Io(_))));
        // Nothing behind a link to a folder outside, only the link itself.
        #[cfg(unix)]
        {
            let outside = Folder::new("fs-remove-outside");
            fs::create_dir_all(outside.path()).expect("outside");
            fs::write(outside.path().join("x.jsonl"), b"fremd").expect("write");
            std::os::unix::fs::symlink(outside.path(), folder.path().join("a/link")).expect("link");
            assert!(matches!(
                files.remove("a/link/x.jsonl"),
                Err(FileError::Io(_))
            ));
            assert!(outside.path().join("x.jsonl").exists());
            assert_eq!(files.remove("a/link"), Ok(true));
            assert!(outside.path().join("x.jsonl").exists());
        }
        // Nothing is created behind a link to a folder outside either (#58).
        #[cfg(unix)]
        {
            let outside = Folder::new("fs-create-outside");
            fs::create_dir_all(outside.path()).expect("outside");
            std::os::unix::fs::symlink(outside.path(), folder.path().join("a/neu")).expect("link");
            assert!(matches!(
                files.create_new("a/neu/y.jsonl", b"eigen\n"),
                Err(FileError::Io(_))
            ));
            assert!(!outside.path().join("y.jsonl").exists());
            // Without a link the folders are created as before.
            assert_eq!(files.create_new("a/frisch/y.jsonl", b"eigen\n"), Ok(true));
        }
        for path in ["", "../x", "a/../../x", "/etc/hosts", "./a"] {
            assert!(
                matches!(files.remove(path), Err(FileError::Io(_))),
                "{path}"
            );
        }
    }

    #[test]
    fn lists_one_folder() {
        let folder = Folder::new("fs-folder");
        let files = FsFiles::new(folder.path());
        files.append("log/a/1.jsonl", b"eins\n").expect("append");
        files.append("log/b.jsonl", b"zwei").expect("append");
        files.append("logbuch.txt", b"x").expect("append");
        files.append("buch.pdf", b"x").expect("append");
        let mut listed = files.list_folder("log/").expect("list folder");
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        let paths: Vec<(&str, u64)> = listed.iter().map(|e| (e.path.as_str(), e.size)).collect();
        assert_eq!(paths, [("log/a/1.jsonl", 5), ("log/b.jsonl", 4)]);
        let nested: Vec<String> = files
            .list_folder("log/a/")
            .expect("nested")
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(nested, ["log/a/1.jsonl"]);
        // A missing folder is empty, not an error, as for a library without logs yet.
        assert_eq!(files.list_folder("fehlt/"), Ok(Vec::new()));
        // A file instead of a folder cannot be walked.
        assert!(matches!(
            files.list_folder("buch.pdf/"),
            Err(FileError::Io(_))
        ));
    }

    #[test]
    fn listed_folders_stay_inside_the_library() {
        let folder = Folder::new("fs-folder-inside");
        let files = FsFiles::new(folder.path());
        files.append("a/b.txt", b"x").expect("append");
        for path in ["", "/", "../", "a/../../", "/etc/", "./a/"] {
            assert!(
                matches!(files.list_folder(path), Err(FileError::Io(_))),
                "{path}"
            );
        }
    }

    /// Has only the required methods, so `list_folder` is the default of the trait.
    struct ListOnly(crate::testing::FakeFiles);

    impl LibraryFiles for ListOnly {
        fn list(&self) -> Result<Vec<FileEntry>, FileError> {
            self.0.list()
        }

        fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
            self.0.read_from(path, offset)
        }

        fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
            self.0.append(path, data)
        }

        fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
            self.0.create_new(path, data)
        }

        fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
            self.0.replace(path, data)
        }

        fn remove(&self, path: &str) -> Result<bool, FileError> {
            self.0.remove(path)
        }

        fn start_download(&self, path: &str) -> Result<(), FileError> {
            self.0.start_download(path)
        }
    }

    #[test]
    fn the_default_filters_the_listing() {
        let files = ListOnly(crate::testing::FakeFiles::default());
        files.0.put("Amiscara Annotate/log/x/2026-11.jsonl", b"a");
        files.0.put("Amiscara Annotate/logbuch", b"b");
        files.0.put("buch.pdf", b"c");
        let listed: Vec<String> = files
            .list_folder(crate::files::LOG_FOLDER)
            .expect("list folder")
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(listed, ["Amiscara Annotate/log/x/2026-11.jsonl"]);
        assert_eq!(files.0.with(|fake| fake.lists), 1);
    }

    #[test]
    fn paths_stay_inside_the_library() {
        let folder = Folder::new("fs-inside");
        let files = FsFiles::new(folder.path());
        for path in ["", "../x", "a/../../x", "/etc/hosts", "./a"] {
            assert!(
                matches!(files.append(path, b"x"), Err(FileError::Io(_))),
                "{path}"
            );
            assert!(
                matches!(files.read_from(path, 0), Err(FileError::Io(_))),
                "{path}"
            );
        }
    }
}
