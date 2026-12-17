//! Sync check of a library (#36): the devices and the lines in quarantine for the view
//! "Sync", removing a device on this device, and the error log of what the passes find
//! (data concept 6.5 and 6.6, `docs/store.md`, "Sync-Prüfung").

use std::collections::BTreeSet;
use std::sync::PoisonError;

use annotate_model::DeviceId;
use annotate_store::{
    DeviceEntry, QuarantineReason, Refreshed, SyncStatus, date_of, device_entry_path,
};

use super::{LibraryMarkups, MarkupError};
use crate::errorlog::{ErrorEntry, ErrorLevel};
use crate::library::{FileError, LOG_FOLDER};

/// What the error log already holds, so a lasting problem is written once and again
/// only after it went away.
#[derive(Debug, Default)]
pub(super) struct Reported {
    /// Logs that could not be read in the last pass.
    unreadable: BTreeSet<String>,
    /// Why the device entry could not be written in the last pass.
    entry_error: Option<String>,
    /// Why taking over conflict copies of the own log failed in the last pass (#186).
    adopt_error: Option<String>,
    /// Why the daily backup failed in the last pass (#255).
    backup_error: Option<String>,
    /// Gaps of the last look: device, earlier and later month.
    gaps: BTreeSet<(DeviceId, String, String)>,
}

impl LibraryMarkups {
    /// Id of the library as `library.json` names it now (else as it did at opening), empty
    /// without one: a library that waited for its `library.json` gets the key once it has
    /// come or was created (#193).
    pub(super) fn library_key(&self) -> String {
        self.library_id()
            .map(|id| {
                let text = id.to_string();
                text.strip_prefix("urn:uuid:").unwrap_or(&text).to_owned()
            })
            .unwrap_or_default()
    }

    /// Writes what is new in a pass into the error log: every line that went into
    /// quarantine (the rest of a write that broke off as a hint), every conflict copy of
    /// the own log taken over and deleted (a hint, #186), every file of own log lines
    /// brought back from the backup of the own logs (a hint, #58), a log that could not be read, a
    /// device entry that could not be written, a failure of taking over copies and a
    /// failure of the daily backup (#255), these four only when they were not so in the
    /// pass before.
    pub(super) fn report(&self, refreshed: &Refreshed) {
        let now = self.clock.now_ms();
        let library = self.library_key();
        let entry = |level, kind, path: String, detail: String| ErrorEntry {
            time_ms: now,
            library: library.clone(),
            level,
            kind,
            path,
            detail,
        };
        let mut entries: Vec<ErrorEntry> = refreshed
            .new_quarantine
            .iter()
            .map(|line| {
                let level = if line.reason == QuarantineReason::Rest {
                    ErrorLevel::Hint
                } else {
                    ErrorLevel::Error
                };
                entry(
                    level,
                    "quarantine",
                    line.path.clone(),
                    format!("{} at byte {}", line.reason.as_str(), line.offset),
                )
            })
            .collect();
        for path in &refreshed.adopted {
            entries.push(entry(
                ErrorLevel::Hint,
                "adopted",
                path.clone(),
                "conflict copy of the own log taken over and deleted".to_owned(),
            ));
        }
        for (path, lines) in &refreshed.restored {
            entries.push(entry(
                ErrorLevel::Hint,
                "restored",
                path.clone(),
                format!("{lines} lost lines of the own logs brought back from the daily backup"),
            ));
        }
        let mut reported = self.reported.lock().unwrap_or_else(PoisonError::into_inner);
        let unreadable: BTreeSet<String> = refreshed
            .unreadable
            .iter()
            .map(|(path, _)| path.clone())
            .collect();
        for (path, err) in &refreshed.unreadable {
            if !reported.unreadable.contains(path) {
                entries.push(entry(
                    ErrorLevel::Error,
                    "unreadable",
                    path.clone(),
                    err.to_string(),
                ));
            }
        }
        reported.unreadable = unreadable;
        let entry_error = refreshed.entry_error.as_ref().map(ToString::to_string);
        if let Some(detail) = &entry_error
            && reported.entry_error.as_ref() != Some(detail)
        {
            let path = self
                .store
                .device()
                .map(device_entry_path)
                .unwrap_or_default();
            entries.push(entry(
                ErrorLevel::Error,
                "device-entry",
                path,
                detail.clone(),
            ));
        }
        reported.entry_error = entry_error;
        let adopt_error = refreshed.adopt_error.as_ref().map(ToString::to_string);
        if let Some(detail) = &adopt_error
            && reported.adopt_error.as_ref() != Some(detail)
        {
            entries.push(entry(
                ErrorLevel::Error,
                "adopt",
                String::new(),
                detail.clone(),
            ));
        }
        reported.adopt_error = adopt_error;
        // As the store keeps it: a pass that ends before the backup leaves it as it was,
        // so a lasting failure is written once.
        let backup_error = self.store.backup_error();
        if let Some(detail) = &backup_error
            && reported.backup_error.as_ref() != Some(detail)
        {
            entries.push(entry(
                ErrorLevel::Error,
                "backup",
                String::new(),
                detail.clone(),
            ));
        }
        reported.backup_error = backup_error;
        drop(reported);
        self.error_log.append(&entries);
    }

