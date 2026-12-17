//! The live export (#43, data concept, section 12; `docs/export.md`, "Live-Export"): the
//! Markdown file of every annotated document of a library in a target folder of this device,
//! written anew whenever what it shows has changed, but only between the markers of the
//! managed region ([`annotate_export::live`]).
//!
//! A run looks at every document with live annotations or an earlier export. What the export
//! is made from (annotations, anchors, colors, file version and path, library id, template) goes into a
//! fingerprint; a document whose fingerprint is the one of the last run is skipped without
//! reading its PDF. A file served by another device, a broken region and a file not on the
//! device are reported and not written. Documents that need a password or lie only in the
//! cloud are skipped, never fetched.

use annotate_export::live::{Merge, merge};
use annotate_export::{ExportRecord, LiveExports, LiveExportsError, Template, file_name};
use annotate_model::{DeviceId, ObjectId};
use annotate_store::sha256_hex;
use uuid::Uuid;

use super::{DocumentStatus, LibraryMarkups, MarkupError};
use crate::documents::DocumentError;
use crate::library::{FileError, LibraryFiles};
use crate::session::Session;
use annotate_engine::{EngineError, JobError};

/// Highest number a second file of the same name gets (`<name> 2.md` up to this).
const MAX_SUFFIX: u32 = 99;

/// What a run of the live export did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveReport {
    /// Files written in this run, by name in the target.
    pub written: Vec<String>,
    /// Documents whose file was already as it would be written.
    pub unchanged: usize,
    /// Documents that were not written, with the reason.
    pub problems: Vec<LiveProblem>,
    /// Files in the target that this device serves for the library.
    pub files: usize,
}

/// A document the run did not write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveProblem {
    /// Path of the PDF in the library.
    pub document: String,
    /// Name of the export file in the target, if the run got that far.
    pub file: Option<String>,
    pub kind: LiveProblemKind,
}

/// Why a document was not written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveProblemKind {
    /// Another device serves the file, by its id; the shell names it.
    OtherDevice(DeviceId),
    /// The markers of the region are not as they must be, or gone from a file this device
    /// wrote; the user repairs them.
    Broken,
    /// The PDF or the export file is not on the device (evicted); it follows once it is.
    NotDownloaded,
    /// The PDF needs a password.
    Protected,
    /// Reading or writing failed otherwise.
    Io(String),
}

/// A problem of one document; ends its part of the run.
struct Stop(LiveProblemKind, Option<String>);

impl From<LiveExportsError> for MarkupError {
    fn from(err: LiveExportsError) -> Self {
        Self::Io(err.to_string())
    }
}

fn file_problem(err: &FileError) -> LiveProblemKind {
    match err {
        FileError::NotDownloaded => LiveProblemKind::NotDownloaded,
        other => LiveProblemKind::Io(other.to_string()),
    }
}

fn document_problem(err: &DocumentError) -> LiveProblemKind {
    match err {
        DocumentError::File(err) => file_problem(err),
        DocumentError::Engine(JobError::Engine(EngineError::Password)) => {
            LiveProblemKind::Protected
        }
        other => LiveProblemKind::Io(other.to_string()),
    }
}

fn markup_problem(err: &MarkupError) -> LiveProblemKind {
    match err {
        MarkupError::Document(err) => document_problem(err),
        other => LiveProblemKind::Io(other.to_string()),
    }
}

/// `<stem> <n>.md` for the name `name` (ends in `.md`).
fn numbered(name: &str, n: u32) -> String {
    let stem = name.strip_suffix(".md").unwrap_or(name);
    format!("{stem} {n}.md")
}

