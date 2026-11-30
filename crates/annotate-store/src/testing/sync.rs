//! A sync service in memory for several devices (#34): a cloud with the versions it has
//! held and one copy of the library per device, with transfers that the test delivers
//! late, in any order and in pieces.
//!
//! The service changes files the way real services do: it evicts files, brings back an
//! older version of a file from its history, writes a download from the front to the back
//! and makes conflict copies. It never throws bytes away: if two versions of a file meet and neither is the
//! start of the other, both stay, one of them as a conflict copy
//! `<name> (Konflikt <device>-<n>).<ending>` in the same folder.
//!
//! A file that a device deletes ([`LibraryFiles::remove`], #186) goes from the cloud only
//! if the cloud still has the version the device deleted; otherwise the version of the
//! cloud comes back. Another device loses the file when the deletion comes down, unless it
//! changed the file: then its version goes up again. A whole file counts as
//! unchanged as long as the device has not written it itself since.
//!
//! A file that a device writes whole ([`LibraryFiles::replace`], such as its entry in
//! `devices/`) is a file of one writer: the service takes the newer version of that device
//! over the older one and brings it to the others whole, as real services do with a file
//! changed on one device only.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::files::{FileEntry, FileError, FileState, LibraryFiles};

/// What a transfer does when it arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The version of the device goes to the cloud.
    Upload,
    /// The version of the cloud goes to the device.
    Download,
    /// An older version of the cloud comes back to the device, over a newer one.
    Revert,
    /// The deletion of the device goes to the cloud.
    Remove,
    /// The deletion of the cloud goes to the device.
    Vanish,
}

#[derive(Debug, Clone)]
struct Transfer {
    device: usize,
    path: String,
    kind: Kind,
    /// The version as it was when the transfer started.
    snapshot: Vec<u8>,
    /// Bytes of a download that are on the device already.
    delivered: usize,
    /// An upload of a file the device has written whole: the version it wrote.
    replace: Option<u64>,
}

#[derive(Debug, Default, Clone)]
struct Replica {
    files: BTreeMap<String, (Vec<u8>, FileState)>,
    online: bool,
    /// Files this device has written whole and not uploaded since, with their version.
    pending: BTreeMap<String, u64>,
    /// Files this device has deleted and whose deletion has not gone up yet, with the
    /// version it deleted (an evicted file stands for the version of the cloud).
    removed: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Default)]
struct World {
    cloud: BTreeMap<String, Vec<u8>>,
    /// Every version the cloud has held, per path, oldest first.
    history: BTreeMap<String, Vec<Vec<u8>>>,
    devices: Vec<Replica>,
    transfers: Vec<Transfer>,
    /// Number of the last conflict copy.
    copies: u64,
    /// Files some device has written whole, with the version the cloud holds (0 before
    /// the first upload): one writer, the newer version wins, also if an older upload
    /// arrives later.
    whole: BTreeMap<String, u64>,
    /// The last version handed out for a whole file.
    versions: u64,
    /// Files a deletion took from the cloud, with the version it took.
    deleted: BTreeMap<String, Vec<u8>>,
}

/// Whether `start` is the start of `bytes` and shorter.
fn proper_start(start: &[u8], bytes: &[u8]) -> bool {
    start.len() < bytes.len() && bytes.starts_with(start)
}

impl World {
    /// Puts a version into the cloud and its history.
    fn put(&mut self, path: String, bytes: Vec<u8>) {
        self.history
            .entry(path.clone())
            .or_default()
            .push(bytes.clone());
        self.cloud.insert(path, bytes);
    }

