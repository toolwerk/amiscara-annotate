//! Sync check (data concept 6.6, #36): which devices write in the library, when each was
//! last active, how far its logs are read, and which of them have gone silent.
//!
//! [`LibraryStore::sync_status`] lists `devices/` and `log/` once each and joins them with
//! what the local state has read of every log. It writes nothing; only an evicted device
//! entry is asked for. The rules are described in `docs/store.md`, "Sync-Prüfung".

use std::collections::{BTreeMap, BTreeSet};

use annotate_model::DeviceId;

use super::LibraryStore;
use crate::clock::{DAY_MS, days_of, month_name};
use crate::files::{DEVICES_FOLDER, FileError, FileState, LOG_FOLDER};
use crate::library::{LIBRARY_FILE, entry_file, exists, library_copies};
use crate::log::{DeviceEntry, LogKind, MAX_AHEAD_MS, StoreError, log_file, month_key};
use crate::state::{KnownLog, QuarantineEntry};

/// Days without activity after which another device counts as silent: the app points out
/// that its changes do not arrive (data concept 6.6).
pub const SILENT_DAYS: u64 = 7;

/// Days without activity after which a device counts as retired and no longer gets a
/// hint, as for deleting old logs (data concept, section 7).
pub const RETIRED_DAYS: u64 = 180;

/// What the entry of a device in `devices/` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    /// Read: platform and the day it was last active are known.
    Ok,
    /// The device has logs but no entry.
    Missing,
    /// The entry is not on this device; its download has been asked for.
    Evicted,
    /// The entry cannot be read or is no entry.
    Unreadable,
}

/// Changes of a device that are missing between two of its month files: the later file
/// starts with a higher number than the one after the last line of the earlier file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogGap {
    /// Month of the earlier file, `yyyy-mm`.
    pub after: String,
    /// Month of the later file, `yyyy-mm`.
    pub before: String,
}

/// One device of the library as the sync check sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceStatus {
    pub device: DeviceId,
    /// The id this device writes under.
    pub this: bool,
    pub entry: EntryState,
    /// From the entry: `macos`, `ios`, `windows`, `linux`, `android` or what a newer
    /// version writes.
    pub platform: Option<String>,
    /// From the entry: the day in UTC the device was last active, `yyyy-mm-dd`.
    pub active: Option<String>,
    /// Whole days from `active` to today in UTC.
    pub inactive_days: Option<u64>,
    /// Largest time of the lines read from its logs, milliseconds since 1970.
    pub latest_ms: Option<u64>,
    /// Size of its logs on this device in bytes; an evicted log counts 0.
    pub bytes: u64,
    /// Its logs: month files and conflict copies.
    pub logs: usize,
    /// Its logs that are not on this device yet.
    pub evicted: usize,
    /// Its logs whose reading waits for a line that may still be in transfer.
    pub waiting: usize,
    /// Changes missing between two of its month files.
    pub gaps: Vec<LogGap>,
    /// Another device whose entry is between [`SILENT_DAYS`] and [`RETIRED_DAYS`] old, that
    /// has not taken a new id and of which no line of the last [`SILENT_DAYS`] days was
    /// read: the app shows a hint (data concept 6.6).
    pub silent: bool,
}

/// What [`LibraryStore::sync_status`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatus {
    /// This device first, then by the day last active, latest first.
    pub devices: Vec<DeviceStatus>,
    /// The lines in quarantine, latest first ([`LibraryStore::quarantine`]).
    pub quarantine: Vec<QuarantineEntry>,
    /// The newer format version of `library.json` if the library is open read-only
    /// ([`LibraryStore::newer_format`], #158).
    pub newer_format: Option<u64>,
    /// `library.json` is not in the library, not even evicted (#193): the library has no
    /// id on this device yet. The store does not create one by itself while devices have
    /// written in the companion folder; the user may ([`crate::library::create_library_files`]).
    pub library_missing: bool,
    /// Names of the conflict copies of `library.json` in the companion folder
    /// ([`crate::library::library_copies`]), empty if it cannot be listed.
    pub library_copies: Vec<String>,
    /// Why the daily backup failed in the last pass that tried to write it (#255), `None`
    /// after one that wrote it or found it current ([`LibraryStore::backup_error`]).
    pub backup_error: Option<String>,
}