impl LibraryMarkups {
    /// Writes the live export of this library, known to the app as `library`, into `target`
    /// (the target folder), through `template` (its text `template_text`), dated `today`
    /// (`yyyy-mm-dd`). `force` writes every document again, also one whose fingerprint is
    /// unchanged (a file the user deleted comes back).
    ///
    /// Per document: the name of the last run stays (also after a new title), else
    /// [`file_name`] of the title; is a file of that name no export of this document, the
    /// run takes `<name> 2.md` up to `<name> 99.md`. A file another device serves, a broken
    /// region or one gone from a file of the last run is reported, not written. Directly
    /// before replacing a file the run reads it again and, if it changed meanwhile (a note
    /// app saving), merges once more. A document that fails is reported; the run goes on.
    /// One run at a time per library.
    ///
    /// # Errors
    ///
    /// [`MarkupError::Store`] if the local state fails, [`MarkupError::Io`] if `exports`
    /// has no target for `library` or cannot be written.
    #[allow(
        clippy::too_many_arguments,
        reason = "one call of the shell with everything a run needs"
    )]
    pub fn live_export(
        &self,
        session: &Session,
        target: &dyn LibraryFiles,
        exports: &LiveExports,
        library: &str,
        template: &Template,
        template_text: &str,
        today: &str,
        force: bool,
    ) -> Result<LiveReport, MarkupError> {
        // Held for the whole run: one run at a time per library.
        let mut remembered = self
            .live_exporting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(target_path) = exports.target(library).map(|t| t.path) else {
            return Err(LiveExportsError::UnknownLibrary.into());
        };
        let own: Vec<Uuid> = self.identity.ids().iter().map(|id| *id.as_uuid()).collect();
        let colors = serde_json::to_string(&self.colors()?)
            .map_err(|err| MarkupError::Invalid(err.to_string()))?;
        let lib = self
            .library_id()
            .map(|id| id.as_uuid().hyphenated().to_string())
            .unwrap_or_default();

        let mut report = LiveReport::default();
        for row in self.store.documents()? {
            if self.store.canonical(row.id)? != row.id {
                continue;
            }
            let key = row.id.as_uuid().hyphenated().to_string();
            let record = exports.record(library, &key);
            let annotations = self.store.annotations(row.id)?;
            if annotations.is_empty() && record.is_none() {
                continue;
            }
            let mut source = format!("v1\n{lib}\n{}\n{}\n{colors}\n", row.sha256, row.path);
            for state in annotations.iter().chain(&self.store.anchors(row.id)?) {
                source.push_str(&serde_json::to_string(state).unwrap_or_default());
                source.push('\n');
            }
            source.push_str(template_text);
            let fingerprint = sha256_hex(source.as_bytes());
            if !force
                && record
                    .as_ref()
                    .is_some_and(|r| r.fingerprint == fingerprint)
            {
                report.unchanged += 1;
                continue;
            }
            let memo = (target_path.clone(), row.id);
            if !force
                && let Some((seen, problem)) = remembered.get(&memo)
                && *seen == fingerprint
            {
                report.problems.push(problem.clone());
                continue;
            }
            let job = Job {
                session,
                target,
                exports,
                library,
                template,
                today,
                own: &own,
                doc: row.id,
                key: &key,
                path: &row.path,
                record,
                fingerprint,
            };
            let fingerprint = job.fingerprint.clone();
            match self.export_one(&job) {
                Ok(written) => {
                    remembered.remove(&memo);
                    match written {
                        Some(name) => report.written.push(name),
                        None => report.unchanged += 1,
                    }
                }
                Err(Stop(kind, file)) => {
                    let problem = LiveProblem {
                        document: row.path.clone(),
                        file,
                        kind,
                    };
                    // Remembered until the document changes, so the next run does not read
                    // its PDF again; a file still in the cloud is looked at every run.
                    if problem.kind == LiveProblemKind::NotDownloaded {
                        remembered.remove(&memo);
                    } else {
                        remembered.insert(memo, (fingerprint, problem.clone()));
                    }
                    report.problems.push(problem);
                }
            }
        }
        report.files = exports.target(library).map_or(0, |t| t.files());
        Ok(report)
    }

    /// Exports one document; the name written, `None` if nothing changed.
    fn export_one(&self, job: &Job<'_>) -> Result<Option<String>, Stop> {
        let handle = self
            .identify(job.session, job.path)
            .map_err(|err| Stop(markup_problem(&err), None))?;
        let same = match handle.status() {
            DocumentStatus::Document(found) => self.store.canonical(found).ok() == Some(job.doc),
            _ => false,
        };
        if !same {
            return Err(Stop(
                LiveProblemKind::Io("the file is another document now".into()),
                None,
            ));
        }
        let document = job
            .session
            .open_in(&*self.files, job.path)
            .map_err(|err| Stop(document_problem(&err), None))?;
        let pdf_name = job.path.rsplit('/').next().unwrap_or(job.path);
        let export = self
            .export_document(&handle, &document, pdf_name, job.today)
            .map_err(|err| Stop(markup_problem(&err), None))?;
        let recorded = job
            .record
            .as_ref()
            .map(|r| r.file.clone())
            .filter(|f| !f.is_empty());
        let store = |file: String, front_matter: Option<String>| {
            job.exports
                .set_record(
                    job.library,
                    job.key,
                    ExportRecord {
                        file,
                        fingerprint: job.fingerprint.clone(),
                        front_matter,
                    },
                )
                .map_err(|err| Stop(LiveProblemKind::Io(err.to_string()), None))
        };
        if export.annotations.is_empty() && recorded.is_none() {
            // Nothing to show and no file yet: remember that, so the next run skips it.
            store(String::new(), None)?;
            return Ok(None);
        }
        let rendered = job.template.render(&export);

        let first = recorded.clone().unwrap_or_else(|| file_name(&export.title));
        let names =
            std::iter::once(first.clone()).chain((2..=MAX_SUFFIX).map(|n| numbered(&first, n)));
        for name in names {
            let last_front = job.record.as_ref().and_then(|r| r.front_matter.clone());
            match self.write_file(job, &name, &rendered, last_front.as_deref())? {
                Outcome::Written(front) => {
                    store(name.clone(), front)?;
                    return Ok(Some(name));
                }
                Outcome::Unchanged(front) => {
                    store(name, front)?;
                    return Ok(None);
                }
                Outcome::Foreign if recorded.is_none() => {}
                Outcome::Foreign => return Err(Stop(LiveProblemKind::Broken, Some(name))),
            }
        }
        Err(Stop(
            LiveProblemKind::Io(format!(
                "no free name up to {}",
                numbered(&first, MAX_SUFFIX)
            )),
            None,
        ))
    }

    /// Merges `rendered` into the file `name` of the target and writes it.
    fn write_file(
        &self,
        job: &Job<'_>,
        name: &str,
        rendered: &str,
        last_front: Option<&str>,
    ) -> Result<Outcome, Stop> {
        let stop = |kind: LiveProblemKind| Stop(kind, Some(name.to_owned()));
        let read = || -> Result<Option<String>, Stop> {
            match job.target.read_from(name, 0) {
                // Not UTF-8: no file the app wrote; rewriting it would change its bytes.
                Ok(bytes) => String::from_utf8(bytes)
                    .map(Some)
                    .map_err(|_| stop(LiveProblemKind::Broken)),
                Err(FileError::NotFound) => Ok(None),
                Err(err) => Err(stop(file_problem(&err))),
            }
        };
        let device = *self.identity.id().as_uuid();
        let doc = *job.doc.as_uuid();
        let mut existing = match read() {
            Err(Stop(LiveProblemKind::Broken, _)) => return Ok(Outcome::Foreign),
            other => other?,
        };
        // Once more if the file changed between reading and writing.
        for attempt in 0..2 {
            let (text, front) = match merge(
                existing.as_deref(),
                rendered,
                device,
                job.own,
                doc,
                last_front,
            ) {
                Merge::Write { text, front_matter } => (text, front_matter),
                Merge::Unchanged { front_matter } => return Ok(Outcome::Unchanged(front_matter)),
                Merge::NoRegion | Merge::OtherDocument => return Ok(Outcome::Foreign),
                Merge::OtherDevice(other) => {
                    return Err(stop(LiveProblemKind::OtherDevice(DeviceId::from_uuid(
                        other,
                    ))));
                }
                Merge::Broken => return Err(stop(LiveProblemKind::Broken)),
            };
            if existing.is_none() {
                match job.target.create_new(name, text.as_bytes()) {
                    Ok(true) => return Ok(Outcome::Written(front)),
                    Ok(false) if attempt == 0 => {
                        existing = read()?;
                        continue;
                    }
                    Ok(false) => {
                        return Err(stop(LiveProblemKind::Io("the file keeps changing".into())));
                    }
                    Err(err) => return Err(stop(file_problem(&err))),
                }
            }
            let now = read()?;
            if now != existing {
                if attempt == 0 {
                    existing = now;
                    continue;
                }
                return Err(stop(LiveProblemKind::Io("the file keeps changing".into())));
            }
            job.target
                .replace(name, text.as_bytes())
                .map_err(|err| stop(file_problem(&err)))?;
            return Ok(Outcome::Written(front));
        }
        Err(stop(LiveProblemKind::Io("the file keeps changing".into())))
    }
}

