//! Helpers shared by the tests of the core: a library in memory, the PDFium library and
//! small PDFs with text.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::library::{FileEntry, FileError, FileState, LibraryFiles};

/// A library in memory: content, state and the calls the core made.
#[derive(Default)]
pub(crate) struct FakeState {
    pub(crate) files: BTreeMap<String, (Vec<u8>, FileState)>,
    /// Counts the writes per path, reported as `modified`.
    pub(crate) writes: BTreeMap<String, u64>,
    pub(crate) downloads: Vec<String>,
    /// Number of `read_from` calls.
    pub(crate) reads: usize,
    /// Paths whose read fails with this error instead of returning bytes.
    pub(crate) read_errors: BTreeMap<String, FileError>,
    /// `start_download` fails for these paths.
    pub(crate) download_errors: BTreeSet<String>,
    /// `list` fails with this error instead of listing.
    pub(crate) list_error: Option<FileError>,
    /// `remove` fails for these paths and deletes nothing.
    pub(crate) remove_errors: BTreeSet<String>,
}

#[derive(Default)]
pub(crate) struct FakeFiles {
    state: Mutex<FakeState>,
}

impl FakeFiles {
    pub(crate) fn with<T>(&self, change: impl FnOnce(&mut FakeState) -> T) -> T {
        change(&mut self.state.lock().expect("fake lock"))
    }

    pub(crate) fn put(&self, path: &str, content: &str, state: FileState) {
        self.put_bytes(path, content.as_bytes().to_vec(), state);
    }

    pub(crate) fn put_bytes(&self, path: &str, content: Vec<u8>, state: FileState) {
        self.with(|fake| {
            fake.files.insert(path.to_owned(), (content, state));
            *fake.writes.entry(path.to_owned()).or_default() += 1;
        });
    }

    pub(crate) fn remove(&self, path: &str) {
        self.with(|fake| fake.files.remove(path));
    }

    pub(crate) fn content(&self, path: &str) -> String {
        let fake = self.state.lock().expect("fake lock");
        let (bytes, _) = fake.files.get(path).expect("file exists");
        String::from_utf8_lossy(bytes).into_owned()
    }

    pub(crate) fn downloads(&self) -> Vec<String> {
        self.state.lock().expect("fake lock").downloads.clone()
    }

    pub(crate) fn reads(&self) -> usize {
        self.state.lock().expect("fake lock").reads
    }
}

impl LibraryFiles for FakeFiles {
    fn list(&self) -> Result<Vec<FileEntry>, FileError> {
        let fake = self.state.lock().expect("fake lock");
        if let Some(err) = &fake.list_error {
            return Err(err.clone());
        }
        Ok(fake
            .files
            .iter()
            .map(|(path, (bytes, state))| FileEntry {
                path: path.clone(),
                size: if *state == FileState::Local {
                    bytes.len() as u64
                } else {
                    0
                },
                modified: fake.writes.get(path).copied().unwrap_or(0),
                state: *state,
            })
            .collect())
    }

    fn read_from(&self, path: &str, offset: u64) -> Result<Vec<u8>, FileError> {
        let mut fake = self.state.lock().expect("fake lock");
        fake.reads += 1;
        if let Some(err) = fake.read_errors.get(path) {
            return Err(err.clone());
        }
        let (bytes, _) = fake.files.get(path).ok_or(FileError::NotFound)?;
        let from = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        Ok(bytes[from..].to_vec())
    }

    fn append(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.with(|fake| {
            let entry = fake
                .files
                .entry(path.to_owned())
                .or_insert_with(|| (Vec::new(), FileState::Local));
            entry.0.extend_from_slice(data);
            *fake.writes.entry(path.to_owned()).or_default() += 1;
        });
        Ok(())
    }

    /// A file in any state counts as there, as in the store.
    fn create_new(&self, path: &str, data: &[u8]) -> Result<bool, FileError> {
        Ok(self.with(|fake| {
            if fake.files.contains_key(path) {
                return false;
            }
            fake.files
                .insert(path.to_owned(), (data.to_vec(), FileState::Local));
            *fake.writes.entry(path.to_owned()).or_default() += 1;
            true
        }))
    }

    /// Puts the content whole, also over an evicted file.
    fn replace(&self, path: &str, data: &[u8]) -> Result<(), FileError> {
        self.with(|fake| {
            fake.files
                .insert(path.to_owned(), (data.to_vec(), FileState::Local));
            *fake.writes.entry(path.to_owned()).or_default() += 1;
        });
        Ok(())
    }

    /// Removes the file in any state.
    fn remove(&self, path: &str) -> Result<bool, FileError> {
        self.with(|fake| {
            if fake.remove_errors.contains(path) {
                return Err(FileError::Io("removal refused".into()));
            }
            fake.writes.remove(path);
            Ok(fake.files.remove(path).is_some())
        })
    }

    fn start_download(&self, path: &str) -> Result<(), FileError> {
        let mut fake = self.state.lock().expect("fake lock");
        if fake.download_errors.contains(path) {
            return Err(FileError::Io("download refused".into()));
        }
        fake.downloads.push(path.to_owned());
        Ok(())
    }
}

