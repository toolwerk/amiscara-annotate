//! Recognizing documents (data concept, section 4): what a file tells about itself, and
//! what the store makes of it.
//!
//! The core reads [`DocumentFacts`] of a file (hash, size, pages, PDF id, text
//! fingerprint, embedded id) and hands them to [`crate::LibraryStore::recognize`], which
//! answers with a [`Recognition`]. Paths are compared in Unicode normalization form C:
//! file systems and sync services hand out the same name with umlauts in different forms,
//! and without that every device would write the path anew on every opening.

use annotate_model::ObjectId;
use annotate_model::document::hex;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::files::{DATA_FOLDER, FileEntry, FileState};

/// Pages the text fingerprint reads, from the first.
pub const FINGERPRINT_PAGES: usize = 3;

/// Characters the text fingerprint takes from each page at most.
pub const FINGERPRINT_PAGE_CHARS: usize = 2000;

/// Characters the text fingerprint needs over all pages; below it has none (scans
/// without text recognition).
pub const FINGERPRINT_MIN_CHARS: usize = 500;

/// Separates the pages in the text the fingerprint hashes (record separator).
const PAGE_SEPARATOR: char = '\u{1e}';

/// What a file tells about itself, read by the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFacts {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// SHA-256 of the file, 64 hex digits in lower case ([`sha256_hex`]).
    pub sha256: String,
    /// Size of the file in bytes.
    pub size: u64,
    /// Number of pages.
    pub pages: u32,
    /// First part of `/ID` as hex digits in lower case, if the PDF has one.
    pub pdfid: Option<String>,
    /// Text fingerprint ([`text_fingerprint`]), if the PDF has enough text.
    pub fingerprint: Option<String>,
    /// Document id from `/AmiscaraDocID` in the info dictionary, if the app embedded one.
    pub embedded: Option<ObjectId>,
    /// SHA-256 of the file without the updates of the app at its end (`/AmiscaraBase`), if
    /// the file still ends with the last of them, so nothing but embedded annotations came
    /// after that version (data concept 4 and 5.4, #48). A device that knows it takes the
    /// file as known, also before the companion data of the embedding device arrive.
    pub content_base: Option<String>,
}

/// What [`crate::LibraryStore::recognize`] found for a file. A document named here is
/// always the id that counts ([`crate::LibraryStore::canonical`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recognition {
    /// Path and hash fit a known version of this document, or the embedded id and the
    /// path do. Nothing to do.
    Known { doc: ObjectId },
    /// The file of this document lies at a new path: renamed or moved. The store wrote the
    /// new path. `new_version`: the content changed as well (found by the embedded id
    /// with an unknown hash); the core anchors the annotations again (#37).
    Moved {
        doc: ObjectId,
        /// The path before.
        from: String,
        new_version: bool,
    },
    /// A second file of this document while the original still lies at its path, also a
    /// conflict copy of a sync service. It gets no companion data until the user takes it
    /// over as a document of its own ([`crate::LibraryStore::adopt_copy`]); ignoring it
    /// stores nothing.
    Copy { original: ObjectId },
    /// Found by PDF id or text fingerprint at the path of the document or with the
    /// document gone from its path, but with a hash no version had: the annotations are
    /// anchored again by the core (#37), which then writes path, hash and the known
    /// version. Nothing is written here.
    NewVersion { doc: ObjectId },
    /// Several documents share the PDF id (frequent with templates) or the fingerprint,
    /// and nothing else decides. The app asks the user.
    Ambiguous { candidates: Vec<ObjectId> },
    /// No document of the library. It gets an id with its first companion data
    /// ([`crate::LibraryStore::register`]).
    Unknown,
}

/// A document whose file lies at none of its paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingDocument {
    /// The id that counts.
    pub doc: ObjectId,
    /// Its path as last known.
    pub path: String,
    /// Files that may be it, moved: PDFs on the device with the same size that no
    /// document names. The core reads their facts and recognizes them.
    pub candidates: Vec<String>,
}

/// SHA-256 of `bytes` as 64 hex digits in lower case.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The path in Unicode normalization form C, as the store compares paths.
#[must_use]
pub fn normalize_path(path: &str) -> String {
    path.nfc().collect()
}