    /// Path of a new conflict copy of `path`, made on `device`.
    fn copy_path(&mut self, path: &str, device: usize) -> String {
        self.copies += 1;
        let (folder, name) = path.rsplit_once('/').map_or(("", path), |(f, n)| (f, n));
        let (stem, ending) = name.rsplit_once('.').map_or((name, ""), |(s, e)| (s, e));
        let name = if ending.is_empty() {
            format!("{stem} (Konflikt {device}-{})", self.copies)
        } else {
            format!("{stem} (Konflikt {device}-{}).{ending}", self.copies)
        };
        if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        }
    }

    fn upload(&mut self, transfer: &Transfer) {
        let snapshot = &transfer.snapshot;
        if let Some(&held) = self.whole.get(&transfer.path) {
            // Only a version the device wrote itself goes up, and only over an older one;
            // any other copy is older.
            if let Some(version) = transfer.replace
                && version > held
            {
                self.put(transfer.path.clone(), snapshot.clone());
                self.whole.insert(transfer.path.clone(), version);
                let replica = &mut self.devices[transfer.device];
                if replica.pending.get(&transfer.path) == Some(&version) {
                    replica.pending.remove(&transfer.path);
                }
            }
            return;
        }
        match self.cloud.get(&transfer.path) {
            None => self.put(transfer.path.clone(), snapshot.clone()),
            Some(cloud) if snapshot.starts_with(cloud) => {
                self.put(transfer.path.clone(), snapshot.clone());
            }
            // An older version than the cloud has: nothing new in it.
            Some(cloud) if cloud.starts_with(snapshot) => {}
            Some(_) => {
                let copy = self.copy_path(&transfer.path, transfer.device);
                self.put(copy, snapshot.clone());
            }
        }
    }

    /// Delivers `piece` more bytes of a download or revert than the device has. Returns
    /// whether it is done.
    fn download(&mut self, transfer: &mut Transfer, piece: usize) -> bool {
        let device = transfer.device;
        let path = transfer.path.clone();
        if !self.cloud.contains_key(&path) && self.deleted.contains_key(&path) {
            // Deleted in the meantime: nothing comes down any more.
            return true;
        }
        if self.whole.contains_key(&path) {
            // A whole file comes whole, unless the device has a newer one of its own.
            if !self.devices[device].pending.contains_key(&path) {
                let bytes = if transfer.kind == Kind::Revert {
                    transfer.snapshot.clone()
                } else {
                    self.cloud.get(&path).cloned().unwrap_or_default()
                };
                self.devices[device]
                    .files
                    .insert(path, (bytes, FileState::Local));
            }
            return true;
        }
        let current = self.devices[device].files.get(&path).cloned();
        // A new or local file is written from the front to the back, an evicted one
        // arrives whole and as the cloud has it now.
        let piecewise = current
            .as_ref()
            .is_none_or(|(_, state)| *state == FileState::Local);
        if !piecewise && let Some(cloud) = self.cloud.get(&path) {
            transfer.snapshot.clone_from(cloud);
        }
        let snapshot = transfer.snapshot.clone();
        if let Some((bytes, state)) = &current
            && *state == FileState::Local
        {
            if transfer.kind == Kind::Download && proper_start(&snapshot, bytes) {
                // The device has more than this version: nothing to bring.
                return true;
            }
            if !snapshot.starts_with(bytes) {
                // Both versions stay: the one on the device as a conflict copy.
                let copy = self.copy_path(&path, device);
                self.devices[device]
                    .files
                    .insert(copy, (bytes.clone(), FileState::Local));
                self.devices[device].files.remove(&path);
            }
        }
        let have = self.devices[device]
            .files
            .get(&path)
            .filter(|(_, state)| *state == FileState::Local)
            .map_or(0, |(bytes, _)| bytes.len());
        let upto = have.max(transfer.delivered).saturating_add(piece);
        let end = if piecewise && upto < snapshot.len() {
            upto
        } else {
            snapshot.len()
        };
        self.devices[device]
            .files
            .insert(path, (snapshot[..end].to_vec(), FileState::Local));
        transfer.delivered = end;
        end == snapshot.len()
    }

    fn deliver(&mut self, index: usize, piece: usize) {
        let mut transfer = self.transfers.remove(index);
        let done = match transfer.kind {
            Kind::Upload => {
                self.upload(&transfer);
                true
            }
            Kind::Download => self.download(&mut transfer, piece.max(1)),
            Kind::Revert => self.download(&mut transfer, usize::MAX),
            Kind::Remove => {
                self.remove(&transfer);
                true
            }
            Kind::Vanish => {
                self.vanish(&transfer);
                true
            }
        };
        if !done {
            self.transfers.insert(index, transfer);
        }
    }

    /// A deletion arrives in the cloud: the file goes only if the cloud still has the
    /// version the device deleted.
    fn remove(&mut self, transfer: &Transfer) {
        let replica = &mut self.devices[transfer.device];
        if replica.removed.get(&transfer.path) == Some(&transfer.snapshot) {
            replica.removed.remove(&transfer.path);
        }
        if self.cloud.get(&transfer.path) == Some(&transfer.snapshot) {
            self.cloud.remove(&transfer.path);
            self.deleted
                .insert(transfer.path.clone(), transfer.snapshot.clone());
        }
    }

    /// Whether the file at `path` on `device` is one the cloud deleted and the device has
    /// not changed: evicted, the deleted version or a start of it, or of a whole file any
    /// version the device has not written itself since (an older one).
    fn gone(&self, device: usize, path: &str) -> bool {
        if self.cloud.contains_key(path) {
            return false;
        }
        let Some(deleted) = self.deleted.get(path) else {
            return false;
        };
        if self.whole.contains_key(path) {
            return self.devices[device].files.contains_key(path)
                && !self.devices[device].pending.contains_key(path);
        }
        self.devices[device]
            .files
            .get(path)
            .is_some_and(|(bytes, state)| *state != FileState::Local || deleted.starts_with(bytes))
    }

    /// A deletion of the cloud arrives on a device: the file goes unless it changed.
    fn vanish(&mut self, transfer: &Transfer) {
        if self.gone(transfer.device, &transfer.path) {
            let replica = &mut self.devices[transfer.device];
            replica.files.remove(&transfer.path);
            replica.pending.remove(&transfer.path);
        }
    }

    /// Whether `device` deleted the file of the cloud at `path` and that deletion has
    /// not gone up yet: then the file does not come down again.
    fn deleting(&self, device: usize, path: &str) -> bool {
        self.devices[device].removed.get(path) == self.cloud.get(path)
    }

    fn start(&mut self, device: usize, path: &str, kind: Kind, snapshot: Vec<u8>) {
        let replace = (kind == Kind::Upload)
            .then(|| self.devices[device].pending.get(path).copied())
            .flatten();
        self.transfers.push(Transfer {
            device,
            path: path.to_owned(),
            kind,
            snapshot,
            delivered: 0,
            replace,
        });
    }

    /// Whether `path` on `device` is a whole file that holds nothing new for the cloud.
    fn stale(&self, device: usize, path: &str) -> bool {
        self.whole.contains_key(path) && !self.devices[device].pending.contains_key(path)
    }

    /// Asks for the download of an evicted file.
    fn request(&mut self, device: usize, path: &str) {
        let Some((_, state)) = self.devices[device].files.get_mut(path) else {
            return;
        };
        if *state == FileState::Local {
            return;
        }
        *state = FileState::Downloading;
        if let Some(cloud) = self.cloud.get(path).cloned() {
            self.start(device, path, Kind::Download, cloud);
        }
    }

    /// Whether every device has every file of the cloud as it is there, and nothing more.
    fn even(&self) -> bool {
        self.transfers.is_empty()
            && self.devices.iter().all(|replica| {
                replica.removed.is_empty()
                    && replica.files.len() == self.cloud.len()
                    && replica.files.iter().all(|(path, (bytes, state))| {
                        *state == FileState::Local && self.cloud.get(path) == Some(bytes)
                    })
            })
    }
}

