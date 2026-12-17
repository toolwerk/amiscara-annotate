//! The daily backup of the own log lines and bringing lost ones back (#58, data concept,
//! section 10, `docs/store.md`, "Sicherung der eigenen Logzeilen").
//!
//! The backup of the merged state (#39, `store/backup.rs`) helps when the whole companion
//! folder is lost. When only a log of this device is lost, every device still shows its
//! changes from its local state, but no file of the library holds them any more: the next
//! rebuild of the local states loses them everywhere. So each device keeps a copy of the
//! lines of its own logs once a day beside the backup of the state, and brings lines that
//! are missing in the library back unchanged, with their old number and time, as a file
//! `adopted-<checksum>.jsonl` in the same device folder, as for a conflict copy taken over
//! (#186): nothing newer is overwritten, and every device reads them like any log.
//!
//! The file is JSON Lines compressed with zstd, `backup/<yyyy-mm-dd>/<library>.logs.jsonl.zst`:
//!
//! - a header `{"v":1,"library","device","ids":[…],"written","cache"}`, `ids` the ids this
//!   device writes and wrote under ([`LibraryStore::own_ids`]), `cache` the key of the
//!   local state it was written beside,
//! - per log a line `{"file":"<path in the library>","lines":<n>}`, followed by its `n`
//!   whole lines with a right checksum, byte for byte,
//! - an end line `{"end":<lines between header and end>,"sha256":"<hex of every byte before>"}`.
//!
//! Backed up are the month files and the files of taken over lines in the folders of the
//! own ids, no conflict copies: their lines are taken over into such a file anyway.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};

use annotate_model::DeviceId;
use annotate_model::document::hex;
use ruzstd::decoding::StreamingDecoder;
use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::LibraryStore;
use super::adopt::{Held, is_adopted};
use crate::backup::{
    MAX_BACKUP_BYTES, is_library_id, list_log_backups, log_backup_path, prune_logs, write_file,
};
use crate::clock::date_of;
use crate::files::{FileError, FileState, LOG_FOLDER};
use crate::log::{LogKind, StoreError, log_file};
use crate::snapshot::{MAX_STATE_LINE, MAX_WINDOW, UNPACK_BASE, UNPACK_RATIO};
use crate::state::{checked, decode};

/// Format version of the backup of the own log lines, `v` in its header.
pub const LOG_BACKUP_FORMAT: u64 = 1;

const FILE_START: &str = "{\"file\":";
const END_START: &str = "{\"end\":";

/// The header, the first line.
#[derive(Debug, Serialize, Deserialize)]
struct Header {
    v: u64,
    /// Id of the library as in `library.json`.
    library: String,
    device: DeviceId,
    /// The ids of the device, the current one first.
    ids: Vec<DeviceId>,
    /// Wall clock of the writer, milliseconds.
    written: u64,
    /// Key of the local state the backup was written beside ([`LibraryStore::state_key`]):
    /// two libraries with the same id on this device have their own local states, so the
    /// daily pass brings lines back only into the library the backup is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache: Option<String>,
}

/// The line before the lines of one log.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileHead {
    file: String,
    lines: u64,
}

/// The end line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct End {
    end: u64,
    sha256: String,
}

/// What bringing back the own log lines did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoredLines {
    /// The files of taken over lines written, each with its number of lines.
    pub files: Vec<(String, usize)>,
    /// Logs of the own folders that were not on the device or could not be read: their
    /// download is asked for, and nothing was written into their folder.
    pub waiting: Vec<String>,
    /// Own folders that hold another line under a number of the backup: they are not the
    /// logs the backup was taken of, and nothing was written into them.
    pub foreign: Vec<String>,
}

impl RestoredLines {
    /// Lines brought back.
    #[must_use]
    pub fn lines(&self) -> usize {
        self.files.iter().map(|(_, lines)| lines).sum()
    }
}

/// What a device folder holds: its lines, and the bytes of each readable number.
type HeldFolder = (Held, HashMap<u64, Vec<u8>>);

/// A backup read whole: the ids of its header and the lines per log.
struct LogBackup {
    cache: Option<String>,
    files: Vec<(DeviceId, String, Vec<Vec<u8>>)>,
}

/// The device of a log that goes into the backup: a month file or a file of taken over
/// lines; `None` for conflict copies and anything else.
fn backed_up(path: &str) -> Option<DeviceId> {
    let (device, kind) = log_file(path)?;
    let name = path.strip_prefix(LOG_FOLDER)?.split_once('/')?.1;
    match kind {
        LogKind::Month => Some(device),
        LogKind::Copy => is_adopted(name).then_some(device),
    }
}

