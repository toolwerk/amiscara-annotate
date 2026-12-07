//! Id of this device, kept in `device.json` in the data folder of the app (data concept,
//! sections 6.1 and 10).
//!
//! The file is excluded from backups; the shell sets that on Apple devices
//! (`isExcludedFromBackup`) with [`DeviceIdentity::path`]. A restored backup or a moved
//! device therefore finds no `device.json` and takes a new id, so it never writes into the
//! log of another device.
//!
//! The file also names the ids this device wrote under before (`earlier`, newest first,
//! #254): only those count as its own when it takes over conflict copies of its logs and
//! deletes compacted states of earlier ids. A device entry in a library, which any member
//! of a shared library can change, does not widen that.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use annotate_model::DeviceId;
use serde_json::Value;
use uuid::Uuid;

/// Name of the file in the data folder of the app.
pub const DEVICE_FILE: &str = "device.json";

/// Format version of `device.json`.
const FORMAT: u64 = 1;

/// Earlier ids `device.json` keeps beside the current one, the newest ones.
pub(crate) const MAX_EARLIER: usize = 15;

/// Error of the device id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceError {
    /// `device.json` comes from a newer version of the app and stays untouched.
    NewerFormat,
    /// Reading or writing the file failed.
    Io(String),
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NewerFormat => {
                f.write_str("device.json comes from a newer version of Amiscara Annotate")
            }
            Self::Io(detail) => write!(f, "device id: {detail}"),
        }
    }
}

impl std::error::Error for DeviceError {}

/// The id of this device. One per app, shared by the stores of all libraries.
#[derive(Debug)]
pub struct DeviceIdentity {
    folder: PathBuf,
    ids: Mutex<Ids>,
}

/// The current id and the ones before it, newest first.
#[derive(Debug, Clone)]
struct Ids {
    current: DeviceId,
    earlier: Vec<DeviceId>,
}

/// What reading `device.json` gave.
enum Loaded {
    Missing,
    Read(Ids),
    /// Not readable as this format: set aside, take a new id.
    Broken,
}

impl DeviceIdentity {
    /// Reads the id from `device.json` in `data_folder`.
    ///
    /// A missing file gets a new id (UUIDv7), written atomically. A file that is no
    /// readable JSON of this format or holds no valid id is renamed to
    /// `device.json.broken-<ms>` and replaced by a new id. Both start without earlier
    /// ids. Of the earlier ids (`earlier`) only valid ones count: an entry that is no id
    /// as the store writes it, the current id or one named before is left out, as is a
    /// field that is no list; the file stays as it is.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NewerFormat`] for a file of a newer format, which stays as it is;
    /// [`DeviceError::Io`] if the file cannot be read, set aside or written.
    pub fn open(data_folder: &Path) -> Result<Self, DeviceError> {
        let path = data_folder.join(DEVICE_FILE);
        let ids = match read(&path)? {
            Loaded::Read(ids) => ids,
            Loaded::Missing => fresh(data_folder)?,
            Loaded::Broken => {
                set_aside(&path)?;
                fresh(data_folder)?
            }
        };
        Ok(Self {
            folder: data_folder.to_owned(),
            ids: Mutex::new(ids),
        })
    }

    /// The current id.
    #[must_use]
    pub fn id(&self) -> DeviceId {
        self.lock().current
    }

    /// The ids of this device: the current one first, then the ones it wrote under
    /// before, newest first, at most 15 of them (#254). Only ids this device
    /// has taken itself ([`Self::renew`]) are in it.
    #[must_use]
    pub fn ids(&self) -> Vec<DeviceId> {
        let ids = self.lock();
        std::iter::once(ids.current)
            .chain(ids.earlier.iter().copied())
            .collect()
    }