/// The cloud and the devices, shared by the files of every device.
#[derive(Clone, Default)]
pub(crate) struct SyncWorld(Arc<Mutex<World>>);

impl SyncWorld {
    /// A world with `devices` devices, all online.
    pub(crate) fn new(devices: usize) -> Self {
        let world = World {
            devices: vec![
                Replica {
                    files: BTreeMap::new(),
                    online: true,
                    pending: BTreeMap::new(),
                    removed: BTreeMap::new(),
                };
                devices
            ],
            ..World::default()
        };
        Self(Arc::new(Mutex::new(world)))
    }

    fn lock(&self) -> MutexGuard<'_, World> {
        self.0.lock().expect("sync world lock")
    }

    /// The files of one device.
    pub(crate) fn files(&self, device: usize) -> DeviceFiles {
        DeviceFiles {
            world: self.clone(),
            device,
        }
    }

    pub(crate) fn set_online(&self, device: usize, online: bool) {
        self.lock().devices[device].online = online;
    }

    /// Starts the upload of a file of `device` that differs from the cloud, the
    /// `pick`-th of them.
    pub(crate) fn upload(&self, device: usize, pick: usize) {
        let mut world = self.lock();
        if !world.devices[device].online {
            return;
        }
        let replica = &world.devices[device];
        let candidates: Vec<(String, Vec<u8>, Kind)> = replica
            .files
            .iter()
            .filter(|(path, (bytes, state))| {
                *state == FileState::Local
                    && world.cloud.get(*path) != Some(bytes)
                    && !world.stale(device, path)
                    && !world.gone(device, path)
            })
            .map(|(path, (bytes, _))| (path.clone(), bytes.clone(), Kind::Upload))
            .chain(
                replica
                    .removed
                    .iter()
                    .map(|(path, bytes)| (path.clone(), bytes.clone(), Kind::Remove)),
            )
            .collect();
        if let Some((path, bytes, kind)) = pick_one(&candidates, pick) {
            world.start(device, &path, kind, bytes);
        }
    }

    /// Starts the download of a file of the cloud that differs on `device`, the `pick`-th
    /// of them.
    pub(crate) fn download(&self, device: usize, pick: usize) {
        let mut world = self.lock();
        if !world.devices[device].online {
            return;
        }
        let replica = &world.devices[device];
        let candidates: Vec<(String, Vec<u8>, Kind)> = world
            .cloud
            .iter()
            .filter(|(path, bytes)| {
                replica
                    .files
                    .get(*path)
                    .is_none_or(|(local, state)| *state == FileState::Local && local != *bytes)
                    && !world.deleting(device, path)
            })
            .map(|(path, bytes)| (path.clone(), bytes.clone(), Kind::Download))
            .chain(
                replica
                    .files
                    .keys()
                    .filter(|path| world.gone(device, path))
                    .map(|path| (path.clone(), Vec::new(), Kind::Vanish)),
            )
            .collect();
        if let Some((path, bytes, kind)) = pick_one(&candidates, pick) {
            world.start(device, &path, kind, bytes);
        }
    }

    /// Starts bringing back a version from the history of the cloud over a file of
    /// `device` that has more, the `pick`-th of them: an own file whose changes are not
    /// uploaded yet, or any file the cloud held in a shorter version before.
    pub(crate) fn revert(&self, device: usize, pick: usize) {
        let mut world = self.lock();
        if !world.devices[device].online {
            return;
        }
        let candidates: Vec<(String, Vec<u8>)> = world.devices[device]
            .files
            .iter()
            .filter(|(_, (_, state))| *state == FileState::Local)
            .flat_map(|(path, (bytes, _))| {
                world
                    .history
                    .get(path)
                    .into_iter()
                    .flatten()
                    .filter(|older| proper_start(older, bytes))
                    .map(|older| (path.clone(), older.clone()))
            })
            .collect();
        if let Some((path, bytes)) = pick_one(&candidates, pick) {
            world.start(device, &path, Kind::Revert, bytes);
        }
    }

    /// Evicts a file of `device` that is the same as in the cloud, the `pick`-th of them. A
    /// whole file the device wrote and has not uploaded stays, even with the same bytes:
    /// a service evicts no file with a change of its own.
    pub(crate) fn evict(&self, device: usize, pick: usize) {
        let mut world = self.lock();
        let replica = &world.devices[device];
        let candidates: Vec<String> = replica
            .files
            .iter()
            .filter(|(path, (bytes, state))| {
                *state == FileState::Local
                    && world.cloud.get(*path) == Some(bytes)
                    && !replica.pending.contains_key(*path)
            })
            .map(|(path, _)| path.clone())
            .collect();
        if let Some(path) = pick_one(&candidates, pick)
            && let Some(file) = world.devices[device].files.get_mut(&path)
        {
            *file = (Vec::new(), FileState::NotDownloaded);
        }
    }

    /// Delivers `piece` bytes of the `pick`-th open transfer of a device that is online;
    /// uploads and reverts arrive whole.
    pub(crate) fn deliver(&self, pick: usize, piece: usize) {
        let mut world = self.lock();
        let open: Vec<usize> = world
            .transfers
            .iter()
            .enumerate()
            .filter(|(_, transfer)| world.devices[transfer.device].online)
            .map(|(index, _)| index)
            .collect();
        if let Some(index) = pick_one(&open, pick) {
            world.deliver(index, piece);
        }
    }

    /// Brings every device online and syncs until every device has the files of the
    /// cloud: open transfers arrive whole, evicted files are fetched, a file with more on
    /// the device goes up, any other difference comes down (a different version on the
    /// device becomes a conflict copy and goes up in the next round).
    ///
    /// # Panics
    ///
    /// If the devices are not even after 50 rounds.
    pub(crate) fn settle(&self) {
        let mut world = self.lock();
        for replica in &mut world.devices {
            replica.online = true;
        }
        for _ in 0..50 {
            while !world.transfers.is_empty() {
                world.deliver(0, usize::MAX);
            }
            if world.even() {
                return;
            }
            for device in 0..world.devices.len() {
                let files: Vec<(String, Vec<u8>, FileState)> = world.devices[device]
                    .files
                    .iter()
                    .map(|(path, (bytes, state))| (path.clone(), bytes.clone(), *state))
                    .collect();
                let removed: Vec<(String, Vec<u8>)> = world.devices[device]
                    .removed
                    .iter()
                    .map(|(path, bytes)| (path.clone(), bytes.clone()))
                    .collect();
                for (path, bytes) in removed {
                    world.start(device, &path, Kind::Remove, bytes);
                }
                for (path, bytes, state) in files {
                    let cloud = world.cloud.get(&path).cloned();
                    if world.gone(device, &path) {
                        world.start(device, &path, Kind::Vanish, Vec::new());
                    } else if state != FileState::Local {
                        world.request(device, &path);
                    } else if world.whole.contains_key(&path) {
                        if world.devices[device].pending.contains_key(&path) {
                            world.start(device, &path, Kind::Upload, bytes);
                        } else if let Some(cloud) = cloud
                            && cloud != bytes
                        {
                            world.start(device, &path, Kind::Download, cloud);
                        }
                    } else if cloud
                        .as_ref()
                        .is_none_or(|cloud| proper_start(cloud, &bytes))
                    {
                        world.start(device, &path, Kind::Upload, bytes);
                    } else if let Some(cloud) = cloud
                        && cloud != bytes
                    {
                        world.start(device, &path, Kind::Download, cloud);
                    }
                }
                let missing: Vec<(String, Vec<u8>)> = world
                    .cloud
                    .iter()
                    .filter(|(path, _)| {
                        !world.devices[device].files.contains_key(*path)
                            && !world.deleting(device, path)
                    })
                    .map(|(path, bytes)| (path.clone(), bytes.clone()))
                    .collect();
                for (path, bytes) in missing {
                    world.start(device, &path, Kind::Download, bytes);
                }
            }
        }
        panic!("the devices are not even after 50 rounds");
    }

    /// The files of the cloud below `prefix`.
    pub(crate) fn cloud(&self, prefix: &str) -> BTreeMap<String, Vec<u8>> {
        self.lock()
            .cloud
            .iter()
            .filter(|(path, _)| path.starts_with(prefix))
            .map(|(path, bytes)| (path.clone(), bytes.clone()))
            .collect()
    }

    /// Whether every device has the files of the cloud and no transfer is open.
    pub(crate) fn even(&self) -> bool {
        self.lock().even()
    }

    /// The whole world as text, to compare two moments.
    pub(crate) fn fingerprint(&self) -> String {
        let world = self.lock();
        format!(
            "{:?} {:?} {}",
            world.cloud,
            world
                .devices
                .iter()
                .map(|replica| &replica.files)
                .collect::<Vec<_>>(),
            world.transfers.len()
        )
    }
}

