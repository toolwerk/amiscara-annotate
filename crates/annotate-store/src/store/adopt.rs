//! Conflict copies of the own log (#186, data concept 6.5, `docs/store.md`, "Eigene
//! Konfliktkopien").
//!
//! A sync service that brings back an older version of the own log often keeps the newer
//! one as a conflict copy beside it. The store reads such a copy like any log, but not
//! every service hands it to the other devices, and it would lie there for good. So the
//! device takes over the lines of a copy in its own folders that no other file of the
//! folder holds: it writes them unchanged into a new file `adopted-<checksum>.jsonl` in the
//! same folder, which every device reads like a copy, and deletes the copy only once each
//! of its readable lines stands in another file of the folder. Its own folders are the one
//! of the id it writes under and those of its earlier ids (`replaces`, #188).
//!
//! Once the own compacted state lies on the device, the compacted states of the earlier
//! ids are deleted as well: a new device would otherwise try an outdated one.

use std::collections::HashSet;

use annotate_model::document::hex;
use annotate_model::{DeviceId, Hlc};
use sha2::{Digest, Sha256};

use super::LibraryStore;
use crate::files::{FileError, FileState, LOG_FOLDER};
use crate::log::{DeviceEntry, LogKind, StoreError, device_entry_path, log_file};
use crate::snapshot::{STATE_FOLDER, state_path};
use crate::state::{checked, decode};

/// Start of the name of a file of taken over lines.
const ADOPTED_PREFIX: &str = "adopted-";

/// Hex digits of the checksum in the name of a file of taken over lines.
const ADOPTED_DIGITS: usize = 16;

/// At most this many ids of this device count as its own, the current one included.
const MAX_IDS: usize = 16;