/// What a device has in `log/`, as listed and as read.
#[derive(Default)]
struct Logs {
    bytes: u64,
    count: usize,
    evicted: usize,
    waiting: usize,
    latest: Option<u64>,
    /// Month files: month, whether local, read to the end and not waiting, and what is
    /// read of them.
    months: Vec<((u64, u64), bool, Option<KnownLog>)>,
    /// Numbers of the conflict copies, first and last.
    copies: Vec<(u64, u64)>,
}

impl Logs {
    /// Pairs of month files with missing numbers between them that no copy holds.
    fn gaps(&mut self) -> Vec<LogGap> {
        self.months.sort_by_key(|(month, _, _)| *month);
        let mut gaps = Vec::new();
        for pair in self.months.windows(2) {
            let [(month, settled, earlier), (next, _, later)] = pair else {
                continue;
            };
            let (Some(last), Some(first)) = (
                earlier.as_ref().and_then(|known| known.last_seq),
                later.as_ref().and_then(|known| known.first_seq),
            ) else {
                continue;
            };
            let missing = last.saturating_add(1)..first;
            if !*settled || missing.is_empty() {
                continue;
            }
            let held = self
                .copies
                .iter()
                .any(|(from, to)| *from <= missing.start && *to >= first - 1);
            if !held {
                gaps.push(LogGap {
                    after: month_name(*month),
                    before: month_name(*next),
                });
            }
        }
        gaps
    }
}