    /// Path of `device.json`, for the shell to exclude it from backups.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.folder.join(DEVICE_FILE)
    }

    /// Replaces the id `replaced` by a new one, because this device found lines in its own
    /// log it did not write (data concept, section 6.1).
    ///
    /// The new id is written together with `replaced` in front of the earlier ids, at
    /// most 15 of them ([`Self::ids`]).
    ///
    /// If the id is no longer `replaced`, another store has renewed it already: the current
    /// id is returned and nothing is written. On error the old id and the earlier ids stay.
    ///
    /// # Errors
    ///
    /// [`DeviceError::Io`] if the new id cannot be written.
    pub fn renew(&self, replaced: DeviceId) -> Result<DeviceId, DeviceError> {
        let mut ids = self.lock();
        if ids.current != replaced {
            return Ok(ids.current);
        }
        let mut earlier = vec![replaced];
        earlier.extend(ids.earlier.iter().filter(|id| **id != replaced));
        earlier.truncate(MAX_EARLIER);
        let current = write_new(&self.folder, &earlier)?;
        *ids = Ids { current, earlier };
        Ok(current)
    }

    /// The ids are plain values that a panic cannot leave half written, so a poisoned lock
    /// is taken as it is.
    fn lock(&self) -> MutexGuard<'_, Ids> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn io_error(path: &Path) -> impl Fn(io::Error) -> DeviceError + '_ {
    move |err| DeviceError::Io(format!("{}: {err}", path.display()))
}

/// Reads `device.json` without writing anything.
fn read(path: &Path) -> Result<Loaded, DeviceError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(err) => return Err(io_error(path)(err)),
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(Loaded::Broken);
    };
    match value.get("v").and_then(Value::as_u64) {
        Some(version) if version > FORMAT => return Err(DeviceError::NewerFormat),
        Some(FORMAT) => {}
        _ => return Ok(Loaded::Broken),
    }
    let Some(current) = value
        .get("id")
        .and_then(Value::as_str)
        .and_then(|text| text.parse::<DeviceId>().ok())
    else {
        return Ok(Loaded::Broken);
    };
    let mut earlier: Vec<DeviceId> = Vec::new();
    for text in value
        .get("earlier")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if earlier.len() == MAX_EARLIER {
            break;
        }
        // Only an id as the store writes it, lowercase without `urn:uuid:`.
        let Some(id) = text
            .parse::<DeviceId>()
            .ok()
            .filter(|id| id.to_string() == text)
        else {
            continue;
        };
        if id != current && !earlier.contains(&id) {
            earlier.push(id);
        }
    }
    Ok(Loaded::Read(Ids { current, earlier }))
}

/// A new id without earlier ones, written to `device.json` in `folder`.
fn fresh(folder: &Path) -> Result<Ids, DeviceError> {
    Ok(Ids {
        current: write_new(folder, &[])?,
        earlier: Vec::new(),
    })
}

/// Renames a broken `device.json` to `device.json.broken-<ms>`, so it is not lost.
fn set_aside(path: &Path) -> Result<(), DeviceError> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".broken-{millis}"));
    fs::rename(path, &aside).map_err(io_error(path))
}

/// Writes a new id with the ids before it (`earlier`, left out while empty) to
/// `device.json` in `folder`: temporary file, flushed to the disk, then renamed over the
/// old one.
fn write_new(folder: &Path, earlier: &[DeviceId]) -> Result<DeviceId, DeviceError> {
    let id = DeviceId::from_uuid(Uuid::now_v7());
    let mut value = serde_json::json!({ "v": FORMAT, "id": id.to_string() });
    if let (false, Some(object)) = (earlier.is_empty(), value.as_object_mut()) {
        let list = earlier
            .iter()
            .map(|id| Value::from(id.to_string()))
            .collect();
        object.insert("earlier".into(), Value::Array(list));
    }
    let mut json = value.to_string();
    json.push('\n');
    let target = folder.join(DEVICE_FILE);
    fs::create_dir_all(folder).map_err(io_error(folder))?;
    let temporary = folder.join(format!("{DEVICE_FILE}.tmp-{}", std::process::id()));
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(json.as_bytes())?;
        file.sync_all()
    });
    if let Err(err) = written.and_then(|()| fs::rename(&temporary, &target)) {
        let _ = fs::remove_file(&temporary);
        return Err(io_error(&target)(err));
    }
    sync_folder(folder);
    Ok(id)
}