fn unusable(detail: impl std::fmt::Display) -> StoreError {
    StoreError::Backup(format!("backup of the own logs: {detail}"))
}

fn json(value: &impl Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(unusable)
}

/// The next line without its line end, in `buf` with it; `None` at the end of the file.
fn next_line<'a, R: Read>(
    reader: &mut BufReader<std::io::Take<R>>,
    buf: &'a mut Vec<u8>,
) -> Result<Option<&'a [u8]>, StoreError> {
    buf.clear();
    let read = reader
        .by_ref()
        .take(MAX_STATE_LINE + 1)
        .read_until(b'\n', buf)
        .map_err(|err| unusable(format!("zstd: {err}")))?;
    if read == 0 {
        if reader.get_ref().limit() == 0 {
            return Err(unusable("unpacks to too many bytes"));
        }
        return Ok(None);
    }
    match buf.split_last() {
        Some((b'\n', line)) => Ok(Some(line)),
        _ if read as u64 > MAX_STATE_LINE => Err(unusable("line too long")),
        _ => Err(unusable("last line without line end")),
    }
}

/// Reads a backup of the own log lines whole and checks every rule of the format: size,
/// unpacked size, header, every log in a folder of an id of the header and a month file
/// or file of taken over lines, every line with a right checksum, count and checksum of
/// the end line, nothing after it.
fn read_log_backup(bytes: &[u8]) -> Result<LogBackup, StoreError> {
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err(unusable(format!(
            "{} bytes, larger than {MAX_BACKUP_BYTES}",
            bytes.len()
        )));
    }
    let decoder = StreamingDecoder::new_with_max_window_size(bytes, MAX_WINDOW)
        .map_err(|err| unusable(format!("zstd: {err}")))?;
    let limit = UNPACK_BASE.saturating_add((bytes.len() as u64).saturating_mul(UNPACK_RATIO));
    let mut reader = BufReader::new(decoder.take(limit));
    let mut hash = Sha256::new();
    let mut buf = Vec::new();
    let header: Header = match next_line(&mut reader, &mut buf)? {
        Some(line) => {
            serde_json::from_slice(line).map_err(|err| unusable(format!("header: {err}")))?
        }
        None => return Err(unusable("empty")),
    };
    hash.update(&buf);
    if header.v != LOG_BACKUP_FORMAT {
        return Err(unusable(format!("format version {}", header.v)));
    }
    let mut backup = LogBackup {
        cache: header.cache.clone(),
        files: Vec::new(),
    };
    let mut count = 0_u64;
    loop {
        let Some(line) = next_line(&mut reader, &mut buf)? else {
            return Err(unusable("no end line"));
        };
        if line.starts_with(END_START.as_bytes()) {
            let end: End =
                serde_json::from_slice(line).map_err(|err| unusable(format!("end: {err}")))?;
            if end.end != count || end.sha256 != hex(&hash.finalize()) {
                return Err(unusable("count or checksum does not match"));
            }
            if next_line(&mut reader, &mut buf)?.is_some() {
                return Err(unusable("lines after the end"));
            }
            return Ok(backup);
        }
        if !line.starts_with(FILE_START.as_bytes()) {
            return Err(unusable("line of an unknown kind"));
        }
        let head: FileHead =
            serde_json::from_slice(line).map_err(|err| unusable(format!("file: {err}")))?;
        hash.update(&buf);
        count += 1;
        let device = backed_up(&head.file)
            .filter(|device| header.ids.contains(device))
            .ok_or_else(|| unusable("a log that is not one of the own ids"))?;
        let mut lines = Vec::new();
        for _ in 0..head.lines {
            let Some(line) = next_line(&mut reader, &mut buf)? else {
                return Err(unusable("fewer lines than named"));
            };
            if !checked(&decode(line)) {
                return Err(unusable("a line with a wrong checksum"));
            }
            lines.push(line.to_vec());
            hash.update(&buf);
            count += 1;
        }
        backup.files.push((device, head.file, lines));
    }
}

