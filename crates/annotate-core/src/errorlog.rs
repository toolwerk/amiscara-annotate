//! Error log of this device: `errors.jsonl` in the data folder of the app (data concept,
//! sections 6.5, 6.6 and 10; #36).
//!
//! One JSON line per event the sync check finds: a line in quarantine, a log that cannot
//! be read, a device entry that cannot be written, changes missing between two log files.
//! An embedding at closing that failed (#49) leaves one too.
//! A line names the time, the library, how serious it is, the kind, the path of the file
//! and a short detail, never the content of a line of a log. Lines older than
//! [`ERROR_LOG_DAYS`] go when the app starts ([`crate::Annotator::open`]). On the Mac the
//! user reaches the file in the Finder.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use annotate_store::{DAY_MS, days_of, time_of};
use serde_json::{Value, json};

/// Name of the error log in the data folder of the app.
pub const ERROR_LOG_FILE: &str = "errors.jsonl";

/// Days a line stays in the error log.
pub const ERROR_LOG_DAYS: u64 = 90;

/// Format version of a line of the error log.
const ERROR_LOG_FORMAT: u64 = 1;

/// How serious an event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorLevel {
    /// Something is missing or cannot be read.
    Error,
    /// Worth knowing, nothing is missing (the rest of a write that broke off).
    Hint,
}

impl ErrorLevel {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Hint => "hint",
        }
    }
}

/// One event for the error log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorEntry {
    /// Milliseconds since 1970, written as `yyyy-mm-ddThh:mm:ssZ`.
    pub time_ms: u64,
    /// Id of the library, empty if it has none.
    pub library: String,
    pub level: ErrorLevel,
    /// `quarantine`, `unreadable`, `device-entry`, `gap`, `adopted`, `adopt` (#186),
    /// `backup` (#255), `restored` or `embed` (#49).
    pub kind: &'static str,
    /// The file or folder, relative to the root of the library.
    pub path: String,
    /// The reason, the error or the months, never the content of a line.
    pub detail: String,
}

impl ErrorEntry {
    fn encode(&self) -> String {
        let mut line = json!({
            "v": ERROR_LOG_FORMAT,
            "time": time_of(self.time_ms),
            "library": self.library,
            "level": self.level.as_str(),
            "kind": self.kind,
            "path": self.path,
            "detail": self.detail,
        })
        .to_string();
        line.push('\n');
        line
    }
}

/// The error log of this device. One for the app, shared by every library.
#[derive(Debug)]
pub struct ErrorLog {
    path: PathBuf,
    /// Held while appending or pruning, so two libraries never write at once.
    lock: Mutex<()>,
}

impl ErrorLog {
    /// The error log in `data_folder`, the data folder of the app. Creates nothing yet.
    #[must_use]
    pub fn new(data_folder: &Path) -> Self {
        Self {
            path: data_folder.join(ERROR_LOG_FILE),
            lock: Mutex::new(()),
        }
    }

    /// Path of the file; it exists once the first event is written.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends `entries` and flushes the file. A failure is passed over: the error log
    /// must never stop the sync.
    pub fn append(&self, entries: &[ErrorEntry]) {
        if entries.is_empty() {
            return;
        }
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let text: String = entries.iter().map(ErrorEntry::encode).collect();
        let _ = append_to(&self.path, text.as_bytes());
    }

    /// Drops the lines older than [`ERROR_LOG_DAYS`] days before `now_ms`, and lines that
    /// cannot be read. Writes the file again only if a line goes, atomically. A failure
    /// is passed over.
    pub fn prune(&self, now_ms: u64) {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Ok(text) = fs::read_to_string(&self.path) else {
            return;
        };
        let cutoff = (now_ms / DAY_MS).saturating_sub(ERROR_LOG_DAYS);
        let kept: Vec<&str> = text
            .lines()
            .filter(|line| day_of_line(line).is_some_and(|day| day >= cutoff))
            .collect();
        if kept.len() == text.lines().count() && text.ends_with('\n') {
            return;
        }
        let mut rest: String = kept.join("\n");
        if !rest.is_empty() {
            rest.push('\n');
        }
        let _ = replace(&self.path, rest.as_bytes());
    }
}

/// Day of the time of a line of the error log, `None` if the line is no such line.
fn day_of_line(line: &str) -> Option<u64> {
    let value: Value = serde_json::from_str(line).ok()?;
    let time = value.get("time")?.as_str()?;
    days_of(time.get(..10)?)
}

fn append_to(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

/// Writes `data` to a temporary file beside `path` and renames it over `path`.
pub(crate) fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
    fs::create_dir_all(folder)?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("no name"))?
        .to_string_lossy();
    let temporary = folder.join(format!("{name}.tmp-{}", std::process::id()));
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    if let Err(err) = written.and_then(|()| fs::rename(&temporary, path)) {
        let _ = fs::remove_file(&temporary);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempFolder;

    /// 2026-11-20T14:07:05Z
    const NOV: u64 = 1_795_183_625_000;

    fn entry(time_ms: u64, level: ErrorLevel) -> ErrorEntry {
        ErrorEntry {
            time_ms,
            library: "01937b00-0000-7000-8000-0000000000aa".into(),
            level,
            kind: "quarantine",
            path: "Amiscara Annotate/log/x/2026-11.jsonl".into(),
            detail: "damaged".into(),
        }
    }

    #[test]
    fn lines_are_appended_and_pruned_after_ninety_days() {
        let folder = TempFolder::new("errorlog");
        let log = ErrorLog::new(folder.path());
        assert!(!log.path().exists());
        log.append(&[]);
        assert!(!log.path().exists());
        log.append(&[entry(NOV - 91 * DAY_MS, ErrorLevel::Error)]);
        log.append(&[
            entry(NOV - 90 * DAY_MS, ErrorLevel::Hint),
            entry(NOV, ErrorLevel::Error),
        ]);
        let text = fs::read_to_string(log.path()).expect("read");
        assert_eq!(text.lines().count(), 3);
        let first = text.lines().next().expect("line");
        assert_eq!(
            first,
            "{\"v\":1,\"time\":\"2026-08-21T14:07:05Z\",\"library\":\"01937b00-0000-7000-8000-0000000000aa\",\"level\":\"error\",\"kind\":\"quarantine\",\"path\":\"Amiscara Annotate/log/x/2026-11.jsonl\",\"detail\":\"damaged\"}"
        );
        log.prune(NOV);
        let text = fs::read_to_string(log.path()).expect("read");
        let levels: Vec<&str> = text
            .lines()
            .map(|line| {
                if line.contains("\"hint\"") {
                    "hint"
                } else {
                    "error"
                }
            })
            .collect();
        assert_eq!(levels, ["hint", "error"]);
        // Nothing older: the file stays as it is; a broken line goes.
        log.prune(NOV);
        assert_eq!(fs::read_to_string(log.path()).expect("read"), text);
        fs::write(log.path(), format!("{text}kaputt\n")).expect("write");
        log.prune(NOV);
        assert_eq!(fs::read_to_string(log.path()).expect("read"), text);
        assert_eq!(folder.names(), [ERROR_LOG_FILE]);
    }

    #[test]
    fn a_missing_folder_is_passed_over() {
        let folder = TempFolder::new("errorlog-missing");
        let log = ErrorLog::new(&folder.path().join("a/b"));
        log.prune(NOV);
        log.append(&[entry(NOV, ErrorLevel::Error)]);
        assert!(log.path().exists());
    }
}