impl LibraryStore {
    /// The devices of this library and the lines in quarantine, for the view "Sync"
    /// (#36, `docs/store.md`, "Sync-Prüfung").
    ///
    /// Lists `devices/` and `log/` once each. A device is every one with an entry or a
    /// log; one that another entry names as `replaces` is left out unless it was active
    /// in the last [`SILENT_DAYS`] days. An evicted entry is asked for. Writes nothing.
    ///
    /// Reads the format version of `library.json` again first, as [`LibraryStore::refresh`]
    /// does: a newer one makes the library read-only at once ([`SyncStatus::newer_format`]).
    ///
    /// # Errors
    ///
    /// The error of listing a folder, [`StoreError::Cache`] if the local state fails.
    pub fn sync_status(&self) -> Result<SyncStatus, StoreError> {
        self.log.check_format();
        let now = self.clock.now_ms();
        let today = now / DAY_MS;
        let this = self.log.device()?;

        let mut entries: BTreeMap<DeviceId, (EntryState, Option<DeviceEntry>)> = BTreeMap::new();
        for file in self.files.list_folder(DEVICES_FOLDER)? {
            let Some(device) = entry_file(&file.path) else {
                continue;
            };
            let read = if file.state == FileState::Local {
                self.files.read_from(&file.path, 0)
            } else {
                Err(FileError::NotDownloaded)
            };
            let entry = match read {
                Ok(bytes) => match DeviceEntry::parse(&bytes) {
                    Some(entry) => (EntryState::Ok, Some(entry)),
                    None => (EntryState::Unreadable, None),
                },
                // Gone since the listing.
                Err(FileError::NotFound) => continue,
                Err(FileError::NotDownloaded) => {
                    // Asked for again on every look; the view is opened rarely.
                    let _ = self.files.start_download(&file.path);
                    (EntryState::Evicted, None)
                }
                Err(FileError::Io(_)) => (EntryState::Unreadable, None),
            };
            entries.insert(device, entry);
        }

        let listed = self.files.list_folder(LOG_FOLDER)?;
        let known: BTreeMap<String, KnownLog> = self
            .lock()?
            .log_positions()?
            .into_iter()
            .map(|known| (known.path.clone(), known))
            .collect();
        let mut logs: BTreeMap<DeviceId, Logs> = BTreeMap::new();
        for file in listed {
            let Some((device, kind)) = log_file(&file.path) else {
                continue;
            };
            let read = known.get(&file.path).cloned();
            let local = file.state == FileState::Local;
            // A pass may be reading the file between two blocks: its last number is not the
            // last one of the file yet.
            let read_through = read.as_ref().is_some_and(|known| known.offset >= file.size);
            let waiting = read.as_ref().is_some_and(|known| {
                known
                    .waiting_since
                    .is_some_and(|since| now < since.saturating_add(MAX_AHEAD_MS))
            });
            let of = logs.entry(device).or_default();
            of.count += 1;
            of.bytes += if local { file.size } else { 0 };
            of.evicted += usize::from(!local);
            of.waiting += usize::from(waiting);
            of.latest = of.latest.max(read.as_ref().and_then(|known| known.latest));
            match kind {
                LogKind::Month => {
                    let name = file.path.rsplit('/').next().unwrap_or_default();
                    if let Some(month) = month_key(name) {
                        of.months
                            .push((month, local && read_through && !waiting, read));
                    }
                }
                LogKind::Copy => {
                    if let Some((first, last)) = read
                        .as_ref()
                        .and_then(|known| Some((known.first_seq?, known.last_seq?)))
                    {
                        of.copies.push((first, last));
                    }
                }
            }
        }

        // Ids another device names as the one it wrote under before.
        let replaced: BTreeSet<DeviceId> = entries
            .iter()
            .filter_map(|(device, (_, entry))| {
                entry
                    .as_ref()
                    .and_then(|entry| entry.replaces)
                    .filter(|old| old != device)
            })
            .collect();

        let ids: BTreeSet<DeviceId> = entries
            .keys()
            .chain(logs.keys())
            .copied()
            .chain([this])
            .collect();
        let mut devices = Vec::new();
        for device in ids {
            let (state, entry) = entries
                .remove(&device)
                .unwrap_or((EntryState::Missing, None));
            let mut of = logs.remove(&device).unwrap_or_default();
            let active = entry.as_ref().map(|entry| entry.active.clone());
            let inactive_days = active
                .as_deref()
                .and_then(days_of)
                .map(|day| today.saturating_sub(day));
            let recent = inactive_days.is_some_and(|days| days < SILENT_DAYS);
            let is_this = device == this;
            let superseded = replaced.contains(&device);
            if superseded && !recent && !is_this {
                continue;
            }
            // Lines of the last days show that it delivers, even if its entry is old (an
            // entry that cannot be written, an app before #36).
            let delivers = of
                .latest
                .is_some_and(|ms| today.saturating_sub(ms / DAY_MS) < SILENT_DAYS);
            let silent = !is_this
                && state == EntryState::Ok
                && !superseded
                && !delivers
                && inactive_days.is_some_and(|days| (SILENT_DAYS..RETIRED_DAYS).contains(&days));
            devices.push(DeviceStatus {
                device,
                this: is_this,
                entry: state,
                platform: entry.map(|entry| entry.platform),
                active,
                inactive_days,
                latest_ms: of.latest,
                bytes: of.bytes,
                logs: of.count,
                evicted: of.evicted,
                waiting: of.waiting,
                gaps: of.gaps(),
                silent,
            });
        }
        devices.sort_by(|a, b| {
            b.this
                .cmp(&a.this)
                .then_with(|| b.active.cmp(&a.active))
                .then_with(|| a.device.cmp(&b.device))
        });
        let quarantine = self.lock()?.quarantine()?;
        Ok(SyncStatus {
            devices,
            quarantine,
            newer_format: self.newer_format(),
            library_missing: exists(&*self.files, LIBRARY_FILE) == Ok(false),
            library_copies: library_copies(&*self.files).unwrap_or_default(),
            backup_error: self.backup_error(),
        })
    }
}

#[cfg(test)]
mod tests;