impl LibraryStore {
    /// Writes the backup of the own log lines of today into the folder of the backups, once
    /// a day, under the same conditions as the backup of the merged state (a folder, an id
    /// of the library that is a UUID, a log read); a file of today that is there already
    /// is kept. Then only the latest of the library stay ([`crate::BACKUP_KEEP`]). Waits
    /// (`false`, the day not done) while an own log is not on the device; its download is
    /// asked for. Returns whether it wrote.
    pub(super) fn write_log_backup(&self) -> Result<bool, StoreError> {
        let Some(dir) = self.backups.as_deref() else {
            return Ok(false);
        };
        let device = self.log.device()?;
        let now = self.clock.now_ms();
        let today = date_of(now);
        if self.log_backup_done(&today) {
            return Ok(false);
        }
        let Some(library) = self.backup_library(true)? else {
            return Ok(false);
        };
        let backup = |err: std::io::Error| StoreError::Backup(err.to_string());
        let path = log_backup_path(dir, &today, &library);
        if path.try_exists().map_err(backup)? {
            prune_logs(dir, &library).map_err(backup)?;
            self.set_log_backup_day(&today);
            return Ok(false);
        }
        let ids = self.own_ids()?;
        let mut entries: Vec<_> = self
            .files
            .list_folder(LOG_FOLDER)?
            .into_iter()
            .filter_map(|entry| {
                let device = backed_up(&entry.path)?;
                let rank = ids.iter().position(|id| *id == device)?;
                Some((rank, entry))
            })
            .collect();
        entries.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.path.cmp(&y.path)));
        let evicted: Vec<&str> = entries
            .iter()
            .filter(|(_, entry)| entry.state != FileState::Local)
            .map(|(_, entry)| entry.path.as_str())
            .collect();
        if !evicted.is_empty() {
            for path in evicted {
                let _ = self.files.start_download(path);
            }
            return Ok(false);
        }
        let header = Header {
            v: LOG_BACKUP_FORMAT,
            library: library.clone(),
            device,
            ids,
            written: now,
            cache: Some(self.state_key()?),
        };
        let mut text = json(&header)?.into_bytes();
        text.push(b'\n');
        let mut count = 0_u64;
        for (_, entry) in entries {
            let bytes = match self.files.read_from(&entry.path, 0) {
                Ok(bytes) => bytes,
                // Gone since the listing: nothing of it to keep.
                Err(FileError::NotFound) => continue,
                Err(FileError::NotDownloaded) => {
                    let _ = self.files.start_download(&entry.path);
                    return Ok(false);
                }
                Err(err) => return Err(err.into()),
            };
            let lines: Vec<&[u8]> = Held::checked_lines(&bytes).map(|(raw, _)| raw).collect();
            if lines.is_empty() {
                continue;
            }
            let head = FileHead {
                file: entry.path,
                lines: lines.len() as u64,
            };
            text.extend_from_slice(json(&head)?.as_bytes());
            text.push(b'\n');
            for line in &lines {
                text.extend_from_slice(line);
                text.push(b'\n');
            }
            count += 1 + head.lines;
        }
        let end = End {
            end: count,
            sha256: hex(&Sha256::digest(&text)),
        };
        text.extend_from_slice(json(&end)?.as_bytes());
        text.push(b'\n');
        let bytes = compress_to_vec(text.as_slice(), CompressionLevel::Fastest);
        write_file(&path, &bytes).map_err(backup)?;
        prune_logs(dir, &library).map_err(backup)?;
        self.set_log_backup_day(&today);
        Ok(true)
    }

    /// Brings the lines of the backup of the own logs `bytes` back that no file of their
    /// device folder holds any more (by number, a line this app cannot read by its
    /// bytes): unchanged, with their old number and time, in the order of the backup, as
    /// one new file of taken over lines per folder (`adopted-<checksum>.jsonl`, as in
    /// #186). Only folders of ids this device writes or wrote under count
    /// ([`Self::own_ids`], as its `device.json` names them), whatever the header names. A
    /// folder in which a file is not on the device waits (its download is asked for,
    /// [`RestoredLines::waiting`]); one that holds another line with the same number is no
    /// log this backup was taken of (a copied library with the same id) and
    /// stays as it is ([`RestoredLines::foreign`]). Lines of the current id with a number
    /// above the last own line make the store take a new id at once
    /// ([`crate::log::LogStore::verify`]), so it never writes such a number twice. A
    /// second call writes nothing.
    ///
    /// The file is read and checked whole before anything is written. Which library it
    /// is of does not count: the caller chooses it.
    ///
    /// # Errors
    ///
    /// [`StoreError::ReadOnly`] for a library open read-only, [`StoreError::Unreachable`]
    /// without the companion folder, [`StoreError::Backup`] for a file that breaks a rule
    /// of the format, before anything is written; the errors of listing, reading and
    /// writing, which stop at the first one (what was written stays).
    pub fn restore_log_lines(&self, bytes: &[u8]) -> Result<RestoredLines, StoreError> {
        let mut restored = RestoredLines::default();
        self.bring_back(bytes, false, &mut restored)?;
        Ok(restored)
    }

    /// [`Self::restore_log_lines`] into `restored`, which keeps what was written when an
    /// error stops it. With `same`, as in the daily pass, nothing is brought back from a
    /// backup written beside another local state ([`Self::state_key`]): it is of another
    /// library with the same id, as a copied one.
    fn bring_back(
        &self,
        bytes: &[u8],
        same: bool,
        restored: &mut RestoredLines,
    ) -> Result<(), StoreError> {
        if let Some(newer) = self.newer_format() {
            return Err(StoreError::ReadOnly(newer));
        }
        let backup = read_log_backup(bytes)?;
        if same && backup.cache.as_deref() != Some(self.state_key()?.as_str()) {
            return Ok(());
        }
        self.log.reachable()?;
        let own = self.own_ids()?;
        let mut devices: Vec<DeviceId> = Vec::new();
        for (device, _, _) in &backup.files {
            if own.contains(device) && !devices.contains(device) {
                devices.push(*device);
            }
        }
        for device in devices {
            let prefix = format!("{LOG_FOLDER}{device}/");
            let Some((mut held, seqs)) = self.held_lines(device, &prefix, &mut restored.waiting)?
            else {
                continue;
            };
            let mut missing = Vec::new();
            let mut taken = Held::default();
            let mut lines = 0;
            let mut top: Option<u64> = None;
            let mut foreign = false;
            'files: for (_, _, raws) in backup.files.iter().filter(|(id, _, _)| *id == device) {
                for raw in raws {
                    let decoded = decode(raw);
                    let time = decoded.as_ref().ok().map(|line| line.hlc);
                    if let Ok(line) = &decoded {
                        // A number of one log stands for one line, byte for byte: the
                        // same number with other bytes is another log.
                        match seqs.get(&line.seq) {
                            Some(bytes) if bytes.as_slice() == *raw => continue,
                            Some(_) => {
                                foreign = true;
                                break 'files;
                            }
                            None => {}
                        }
                    } else if held.holds(raw, time) {
                        continue;
                    }
                    if taken.holds(raw, time) {
                        continue;
                    }
                    if let Ok(line) = &decoded {
                        top = top.max(Some(line.seq));
                    }
                    taken.insert(raw, time);
                    missing.extend_from_slice(raw);
                    missing.push(b'\n');
                    lines += 1;
                }
            }
            if foreign {
                restored.foreign.push(prefix);
                continue;
            }
            if missing.is_empty() {
                continue;
            }
            // Numbers of the current id above its last line: a new id first, so no append
            // in between takes one of them.
            if device == self.log.device()? {
                self.log.verify(device, top)?;
            }
            let path =
                self.write_adopted(&prefix, &missing, &mut held, "the backup of the own logs")?;
            restored.files.push((path, lines));
        }
        Ok(())
    }

    /// Key of the local state of this store: the first 16 hex digits of the SHA-256 of
    /// its path. The app gives every library it lists a cache folder of its own.
    fn state_key(&self) -> Result<String, StoreError> {
        let path = self.lock()?.path().to_string_lossy().into_owned();
        Ok(hex(&Sha256::digest(path.as_bytes()))[..16].to_owned())
    }

    /// The lines every file in the log folder of `device` holds, conflict copies included,
    /// and the bytes of each readable number; `None` if a file is not on the device or went
    /// away since the listing (named in `waiting`, a download asked for).
    fn held_lines(
        &self,
        device: DeviceId,
        prefix: &str,
        waiting: &mut Vec<String>,
    ) -> Result<Option<HeldFolder>, StoreError> {
        // The whole folder of the logs, as for conflict copies: no listing follows a
        // symbolic link to a folder there.
        let entries: Vec<_> = self
            .files
            .list_folder(LOG_FOLDER)?
            .into_iter()
            .filter(|entry| {
                entry.path.starts_with(prefix)
                    && log_file(&entry.path).is_some_and(|(id, _)| id == device)
            })
            .collect();
        let mut held = Held::default();
        let mut seqs = HashMap::new();
        let mut wait = false;
        for entry in entries {
            if entry.state != FileState::Local {
                let _ = self.files.start_download(&entry.path);
                waiting.push(entry.path);
                wait = true;
                continue;
            }
            match self.files.read_from(&entry.path, 0) {
                Ok(bytes) => {
                    held.add(&bytes);
                    for (raw, _) in Held::checked_lines(&bytes) {
                        if let Ok(line) = decode(raw) {
                            seqs.insert(line.seq, raw.to_vec());
                        }
                    }
                }
                Err(FileError::NotFound) => {
                    waiting.push(entry.path);
                    wait = true;
                }
                Err(FileError::NotDownloaded) => {
                    let _ = self.files.start_download(&entry.path);
                    waiting.push(entry.path);
                    wait = true;
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok((!wait).then_some((held, seqs)))
    }

    /// Brings back lost own log lines from the latest usable backup of the own logs of
    /// this library (#58), once a day in [`Self::refresh`] and only from a backup written
    /// beside this local state ([`Self::bring_back`]); then writes the backup of today, so
    /// it holds them. An unusable backup is passed over for the one before and named in
    /// the error, as is a folder that holds other lines under the same numbers; today's
    /// backup is written then anyway. While an own folder waits, or bringing back fails
    /// otherwise (writing, reading), nothing more happens and the next pass tries again:
    /// a backup of today without the lost lines would hide them, and without new backups
    /// the older ones stay. Once the lines are back, the next passes of the day only try
    /// to write the backup of today again, if that failed.
    pub(super) fn back_up_logs(&self) -> (RestoredLines, Option<StoreError>) {
        let mut restored = RestoredLines::default();
        let Some(dir) = self.backups.as_deref() else {
            return (restored, None);
        };
        let today = date_of(self.clock.now_ms());
        if self.log_backup_done(&today) {
            return (restored, None);
        }
        let mut error = None;
        if !self.log_restore_done(&today) {
            // Without the logs table: a library whose only log was lost has none left.
            let library = match self.backup_library(false) {
                Ok(Some(library)) => library,
                Ok(None) => return (restored, None),
                Err(err) => return (restored, Some(err)),
            };
            let entries = match list_log_backups(dir) {
                Ok(entries) => entries,
                Err(err) => return (restored, Some(StoreError::Backup(err.to_string()))),
            };
            for entry in entries.into_iter().filter(|entry| entry.library == library) {
                let bytes = match read_limited(&entry.path) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        error.get_or_insert(err);
                        continue;
                    }
                };
                match self.bring_back(&bytes, true, &mut restored) {
                    Ok(()) => break,
                    Err(err @ StoreError::Backup(_)) if restored.files.is_empty() => {
                        error.get_or_insert(err);
                    }
                    Err(err) => return (restored, Some(err)),
                }
            }
            if !restored.waiting.is_empty() {
                return (restored, error);
            }
            if !restored.foreign.is_empty() {
                error.get_or_insert(StoreError::Backup(
                    "the backup of the own logs does not match the logs of this library: \
                     nothing brought back"
                        .into(),
                ));
            }
            if let Ok(mut known) = self.log_restore_day.lock() {
                *known = Some(today);
            }
        }
        if let Err(err) = self.write_log_backup() {
            error.get_or_insert(err);
        }
        (restored, error)
    }

    fn log_restore_done(&self, today: &str) -> bool {
        self.log_restore_day
            .lock()
            .is_ok_and(|known| known.as_deref() == Some(today))
    }

    /// The id of the library for a backup: `None` without an id, or with `logs` before a
    /// log was read;
    /// [`StoreError::Backup`] for an id that is no UUID (any device can write
    /// `library.json`, and its text stays out of the error, #255).
    fn backup_library(&self, logs: bool) -> Result<Option<String>, StoreError> {
        let state = self.lock()?;
        let Some(library) = state.library()? else {
            return Ok(None);
        };
        if logs && !state.has_logs()? {
            return Ok(None);
        }
        if !is_library_id(&library) {
            return Err(StoreError::Backup(
                "the library id in library.json is no UUID: no backup".into(),
            ));
        }
        Ok(Some(library))
    }

    fn log_backup_done(&self, today: &str) -> bool {
        self.log_backup_day
            .lock()
            .is_ok_and(|known| known.as_deref() == Some(today))
    }

    fn set_log_backup_day(&self, today: &str) {
        if let Ok(mut known) = self.log_backup_day.lock() {
            *known = Some(today.to_owned());
        }
    }
}

/// The bytes of the file at `path`, at most [`MAX_BACKUP_BYTES`].
fn read_limited(path: &std::path::Path) -> Result<Vec<u8>, StoreError> {
    let backup = |err: std::io::Error| StoreError::Backup(err.to_string());
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BACKUP_BYTES + 1).read_to_end(&mut bytes))
        .map_err(backup)?;
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err(unusable(format!("larger than {MAX_BACKUP_BYTES} bytes")));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