/// A folder of its own in the temp folder, removed again when dropped.
pub(crate) struct TempFolder(PathBuf);

impl TempFolder {
    pub(crate) fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "amiscara-annotate-core-{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Names in the folder, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// PDFium library: folder from `AMISCARA_PDFIUM_DIR`, else the package that
/// `scripts/fetch-pdfium.sh` unpacks for this platform.
pub(crate) fn pdfium_library() -> Result<PathBuf, Box<dyn Error>> {
    let file = match std::env::consts::OS {
        "macos" => "libpdfium.dylib",
        "windows" => "pdfium.dll",
        _ => "libpdfium.so",
    };
    let dir = match std::env::var_os("AMISCARA_PDFIUM_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let package = match (std::env::consts::OS, std::env::consts::ARCH) {
                ("macos", _) => "mac-univ",
                ("linux", "aarch64") => "linux-arm64",
                ("linux", "x86_64") => "linux-x64",
                (os, arch) => return Err(format!("no PDFium package for {os}/{arch}").into()),
            };
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../vendor")
                .join(format!("pdfium-{package}"))
                .join("lib")
        }
    };
    let library = dir.join(file);
    if !library.is_file() {
        return Err(format!(
            "PDFium missing at {}: run scripts/fetch-pdfium.sh or set AMISCARA_PDFIUM_DIR",
            library.display()
        )
        .into());
    }
    Ok(library)
}

/// A PDF with one page per entry of `pages`, each showing its text in one line of
/// Helvetica. Characters outside WinAnsi become `?`.
pub(crate) fn text_pdf(pages: &[&str]) -> Vec<u8> {
    text_pdf_with(pages, None, None)
}

/// [`text_pdf`] with a document id (`/ID`, first part `id` as bytes, second part fixed)
/// and a text under `/AmiscaraDocID` in an info dictionary.
pub(crate) fn text_pdf_with(pages: &[&str], id: Option<&[u8]>, embedded: Option<&str>) -> Vec<u8> {
    text_pdf_turned(pages, id, embedded, 0)
}

/// [`text_pdf_with`] with every page turned clockwise by `rotation` degrees (`/Rotate`).
pub(crate) fn text_pdf_turned(
    pages: &[&str],
    id: Option<&[u8]>,
    embedded: Option<&str>,
    rotation: u16,
) -> Vec<u8> {
    let info: Vec<(&str, &str)> = embedded
        .map(|embedded| vec![("AmiscaraDocID", embedded)])
        .unwrap_or_default();
    text_pdf_info(pages, id, &info, rotation)
}

/// [`text_pdf`] with the entries `info` (key without `/`, text) in its info dictionary,
/// such as `Title` and `Author`.
pub(crate) fn text_pdf_info(
    pages: &[&str],
    id: Option<&[u8]>,
    info: &[(&str, &str)],
    rotation: u16,
) -> Vec<u8> {
    let count = pages.len();
    let rotate = if rotation == 0 {
        String::new()
    } else {
        format!(" /Rotate {rotation}")
    };
    // Objects: 1 catalog, 2 pages, 3 font, then per page the page and its content.
    let kids: Vec<String> = (0..count).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {count} >>",
            kids.join(" ")
        )
        .into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    ];
    for (i, text) in pages.iter().enumerate() {
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 200]{rotate} \
                 /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
                5 + 2 * i
            )
            .into_bytes(),
        );
        let mut content = b"BT /F1 10 Tf 20 100 Td (".to_vec();
        content.extend(win_ansi(text));
        content.extend_from_slice(b") Tj ET\n");
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend(content);
        stream.extend_from_slice(b"endstream");
        objects.push(stream);
    }
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n", i + 1).into_bytes());
        pdf.extend_from_slice(object);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let mut trailer = String::new();
    if !info.is_empty() {
        offsets.push(pdf.len());
        let mut dictionary = format!("{} 0 obj\n<<", objects.len() + 1).into_bytes();
        for (key, text) in info {
            dictionary.extend(format!(" /{key} (").into_bytes());
            dictionary.extend(win_ansi(text));
            dictionary.push(b')');
        }
        dictionary.extend_from_slice(b" >>\nendobj\n");
        pdf.extend(dictionary);
        trailer.push_str(&format!(" /Info {} 0 R", objects.len() + 1));
    }
    if let Some(id) = id {
        let first: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
        trailer.push_str(&format!(" /ID [<{first}> <00ff>]"));
    }
    let xref = pdf.len();
    let size = offsets.len() + 1;
    pdf.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").into_bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").into_bytes());
    }
    pdf.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R{trailer} >>\nstartxref\n{xref}\n%%EOF\n")
            .into_bytes(),
    );
    pdf
}

/// `text` as a PDF string body in WinAnsi (Latin-1 for the letters used here), escaped.
fn win_ansi(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for c in text.chars() {
        match c {
            '(' | ')' | '\\' => {
                bytes.push(b'\\');
                bytes.push(c as u8);
            }
            c if (' '..='~').contains(&c) || ('\u{a0}'..='\u{ff}').contains(&c) => {
                bytes.push(u32::from(c) as u8);
            }
            _ => bytes.push(b'?'),
        }
    }
    bytes
}