/// Whether `name` is the name of a file of taken over lines,
/// `adopted-<16 lowercase hex digits>.jsonl`.
pub(super) fn is_adopted(name: &str) -> bool {
    name.strip_prefix(ADOPTED_PREFIX)
        .and_then(|rest| rest.strip_suffix(".jsonl"))
        .is_some_and(|digits| {
            digits.len() == ADOPTED_DIGITS
                && digits
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

/// Path of the file that takes over `lines` in the folder `prefix` (ending in `/`).
fn adopted_path(prefix: &str, lines: &[u8]) -> String {
    let digest = hex(&Sha256::digest(lines));
    format!(
        "{prefix}{ADOPTED_PREFIX}{}.jsonl",
        &digest[..ADOPTED_DIGITS]
    )
}

/// The lines a folder holds: times of the lines that can be read, bytes of every line
/// with a right checksum (lines of a newer version have no time this app can read).
#[derive(Default)]
struct Held {
    times: HashSet<Hlc>,
    lines: HashSet<Vec<u8>>,
}

impl Held {
    /// The whole lines of `bytes` with a right checksum, each with its time if it can be
    /// read. A piece at the end without a line end is left out.
    fn checked_lines(bytes: &[u8]) -> impl Iterator<Item = (&[u8], Option<Hlc>)> {
        bytes
            .split_inclusive(|byte| *byte == b'\n')
            .filter_map(|line| line.strip_suffix(b"\n"))
            .filter_map(|raw| {
                let decoded = decode(raw);
                checked(&decoded).then(|| (raw, decoded.ok().map(|line| line.hlc)))
            })
    }

    fn add(&mut self, bytes: &[u8]) {
        for (raw, time) in Self::checked_lines(bytes) {
            self.insert(raw, time);
        }
    }

    fn insert(&mut self, raw: &[u8], time: Option<Hlc>) {
        if let Some(time) = time {
            self.times.insert(time);
        }
        self.lines.insert(raw.to_vec());
    }

    /// Whether the folder holds the line: by its time, without one by its bytes.
    fn holds(&self, raw: &[u8], time: Option<Hlc>) -> bool {
        time.map_or_else(
            || self.lines.contains(raw),
            |time| self.times.contains(&time),
        )
    }
}

impl LibraryStore {
    /// The ids of this device, the one it writes under first, then the earlier ones as
    /// the device entries name them (`replaces`), at most [`MAX_IDS`]. The first link
    /// falls back to what the own logs know, while the entry of the current id cannot be
    /// read; the chain ends at an entry that cannot be read and at an id named before.
    pub(crate) fn own_ids(&self) -> Result<Vec<DeviceId>, StoreError> {
        let current = self.log.device()?;
        let known = self.log.replaces()?;
        let mut ids = vec![current];
        let mut at = current;
        while ids.len() < MAX_IDS {
            let named = match self.files.read_from(&device_entry_path(at), 0) {
                Ok(bytes) => DeviceEntry::parse(&bytes).and_then(|entry| entry.replaces),
                Err(_) => None,
            };
            let next = if at == current {
                named.or(known)
            } else {
                named
            };
            match next {
                Some(id) if !ids.contains(&id) => {
                    ids.push(id);
                    at = id;
                }
                _ => break,
            }
        }
        if let Some(known) = known
            && !ids.contains(&known)
            && ids.len() < MAX_IDS
        {
            ids.push(known);
        }
        Ok(ids)
    }

    /// Takes over the conflict copies in the log folders of `ids` (#186): the copies
    /// deleted, and the first error. A folder in which a file is not on the device waits
    /// (its download is asked for), as does a copy whose lines could not be written; a
    /// failure leaves out that copy, or the folder if it cannot be listed or read.
    pub(crate) fn adopt_copies(&self, ids: &[DeviceId]) -> (Vec<String>, Option<StoreError>) {
        let mut removed = Vec::new();
        let mut first = None;
        for id in ids {
            if let Err(err) = self.adopt_folder(*id, &mut removed) {
                first.get_or_insert(err);
            }
        }
        (removed, first)
    }

    fn adopt_folder(&self, device: DeviceId, removed: &mut Vec<String>) -> Result<(), StoreError> {
        let prefix = format!("{LOG_FOLDER}{device}/");
        // The whole folder of the logs, not the one of the device: no listing follows a
        // symbolic link to a folder there, so a link `log/<id>` that points elsewhere
        // yields no files to delete.
        let mut entries: Vec<_> = self
            .files
            .list_folder(LOG_FOLDER)?
            .into_iter()
            .filter(|entry| {
                entry.path.starts_with(&prefix)
                    && log_file(&entry.path).is_some_and(|(id, _)| id == device)
            })
            .collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let is_copy = |path: &str| {
            log_file(path) == Some((device, LogKind::Copy))
                && !path.strip_prefix(&prefix).is_some_and(is_adopted)
        };
        if !entries.iter().any(|entry| is_copy(&entry.path)) {
            return Ok(());
        }
        // Without every file of the folder on the device, a line may seem missing that is
        // there: the folder waits for the download.
        let evicted: Vec<&str> = entries
            .iter()
            .filter(|entry| entry.state != FileState::Local)
            .map(|entry| entry.path.as_str())
            .collect();
        if !evicted.is_empty() {
            for path in evicted {
                let _ = self.files.start_download(path);
            }
            return Ok(());
        }
        let mut held = Held::default();
        let mut copies = Vec::new();
        for entry in entries {
            if is_copy(&entry.path) {
                copies.push(entry.path);
                continue;
            }
            match self.files.read_from(&entry.path, 0) {
                Ok(bytes) => held.add(&bytes),
                // Gone since the listing: what it held may be missing now.
                Err(FileError::NotFound) => return Ok(()),
                Err(FileError::NotDownloaded) => {
                    let _ = self.files.start_download(&entry.path);
                    return Ok(());
                }
                Err(err) => return Err(err.into()),
            }
        }
        let mut first = None;
        for copy in copies {
            match self.adopt_log_copy(&prefix, &copy, &mut held) {
                Ok(true) => removed.push(copy),
                Ok(false) => {}
                Err(err) => {
                    first.get_or_insert(err);
                }
            }
        }
        first.map_or(Ok(()), Err)
    }

    /// Takes over one copy: writes its lines that `held` lacks into a file of taken over
    /// lines and deletes the copy once that file holds exactly them. Returns whether the
    /// copy was deleted.
    fn adopt_log_copy(
        &self,
        prefix: &str,
        copy: &str,
        held: &mut Held,
    ) -> Result<bool, StoreError> {
        let bytes = match self.files.read_from(copy, 0) {
            Ok(bytes) => bytes,
            Err(FileError::NotFound) => return Ok(false),
            Err(FileError::NotDownloaded) => {
                let _ = self.files.start_download(copy);
                return Ok(false);
            }
            Err(err) => return Err(err.into()),
        };
        let mut missing = Vec::new();
        let mut taken = Held::default();
        for (raw, time) in Held::checked_lines(&bytes) {
            if held.holds(raw, time) || taken.holds(raw, time) {
                continue;
            }
            taken.insert(raw, time);
            missing.extend_from_slice(raw);
            missing.push(b'\n');
        }
        if !missing.is_empty() {
            let path = adopted_path(prefix, &missing);
            self.files.create_new(&path, &missing)?;
            let mut written = self.files.read_from(&path, 0)?;
            if written.len() < missing.len() && missing.starts_with(&written) {
                // An earlier pass was cut off before the first whole line, so this pass
                // has the same lines and the same name: the file gets its rest. Cut off
                // later, its whole lines count as held, and the rest has a name of its own.
                self.files.append(&path, &missing[written.len()..])?;
                written = self.files.read_from(&path, 0)?;
            }
            held.add(&written);
            if written != missing {
                return Err(StoreError::File(FileError::Io(format!(
                    "{path} holds other lines than {copy}"
                ))));
            }
        }
        Ok(self.files.remove(copy)?)
    }

    /// Deletes the compacted states of the earlier ids in `ids` (the first is the current
    /// one), evicted ones included, but only while the own one lies on the device: a new
    /// device then has a state of this device to start from.
    pub(crate) fn remove_old_states(&self, ids: &[DeviceId]) -> Result<(), StoreError> {
        let Some((current, earlier)) = ids.split_first() else {
            return Ok(());
        };
        let entries = self.files.list_folder(STATE_FOLDER)?;
        let own = state_path(*current);
        let own_local = entries
            .iter()
            .any(|entry| entry.path == own && entry.state == FileState::Local && entry.size > 0);
        if !own_local {
            return Ok(());
        }
        let mut first = None;
        for id in earlier {
            let path = state_path(*id);
            if entries.iter().any(|entry| entry.path == path)
                && let Err(err) = self.files.remove(&path)
            {
                first.get_or_insert(StoreError::from(err));
            }
        }
        first.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests;