    /// The devices of this library and the lines in quarantine, for the view "Sync"
    /// (#36). Devices removed on this device ([`Self::remove_device`]) are left out until
    /// their entry names a later day. Missing changes between two log files of a device
    /// go into the error log the first time they are seen.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if a folder cannot be listed or the local state fails,
    /// [`MarkupError::Io`] if the file of the removed devices cannot be read.
    pub fn sync_status(&self) -> Result<SyncStatus, MarkupError> {
        let mut status = self.store.sync_status()?;
        let library = self.library_key();
        let removed = self.removed.of(&library).map_err(MarkupError::Io)?;
        status.devices.retain(|device| {
            let active = device.active.as_deref().unwrap_or_default();
            let id = device.device.to_string();
            !removed
                .iter()
                .any(|gone| gone.device == id && active <= gone.active.as_str())
        });
        let gaps: BTreeSet<(DeviceId, String, String)> = status
            .devices
            .iter()
            .flat_map(|device| {
                device
                    .gaps
                    .iter()
                    .map(|gap| (device.device, gap.after.clone(), gap.before.clone()))
            })
            .collect();
        let now = self.clock.now_ms();
        let mut reported = self.reported.lock().unwrap_or_else(PoisonError::into_inner);
        let entries: Vec<ErrorEntry> = gaps
            .difference(&reported.gaps)
            .map(|(device, after, before)| ErrorEntry {
                time_ms: now,
                library: library.clone(),
                level: ErrorLevel::Error,
                kind: "gap",
                path: format!("{LOG_FOLDER}{device}/"),
                detail: format!("changes missing between {after} and {before}"),
            })
            .collect();
        reported.gaps = gaps;
        drop(reported);
        self.error_log.append(&entries);
        Ok(status)
    }