/// Flushes the entries of `folder`, so a rename survives a power loss. Only possible on
/// Unix; a failure is ignored, the file itself is on the disk already.
fn sync_folder(folder: &Path) {
    #[cfg(unix)]
    {
        let _ = fs::File::open(folder).and_then(|dir| dir.sync_all());
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn a_new_folder_gets_a_uuid_v7() {
        let folder = Folder::new("device-new");
        let identity = DeviceIdentity::open(folder.path()).expect("open");
        let id = identity.id();
        assert_eq!(id.as_uuid().get_version_num(), 7);
        assert_eq!(identity.path(), folder.path().join(DEVICE_FILE));
        let text = fs::read_to_string(identity.path()).expect("device.json");
        assert_eq!(text, format!("{{\"v\":1,\"id\":\"{id}\"}}\n"));
        assert_eq!(folder.names(), [DEVICE_FILE]);
    }

    #[test]
    fn the_id_stays_across_openings() {
        let folder = Folder::new("device-stable");
        let first = DeviceIdentity::open(folder.path()).expect("open");
        let again = DeviceIdentity::open(folder.path()).expect("again");
        assert_eq!(first.id(), again.id());
    }

    #[test]
    fn a_restored_backup_without_device_json_gets_a_new_id() {
        // A backup never holds device.json: after restoring, the data folder has
        // everything but that file.
        let folder = Folder::new("device-restored");
        let before = DeviceIdentity::open(folder.path()).expect("open").id();
        fs::write(folder.path().join("shelf.json"), "{}").expect("other file");
        fs::remove_file(folder.path().join(DEVICE_FILE)).expect("not in the backup");
        let after = DeviceIdentity::open(folder.path()).expect("restored").id();
        assert_ne!(before, after);
    }

    #[test]
    fn a_broken_file_is_set_aside() {
        for content in [
            "kein json",
            r#"{"v":1}"#,
            r#"{"v":1,"id":"urn:uuid:01937b00-0000-7000-8000-00000000000a"}"#,
            r#"{"id":"01937b00-0000-7000-8000-00000000000a"}"#,
        ] {
            let folder = Folder::new("device-broken");
            fs::create_dir_all(folder.path()).expect("folder");
            fs::write(folder.path().join(DEVICE_FILE), content).expect("broken");
            let identity = DeviceIdentity::open(folder.path()).expect("open");
            let names = folder.names();
            assert_eq!(names.len(), 2, "{content}: {names:?}");
            assert!(names[1].starts_with("device.json.broken-"), "{names:?}");
            let aside = fs::read_to_string(folder.path().join(&names[1])).expect("aside");
            assert_eq!(aside, content);
            let reopened = DeviceIdentity::open(folder.path()).expect("reopen");
            assert_eq!(reopened.id(), identity.id());
        }
    }

    #[test]
    fn a_newer_format_stays_untouched() {
        let folder = Folder::new("device-newer");
        fs::create_dir_all(folder.path()).expect("folder");
        let content = r#"{"v":2,"id":"01937b00-0000-7000-8000-00000000000a"}"#;
        fs::write(folder.path().join(DEVICE_FILE), content).expect("newer");
        assert_eq!(
            DeviceIdentity::open(folder.path()).err(),
            Some(DeviceError::NewerFormat)
        );
        assert_eq!(folder.names(), [DEVICE_FILE]);
        assert_eq!(
            fs::read_to_string(folder.path().join(DEVICE_FILE)).expect("read"),
            content
        );
    }

    #[test]
    fn renew_writes_a_new_id_once() {
        let folder = Folder::new("device-renew");
        let identity = DeviceIdentity::open(folder.path()).expect("open");
        let old = identity.id();
        let new = identity.renew(old).expect("renew");
        assert_ne!(old, new);
        assert_eq!(identity.id(), new);
        // A second store that saw the same old id takes over the new one.
        assert_eq!(identity.renew(old), Ok(new));
        let reopened = DeviceIdentity::open(folder.path()).expect("reopen");
        assert_eq!(reopened.id(), new);
        assert_eq!(folder.names(), [DEVICE_FILE]);
    }

    #[test]
    fn renew_keeps_the_earlier_ids_newest_first() {
        let folder = Folder::new("device-earlier");
        let identity = DeviceIdentity::open(folder.path()).expect("open");
        let first = identity.id();
        assert_eq!(identity.ids(), [first]);
        let second = identity.renew(first).expect("renew");
        let third = identity.renew(second).expect("renew again");
        assert_eq!(identity.ids(), [third, second, first]);
        let text = fs::read_to_string(identity.path()).expect("device.json");
        assert_eq!(
            text,
            format!("{{\"v\":1,\"id\":\"{third}\",\"earlier\":[\"{second}\",\"{first}\"]}}\n")
        );
        // After a restart of the app the same ids.
        let reopened = DeviceIdentity::open(folder.path()).expect("reopen");
        assert_eq!(reopened.ids(), [third, second, first]);
    }

    #[test]
    fn at_most_fifteen_earlier_ids_stay() {
        let folder = Folder::new("device-earlier-limit");
        let identity = DeviceIdentity::open(folder.path()).expect("open");
        let mut taken = vec![identity.id()];
        for _ in 0..20 {
            taken.push(identity.renew(identity.id()).expect("renew"));
        }
        taken.reverse();
        let ids = identity.ids();
        assert_eq!(ids.len(), MAX_EARLIER + 1);
        assert_eq!(ids, taken[..=MAX_EARLIER]);
        assert_eq!(
            DeviceIdentity::open(folder.path()).expect("reopen").ids(),
            ids
        );
    }

    #[test]
    fn a_file_with_too_many_earlier_ids_is_read_up_to_the_limit() {
        let folder = Folder::new("device-earlier-too-many");
        fs::create_dir_all(folder.path()).expect("folder");
        let id = |n: u8| format!("01937b00-0000-7000-8000-0000000000{n:02x}");
        let earlier: Vec<String> = (1..=20).map(|n| format!("\"{}\"", id(n))).collect();
        let content = format!(
            r#"{{"v":1,"id":"{}","earlier":[{}]}}"#,
            id(0),
            earlier.join(",")
        );
        fs::write(folder.path().join(DEVICE_FILE), content).expect("file");
        let ids: Vec<String> = DeviceIdentity::open(folder.path())
            .expect("open")
            .ids()
            .iter()
            .map(ToString::to_string)
            .collect();
        let expected: Vec<String> = (0..=15).map(id).collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn a_file_without_earlier_ids_has_only_the_current_one() {
        let folder = Folder::new("device-earlier-none");
        fs::create_dir_all(folder.path()).expect("folder");
        let content = r#"{"v":1,"id":"01937b00-0000-7000-8000-00000000000a"}"#;
        fs::write(folder.path().join(DEVICE_FILE), content).expect("old file");
        let identity = DeviceIdentity::open(folder.path()).expect("open");
        assert_eq!(identity.ids(), [identity.id()]);
    }

    #[test]
    fn invalid_earlier_ids_are_left_out_and_keep_the_id() {
        let current = "01937b00-0000-7000-8000-00000000000a";
        let good = "01937b00-0000-7000-8000-00000000000b";
        let other = "01937b00-0000-7000-8000-00000000000c";
        for (earlier, expected) in [
            (
                format!(
                    r#"[1,"{}","urn:uuid:{other}","kaputt","{current}","{good}",null,"{good}","{other}"]"#,
                    good.to_uppercase()
                ),
                vec![good, other],
            ),
            (format!(r#"{{"a":"{good}"}}"#), vec![]),
            ("\"kaputt\"".to_owned(), vec![]),
            ("null".to_owned(), vec![]),
        ] {
            let folder = Folder::new("device-earlier-invalid");
            fs::create_dir_all(folder.path()).expect("folder");
            let content = format!(r#"{{"v":1,"id":"{current}","earlier":{earlier}}}"#);
            fs::write(folder.path().join(DEVICE_FILE), &content).expect("file");
            let identity = DeviceIdentity::open(folder.path()).expect("open");
            let ids: Vec<String> = identity.ids().iter().map(ToString::to_string).collect();
            let mut wanted = vec![current];
            wanted.extend(expected);
            assert_eq!(ids, wanted, "{earlier}");
            // Nothing set aside, the file unchanged.
            assert_eq!(folder.names(), [DEVICE_FILE], "{earlier}");
            assert_eq!(
                fs::read_to_string(folder.path().join(DEVICE_FILE)).expect("read"),
                content
            );
        }
    }

    #[test]
    fn a_failed_renew_keeps_the_old_id() {
        let folder = Folder::new("device-renew-fails");
        let identity = DeviceIdentity::open(folder.path()).expect("open");
        let old = identity.id();
        // A file where the folder was: nothing can be written there.
        fs::remove_dir_all(folder.path()).expect("remove");
        fs::write(folder.path(), "kein Ordner").expect("file");
        assert!(matches!(identity.renew(old), Err(DeviceError::Io(_))));
        assert_eq!(identity.id(), old);
        assert_eq!(identity.ids(), [old]);
        fs::remove_file(folder.path()).expect("cleanup");
    }
}