/// The `pick`-th candidate, counted round, `None` without candidates.
fn pick_one<T: Clone>(candidates: &[T], pick: usize) -> Option<T> {
    (!candidates.is_empty()).then(|| candidates[pick % candidates.len()].clone())
}

/// The files of one device in a [`SyncWorld`], as the store sees them.
pub(crate) struct DeviceFiles {
    world: SyncWorld,
    device: usize,
}

impl LibraryFiles for DeviceFiles {
    fn list(&self) -> Result<Vec<FileEntry>, FileError> {
        let world = self.world.lock();
        Ok(world.devices[self.device]
            .files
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
            .collect())
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        let world = self.world.lock();
        let (bytes, state) = world.devices[self.device]
            .files
            .get(path)
            .ok_or(FileError::NotFound)?;
        if *state != FileState::Local {
            return Err(FileError::NotDownloaded);
        }
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        Ok(bytes[start..].to_vec())
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        let mut world = self.world.lock();
        let file = world.devices[self.device]
            .files
            .entry(path.to_owned())
            .or_insert_with(|| (Vec::new(), FileState::Local));
        if file.1 != FileState::Local {
            return Err(FileError::NotDownloaded);
        }
        file.0.extend_from_slice(data);
        world.devices[self.device].removed.remove(path);
        Ok(())
    }