    /// Removes `device` from the view "Sync" on this device (#36), until it delivers
    /// something again: its entry names a later day than now. Nothing is written into
    /// the library.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Invalid`] for the id this device writes under,
    /// [`MarkupError::NoLibraryId`] without an id in `library.json`, [`MarkupError::Io`]
    /// if the file of the removed devices cannot be written.
    pub fn remove_device(&self, device: DeviceId) -> Result<(), MarkupError> {
        if device == self.identity.id() || self.store.device().ok() == Some(device) {
            return Err(MarkupError::Invalid("this device cannot be removed".into()));
        }
        let library = self.library_key();
        if library.is_empty() {
            return Err(MarkupError::NoLibraryId);
        }
        let active = match self.files.read_from(&device_entry_path(device), 0) {
            Ok(bytes) => DeviceEntry::parse(&bytes)
                .map(|entry| entry.active)
                .unwrap_or_default(),
            // Without an entry it comes back with the first one; an evicted one counts as
            // today, so the download alone does not bring it back.
            Err(FileError::NotFound) => String::new(),
            Err(FileError::NotDownloaded) => date_of(self.clock.now_ms()),
            Err(err) => return Err(err.into()),
        };
        self.removed
            .remove(&library, &device.to_string(), &active)
            .map_err(MarkupError::Io)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use annotate_model::{FORMAT_VERSION, Hlc, LogLine, ObjectType, Op};
    use annotate_store::{DAY_MS, WallClock, log_path, month_of};
    use serde_json::{Map, Value};

    use super::*;
    use crate::errorlog::ERROR_LOG_FILE;
    use crate::markups::Annotator;
    use crate::testing::{FakeFiles, TempFolder};

    /// 2026-11-20T14:07:05Z
    const NOV: u64 = 1_795_183_625_000;

    struct Clock(AtomicU64);

    impl WallClock for Clock {
        fn now_ms(&self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
    }

    fn device(n: u8) -> DeviceId {
        format!("01937b00-0000-7000-8000-0000000000{n:02x}")
            .parse()
            .expect("device")
    }

    struct Setup {
        folder: TempFolder,
        files: Arc<FakeFiles>,
        clock: Arc<Clock>,
        markups: LibraryMarkups,
    }

    impl Setup {
        fn new(name: &str) -> Self {
            Self::with_folder(TempFolder::new(name), None)
        }

        /// A device with its data in `folder`, on `files` or a new library; the cache is
        /// new each time, so opening reads every log.
        fn with_folder(folder: TempFolder, files: Option<Arc<FakeFiles>>) -> Self {
            static CACHES: AtomicU64 = AtomicU64::new(0);
            let clock = Arc::new(Clock(AtomicU64::new(NOV)));
            let annotator = Annotator::with_clock(
                &folder.path().join("data"),
                Arc::clone(&clock) as Arc<dyn WallClock>,
            )
            .expect("annotator");
            let files = files.unwrap_or_default();
            let cache = format!("cache-{}", CACHES.fetch_add(1, Ordering::Relaxed));
            let markups = annotator
                .open_library(
                    Arc::clone(&files) as Arc<dyn crate::LibraryFiles>,
                    &folder.path().join(cache),
                    true,
                    &[crate::ColorMeaning {
                        color: "#FFD60A".into(),
                        meaning: None,
                        extra: Map::new(),
                    }],
                )
                .expect("open")
                .expect("library");
            Self {
                folder,
                files,
                clock,
                markups,
            }
        }

        fn entry(&self, n: u8, days: u64) {
            let text = format!(
                "{{\"v\":1,\"platform\":\"ios\",\"format\":1,\"active\":\"{}\"}}\n",
                date_of(self.clock.now_ms() - days * DAY_MS)
            );
            self.files.put(
                &device_entry_path(device(n)),
                &text,
                crate::library::FileState::Local,
            );
        }

        fn error_lines(&self) -> Vec<Value> {
            std::fs::read_to_string(self.folder.path().join("data").join(ERROR_LOG_FILE))
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str(line).expect("json"))
                .collect()
        }

        /// The lines of device `n` with these numbers as one log of November; the line
        /// at index `broken` gets a checksum that no longer fits.
        fn log(&self, n: u8, seqs: &[u64], broken: Option<usize>) {
            self.log_at(n, NOV - DAY_MS, seqs, broken);
        }

        /// As [`Self::log`], with the lines at `millis` in the log of its month.
        fn log_at(&self, n: u8, millis: u64, seqs: &[u64], broken: Option<usize>) {
            let mut text = String::new();
            for (index, &seq) in seqs.iter().enumerate() {
                let mut data = Map::new();
                data.insert("name".into(), Value::from("iPad"));
                let mut line = LogLine {
                    v: FORMAT_VERSION,
                    seq,
                    op: Op::Patch,
                    t: ObjectType::Device,
                    id: format!("urn:uuid:{}", device(n)).parse().expect("id"),
                    doc: None,
                    hlc: Hlc {
                        millis: millis + seq,
                        counter: 0,
                        device: device(n),
                    },
                    base: None,
                    data: Some(data),
                    extra: Map::new(),
                }
                .encode();
                if broken == Some(index) {
                    line = line.replace("iPad", "iPod");
                }
                text.push_str(&line);
                text.push('\n');
            }
            self.files.put(
                &log_path(device(n), &month_of(millis)),
                &text,
                crate::library::FileState::Local,
            );
        }
    }

    #[test]
    fn quarantine_found_while_opening_goes_into_the_error_log() {
        let folder = TempFolder::new("markups-sync-opening");
        let first = Setup::with_folder(folder, None);
        first.log(1, &[1, 2, 4], Some(1));
        // A second start reads the logs while opening.
        let again = Setup::with_folder(first.folder, Some(first.files));
        let lines = again.error_lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["kind"], "quarantine");
        again.markups.refresh().expect("refresh");
        assert_eq!(again.error_lines().len(), 1);
    }