/// Text fingerprint of a document from the text of its pages (data concept, section 4).
///
/// Of each of the first [`FINGERPRINT_PAGES`] pages the text in normalization form C
/// counts without white space, control characters and U+FFFD (characters the engine
/// cannot map), at most [`FINGERPRINT_PAGE_CHARS`] of it. The pages are joined with
/// U+001E and hashed with SHA-256. Below [`FINGERPRINT_MIN_CHARS`] characters in all there
/// is no fingerprint. Leaving out white space keeps it stable when another engine or
/// version breaks lines or puts spaces differently.
#[must_use]
pub fn text_fingerprint(pages: &[String]) -> Option<String> {
    let mut joined = String::new();
    let mut total = 0;
    for (index, page) in pages.iter().take(FINGERPRINT_PAGES).enumerate() {
        if index > 0 {
            joined.push(PAGE_SEPARATOR);
        }
        let kept = page
            .nfc()
            .filter(|c| !c.is_whitespace() && !c.is_control() && *c != '\u{fffd}')
            .take(FINGERPRINT_PAGE_CHARS);
        for c in kept {
            joined.push(c);
            total += 1;
        }
    }
    (total >= FINGERPRINT_MIN_CHARS).then(|| sha256_hex(joined.as_bytes()))
}

/// Whether a listed file may be a document: a PDF outside the companion folder.
pub(crate) fn is_pdf(entry: &FileEntry) -> bool {
    !entry.path.starts_with(DATA_FOLDER)
        && entry
            .path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
}

/// Whether a listed file can be read now.
pub(crate) fn is_local(entry: &FileEntry) -> bool {
    entry.state == FileState::Local
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_of_known_bytes() {
        assert_eq!(
            sha256_hex(b"test"),
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
        );
    }

    #[test]
    fn paths_compare_in_normal_form_c() {
        let decomposed = "Statistik/U\u{308}bung.pdf";
        let composed = "Statistik/\u{dc}bung.pdf";
        assert_ne!(decomposed, composed);
        assert_eq!(normalize_path(decomposed), composed);
        assert_eq!(normalize_path(composed), composed);
    }

    fn page(text: &str, times: usize) -> String {
        text.repeat(times)
    }

    #[test]
    fn fingerprint_needs_enough_text() {
        // 499 characters without white space: none.
        let short = [page("a ", 499)];
        assert_eq!(text_fingerprint(&short), None);
        // 500: one.
        let enough = [page("a ", 500)];
        assert!(text_fingerprint(&enough).is_some());
        // Spread over three pages counts as well; control characters and U+FFFD do not.
        let spread = [
            page("ab\n", 100),
            page("c\u{fffd}\u{7}", 150),
            page("d", 149),
        ];
        assert_eq!(text_fingerprint(&spread), None);
        let spread = [
            page("ab\n", 100),
            page("c\u{fffd}\u{7}", 150),
            page("d", 150),
        ];
        assert!(text_fingerprint(&spread).is_some());
    }

    #[test]
    fn fingerprint_ignores_white_space_and_later_text() {
        let a = [page("Wort ", 300), page("Satz", 600), page("Ende", 10)];
        let b = [page("Wo rt\n", 300), page("Sa\ttz", 600), page("En de", 10)];
        assert_eq!(text_fingerprint(&a), text_fingerprint(&b));
        // Only the first 2000 characters of a page and the first three pages count.
        let mut longer = a.to_vec();
        longer[1].push_str("Anhang");
        longer.push(page("vierte Seite", 50));
        assert_eq!(text_fingerprint(&a), text_fingerprint(&longer));
        // The page border counts: the same text split elsewhere is another document.
        let moved = [
            page("Wort ", 299),
            format!("Wort{}", page("Satz", 600)),
            page("Ende", 10),
        ];
        assert_ne!(text_fingerprint(&a), text_fingerprint(&moved));
        // Composed and decomposed umlauts give the same fingerprint.
        let composed = [page("\u{dc}ber", 200)];
        let decomposed = [page("U\u{308}ber", 200)];
        assert_eq!(text_fingerprint(&composed), text_fingerprint(&decomposed));
    }
}