    /// Looks only at the copy of the device: what lies in the cloud and has not come down
    /// yet does not count, as with a real sync service.
    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        let mut world = self.world.lock();
        let replica = &mut world.devices[self.device];
        if replica.files.contains_key(path) {
            return Ok(false);
        }
        replica
            .files
            .insert(path.to_owned(), (data.to_vec(), FileState::Local));
        replica.removed.remove(path);
        Ok(true)
    }

    /// A new version of the device, the newer one wins in the cloud.
    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        let mut world = self.world.lock();
        world.whole.entry(path.to_owned()).or_insert(0);
        world.versions += 1;
        let version = world.versions;
        let replica = &mut world.devices[self.device];
        replica
            .files
            .insert(path.to_owned(), (data.to_vec(), FileState::Local));
        replica.pending.insert(path.to_owned(), version);
        replica.removed.remove(path);
        Ok(())
    }

    /// Deletes on the device; the deletion goes up with the next upload.
    fn remove(&self, path: &str) -> Result<bool, FileError> {
        let mut world = self.world.lock();
        let cloud = world.cloud.get(path).cloned();
        let replica = &mut world.devices[self.device];
        let Some((bytes, state)) = replica.files.remove(path) else {
            return Ok(false);
        };
        replica.pending.remove(path);
        // A placeholder stands for the version of the cloud.
        let deleted = if state == FileState::Local {
            bytes
        } else {
            cloud.unwrap_or_default()
        };
        replica.removed.insert(path.to_owned(), deleted);
        Ok(true)
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        self.world.lock().request(self.device, path);
        Ok(())
    }
}
