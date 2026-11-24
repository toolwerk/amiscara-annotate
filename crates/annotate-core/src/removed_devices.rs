//! Devices the user removed from the view "Sync": `removed-devices.json` in the data folder
//! of the app (data concept, sections 6.6 and 10; #36).
//!
//! Removing a device holds only on this device, and only until the device delivers
//! something again: the file notes the day the removed device was last active, and a
//! later day in its entry brings it back. Removing for every device would need a new kind
//! of log line. The file has its own file next to `settings.toml`, because the tools
//! write `settings.toml` whole from what they read at the start (#50).
//!
//! `{"v":1,"removed":[{"library","device","active"}]}`, written atomically; a file that
//! cannot be read is set aside as `removed-devices.json.broken-<ms>`, one of a newer
//! version is read as far as it is known and never written.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::errorlog::replace;

/// Name of the file in the data folder of the app.
pub const REMOVED_DEVICES_FILE: &str = "removed-devices.json";

/// Format version of the file.
const FORMAT: u64 = 1;

/// One removed device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedDevice {
    /// Id of the library (`library.json`).
    pub library: String,
    /// Id of the device.
    pub device: String,
    /// The day it was last active when it was removed, `yyyy-mm-dd`; empty without entry.
    pub active: String,
}

/// What the file holds.
enum Loaded {
    Read(Vec<RemovedDevice>),
    /// A newer version: what is known of it, never written.
    Newer(Vec<RemovedDevice>),
}

/// The removed devices of this device. One for the app, shared by every library.
#[derive(Debug)]
pub struct RemovedDevices {
    path: PathBuf,
    /// Held from reading to writing, so two libraries never write at once.
    lock: Mutex<()>,
}

impl RemovedDevices {
    /// The file in `data_folder`, the data folder of the app. Creates nothing yet.
    #[must_use]
    pub fn new(data_folder: &Path) -> Self {
        Self {
            path: data_folder.join(REMOVED_DEVICES_FILE),
            lock: Mutex::new(()),
        }
    }

    /// The devices removed in `library`.
    ///
    /// # Errors
    ///
    /// The error of reading the file or of setting a broken one aside.
    pub fn of(&self, library: &str) -> Result<Vec<RemovedDevice>, String> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let (Loaded::Read(all) | Loaded::Newer(all)) = self.load()?;
        Ok(all
            .into_iter()
            .filter(|removed| removed.library == library)
            .collect())
    }

    /// Notes `device` of `library` as removed while it was last active on `active`.
    ///
    /// # Errors
    ///
    /// The error of reading or writing the file; a file of a newer version is not
    /// written.
    pub fn remove(&self, library: &str, device: &str, active: &str) -> Result<(), String> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Loaded::Read(mut all) = self.load()? else {
            return Err(format!(
                "{REMOVED_DEVICES_FILE} comes from a newer version of the app"
            ));
        };
        all.retain(|removed| !(removed.library == library && removed.device == device));
        all.push(RemovedDevice {
            library: library.to_owned(),
            device: device.to_owned(),
            active: active.to_owned(),
        });
        let list: Vec<Value> = all
            .iter()
            .map(|removed| {
                json!({
                    "library": removed.library,
                    "device": removed.device,
                    "active": removed.active,
                })
            })
            .collect();
        let mut text = serde_json::to_vec_pretty(&json!({ "v": FORMAT, "removed": list }))
            .map_err(|err| err.to_string())?;
        text.push(b'\n');
        replace(&self.path, &text).map_err(|err| format!("{REMOVED_DEVICES_FILE}: {err}"))
    }

    fn load(&self) -> Result<Loaded, String> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Ok(Loaded::Read(Vec::new()));
            }
            Err(err) => return Err(format!("{REMOVED_DEVICES_FILE}: {err}")),
        };
        let value: Option<Value> = serde_json::from_slice(&bytes).ok();
        let version = value
            .as_ref()
            .and_then(|value| value.get("v"))
            .and_then(Value::as_u64);
        let list = value
            .as_ref()
            .and_then(|value| value.get("removed"))
            .and_then(Value::as_array)
            .and_then(|list| list.iter().map(removed_of).collect::<Option<Vec<_>>>());
        match (version, list) {
            (Some(FORMAT), Some(list)) => Ok(Loaded::Read(list)),
            (Some(version), list) if version > FORMAT => {
                Ok(Loaded::Newer(list.unwrap_or_default()))
            }
            _ => {
                self.set_aside()?;
                Ok(Loaded::Read(Vec::new()))
            }
        }
    }

    fn set_aside(&self) -> Result<(), String> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        let mut aside = self.path.as_os_str().to_owned();
        aside.push(format!(".broken-{millis}"));
        fs::rename(&self.path, &aside).map_err(|err| format!("{REMOVED_DEVICES_FILE}: {err}"))
    }
}

fn removed_of(value: &Value) -> Option<RemovedDevice> {
    let text = |key: &str| value.get(key)?.as_str().map(str::to_owned);
    Some(RemovedDevice {
        library: text("library")?,
        device: text("device")?,
        active: text("active")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempFolder;

    const LIB: &str = "01937b00-0000-7000-8000-0000000000aa";
    const OTHER: &str = "01937b00-0000-7000-8000-0000000000bb";
    const DEVICE: &str = "01937b00-0000-7000-8000-000000000001";

    #[test]
    fn removed_devices_are_kept_per_library() {
        let folder = TempFolder::new("removed");
        let removed = RemovedDevices::new(folder.path());
        assert_eq!(removed.of(LIB), Ok(Vec::new()));
        removed.remove(LIB, DEVICE, "2026-11-01").expect("remove");
        removed.remove(OTHER, DEVICE, "").expect("remove");
        // Removing again keeps one entry with the new day.
        removed.remove(LIB, DEVICE, "2026-11-10").expect("again");
        assert_eq!(
            removed.of(LIB),
            Ok(vec![RemovedDevice {
                library: LIB.into(),
                device: DEVICE.into(),
                active: "2026-11-10".into(),
            }])
        );
        assert_eq!(removed.of(OTHER).map(|list| list.len()), Ok(1));
        let reopened = RemovedDevices::new(folder.path());
        assert_eq!(reopened.of(LIB).map(|list| list.len()), Ok(1));
        assert_eq!(folder.names(), [REMOVED_DEVICES_FILE]);
    }

    #[test]
    fn a_broken_file_is_set_aside_and_a_newer_one_only_read() {
        let folder = TempFolder::new("removed-broken");
        let removed = RemovedDevices::new(folder.path());
        fs::create_dir_all(folder.path()).expect("folder");
        fs::write(folder.path().join(REMOVED_DEVICES_FILE), "kaputt").expect("write");
        assert_eq!(removed.of(LIB), Ok(Vec::new()));
        let names = folder.names();
        assert_eq!(names.len(), 1);
        assert!(
            names[0].starts_with("removed-devices.json.broken-"),
            "{names:?}"
        );

        let newer = format!(
            "{{\"v\":2,\"removed\":[{{\"library\":\"{LIB}\",\"device\":\"{DEVICE}\",\"active\":\"2026-11-01\",\"why\":\"x\"}}]}}"
        );
        fs::write(folder.path().join(REMOVED_DEVICES_FILE), &newer).expect("write");
        assert_eq!(removed.of(LIB).map(|list| list.len()), Ok(1));
        assert!(removed.remove(LIB, DEVICE, "2026-11-02").is_err());
        assert_eq!(
            fs::read_to_string(folder.path().join(REMOVED_DEVICES_FILE)).expect("read"),
            newer
        );
    }
}