/// What one document of a run needs.
struct Job<'a> {
    session: &'a Session,
    target: &'a dyn LibraryFiles,
    exports: &'a LiveExports,
    library: &'a str,
    template: &'a Template,
    today: &'a str,
    own: &'a [Uuid],
    doc: ObjectId,
    key: &'a str,
    path: &'a str,
    record: Option<ExportRecord>,
    fingerprint: String,
}

/// What writing one file gave.
enum Outcome {
    /// Written, with the hash of the front matter to remember.
    Written(Option<String>),
    /// Already as it would be written.
    Unchanged(Option<String>),
    /// No export of this document: try the next name.
    Foreign,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_names_count_up() {
        assert_eq!(numbered("Kap. 3.md", 2), "Kap. 3 2.md");
    }

    #[test]
    fn evicted_and_protected_documents_are_named_as_such() {
        let evicted = DocumentError::File(FileError::NotDownloaded);
        assert_eq!(document_problem(&evicted), LiveProblemKind::NotDownloaded);
        assert_eq!(
            markup_problem(&MarkupError::Document(evicted)),
            LiveProblemKind::NotDownloaded
        );
        let locked = DocumentError::Engine(JobError::Engine(EngineError::Password));
        assert_eq!(document_problem(&locked), LiveProblemKind::Protected);
        assert!(matches!(
            file_problem(&FileError::Io("voll".into())),
            LiveProblemKind::Io(_)
        ));
    }
}