    #[test]
    fn a_gap_goes_into_the_error_log_once() {
        let setup = Setup::new("markups-sync-gap");
        setup.entry(4, 0);
        setup.log_at(4, NOV - 70 * DAY_MS, &[1, 2], None);
        setup.log_at(4, NOV - DAY_MS, &[5], None);
        setup.markups.refresh().expect("refresh");
        let status = setup.markups.sync_status().expect("status");
        let gaps = status
            .devices
            .iter()
            .find(|entry| entry.device == device(4))
            .map(|entry| entry.gaps.len());
        assert_eq!(gaps, Some(1));
        setup.markups.sync_status().expect("again");
        let lines = setup.error_lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["kind"], "gap");
        assert_eq!(
            lines[0]["detail"],
            "changes missing between 2026-09 and 2026-11"
        );
        assert_eq!(
            lines[0]["path"],
            Value::from(format!("Amiscara Annotate/log/{}/", device(4)))
        );
    }

    #[test]
    fn a_silent_device_can_be_removed_until_it_is_active_again() {
        let setup = Setup::new("markups-sync-remove");
        setup.entry(1, 10);
        setup.entry(2, 2);
        let status = setup.markups.sync_status().expect("status");
        let silent: Vec<DeviceId> = status
            .devices
            .iter()
            .filter(|entry| entry.silent)
            .map(|entry| entry.device)
            .collect();
        assert_eq!(silent, [device(1)]);
        assert_eq!(status.devices.len(), 3);

        let own = setup.markups.store.device().expect("device");
        assert!(matches!(
            setup.markups.remove_device(own),
            Err(MarkupError::Invalid(_))
        ));
        setup.markups.remove_device(device(1)).expect("remove");
        let status = setup.markups.sync_status().expect("status");
        assert!(status.devices.iter().all(|entry| entry.device != device(1)));
        assert_eq!(status.devices.len(), 2);
        // A device without entry comes back with its first entry.
        setup.markups.remove_device(device(3)).expect("remove");
        // Its next start writes a later day: it is back.
        setup.entry(1, 0);
        let status = setup.markups.sync_status().expect("status");
        assert!(status.devices.iter().any(|entry| entry.device == device(1)));
    }

    #[test]
    fn quarantine_and_unreadable_logs_go_into_the_error_log_once() {
        let setup = Setup::new("markups-sync-errors");
        // A broken line before a gap (damaged) and the rest of a crash (hint).
        setup.log(1, &[1, 2, 4], Some(1));
        setup.log(2, &[1, 2, 2], Some(1));
        let refreshed = setup.markups.refresh().expect("refresh");
        assert_eq!(refreshed.quarantined, 2);
        let lines = setup.error_lines();
        let kinds: Vec<(String, String)> = lines
            .iter()
            .map(|line| {
                (
                    line["level"].as_str().unwrap_or_default().to_owned(),
                    line["detail"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        assert_eq!(kinds.len(), 2, "{kinds:?}");
        assert!(
            kinds
                .iter()
                .any(|(level, detail)| level == "error" && detail.starts_with("damaged"))
        );
        assert!(
            kinds
                .iter()
                .any(|(level, detail)| level == "hint" && detail.starts_with("rest"))
        );
        for line in &lines {
            assert_eq!(line["kind"], "quarantine");
            assert_eq!(line["time"], "2026-11-20T14:07:05Z");
            // Never the content of a line.
            assert!(!line.to_string().contains("iPod"));
        }
        setup.markups.refresh().expect("again");
        assert_eq!(setup.error_lines().len(), 2);

        // A log that cannot be read, once while it stays so.
        let path = log_path(device(3), &month_of(NOV));
        setup.files.put(&path, "", crate::library::FileState::Local);
        setup.files.with(|fake| {
            fake.read_errors
                .insert(path.clone(), FileError::Io("denied".into()))
        });
        setup.markups.refresh().expect("refresh");
        setup.markups.refresh().expect("refresh");
        let lines = setup.error_lines();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2]["kind"], "unreadable");
        assert_eq!(lines[2]["path"], Value::from(path));
        assert_eq!(
            setup
                .markups
                .sync_status()
                .expect("status")
                .quarantine
                .len(),
            2
        );
    }

    #[test]
    fn own_log_lines_brought_back_from_the_backup_are_a_hint() {
        let setup = Setup::new("markups-sync-restored");
        let own = setup.markups.store.device().expect("device");
        setup
            .markups
            .set_colors(&[crate::ColorMeaning {
                color: "#123456".into(),
                meaning: Some("Eigen".into()),
                extra: Map::new(),
            }])
            .expect("colors");
        setup.markups.refresh().expect("refresh");
        let log = log_path(own, &month_of(NOV));
        assert!(crate::LibraryFiles::remove(&*setup.files, &log).expect("remove"));
        // The next day the first whole pass brings the lines back.
        setup.clock.0.store(NOV + DAY_MS, Ordering::Relaxed);
        setup.markups.refresh().expect("refresh");
        let lines = setup.error_lines();
        let restored: Vec<&Value> = lines
            .iter()
            .filter(|line| line["kind"] == "restored")
            .collect();
        assert_eq!(restored.len(), 1, "{lines:?}");
        assert_eq!(restored[0]["level"], "hint");
        assert!(
            restored[0]["path"]
                .as_str()
                .is_some_and(|path| path.contains("/adopted-")),
            "{restored:?}"
        );
    }

    #[test]
    fn a_conflict_copy_of_the_own_log_taken_over_is_a_hint() {
        let setup = Setup::new("markups-sync-adopted");
        let own = setup.markups.store.device().expect("device");
        // An own line that only a conflict copy holds.
        let mut data = Map::new();
        data.insert("name".into(), Value::from("Mac"));
        let mut text = LogLine {
            v: FORMAT_VERSION,
            seq: 1,
            op: Op::Patch,
            t: ObjectType::Device,
            id: format!("urn:uuid:{own}").parse().expect("id"),
            doc: None,
            hlc: Hlc {
                millis: NOV - DAY_MS,
                counter: 0,
                device: own,
            },
            base: None,
            data: Some(data),
            extra: Map::new(),
        }
        .encode();
        text.push('\n');
        let copy = log_path(own, &month_of(NOV - DAY_MS)).replace(".jsonl", " (Konflikt).jsonl");
        setup
            .files
            .put(&copy, &text, crate::library::FileState::Local);
        // A copy that cannot be deleted is an error, once while it stays so.
        setup
            .files
            .with(|fake| fake.remove_errors.insert(copy.clone()));
        setup.markups.refresh().expect("refresh");
        setup.markups.refresh().expect("again");
        let lines = setup.error_lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["kind"], "adopt");
        assert_eq!(lines[0]["level"], "error");
        setup.files.with(|fake| fake.remove_errors.clear());
        setup.markups.refresh().expect("refresh");
        assert_eq!(
            crate::LibraryFiles::read_from(&*setup.files, &copy, 0),
            Err(FileError::NotFound)
        );
        let lines = setup.error_lines();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1]["kind"], "adopted");
        assert_eq!(lines[1]["level"], "hint");
        assert_eq!(lines[1]["path"], Value::from(copy));
        setup.markups.refresh().expect("again");
        assert_eq!(setup.error_lines().len(), 2);
    }
}
