//! What the library view shows of a library: its PDFs, the folders that hold them and the
//! order they are listed in.
//!
//! Works only on the listing the shell delivers ([`FileEntry`]), never on the file system.
//! A folder shows every PDF below it, its subfolders included.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use crate::library::{DATA_FOLDER, FileEntry, FileState};

/// One PDF of a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogDocument {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// File name without the ending `.pdf`.
    pub name: String,
    /// Folder of the file relative to the root, `""` for the root itself.
    pub folder: String,
    /// Size in bytes, `0` while the file is not downloaded.
    pub size: u64,
    /// Time of the last change in milliseconds since 1970, `0` if unknown.
    pub modified_ms: u64,
    pub state: FileState,
}

/// One folder of a library that holds at least one PDF, itself or below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogFolder {
    /// Path relative to the root of the library, parts separated by `/`.
    pub path: String,
    /// Last part of the path.
    pub name: String,
    /// `0` for a folder in the root, `1` one below and so on.
    pub depth: u32,
    /// Number of PDFs in the folder and all folders below it.
    pub count: u32,
}

/// What the documents are sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    /// Time of the last opening on this device; never opened documents come last.
    LastOpened,
    Modified,
    Size,
}

/// Whether `path` names a PDF the library shows: ending `.pdf` in any case, not below the
/// companion folder and no part hidden (starting with `.`).
fn is_shown_pdf(path: &str) -> bool {
    if path.starts_with(DATA_FOLDER) {
        return false;
    }
    if path.split('/').any(|part| part.starts_with('.')) {
        return false;
    }
    has_pdf_ending(path)
}

fn has_pdf_ending(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".pdf")
}

/// The PDFs of a listing, in the order of the listing.
#[must_use]
pub fn documents(files: &[FileEntry]) -> Vec<CatalogDocument> {
    files
        .iter()
        .filter(|entry| is_shown_pdf(&entry.path))
        .map(|entry| {
            let (folder, file) = match entry.path.rfind('/') {
                Some(slash) => (&entry.path[..slash], &entry.path[slash + 1..]),
                None => ("", entry.path.as_str()),
            };
            CatalogDocument {
                path: entry.path.clone(),
                // `has_pdf_ending` checked four ASCII bytes at the end.
                name: file[..file.len() - 4].to_owned(),
                folder: folder.to_owned(),
                size: entry.size,
                modified_ms: entry.modified_ms,
                state: entry.state,
            }
        })
        .collect()
}

/// The folders that hold the given documents, each with the number of PDFs in it and below.
///
/// Sorted like a tree: a folder before its subfolders, siblings by name (as [`compare_names`]).
/// The root itself is no folder of the result.
#[must_use]
pub fn folders(documents: &[CatalogDocument]) -> Vec<CatalogFolder> {
    let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
    for document in documents {
        let folder = document.folder.as_str();
        if folder.is_empty() {
            continue;
        }
        // Every ancestor counts the document too: `a/b/c` counts for `a`, `a/b`, `a/b/c`.
        let mut end = 0;
        for part in folder.split('/') {
            end += part.len();
            *counts.entry(&folder[..end]).or_insert(0) += 1;
            end += 1;
        }
    }
    let mut result: Vec<CatalogFolder> = counts
        .into_iter()
        .map(|(path, count)| {
            let depth = path.matches('/').count();
            CatalogFolder {
                path: path.to_owned(),
                name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                depth: u32::try_from(depth).unwrap_or(u32::MAX),
                count,
            }
        })
        .collect();
    result.sort_by(|a, b| {
        let mut left = a.path.split('/');
        let mut right = b.path.split('/');
        loop {
            match (left.next(), right.next()) {
                (Some(l), Some(r)) => match compare_names(l, r) {
                    Ordering::Equal => {}
                    other => return other,
                },
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
                (None, None) => return Ordering::Equal,
            }
        }
    });
    result
}

/// Sorts `documents` in place by `key`.
///
/// Stable; equal values fall back to the name, ascending, then to the path. `last_opened`
/// maps the path of a document to the time of its last opening in milliseconds; a document
/// without an entry was never opened and comes last for [`SortKey::LastOpened`], whatever
/// the direction.
pub fn sort(
    documents: &mut [CatalogDocument],
    key: SortKey,
    ascending: bool,
    last_opened: &HashMap<String, u64>,
) {
    let names: Vec<NameKey> = documents.iter().map(|d| NameKey::new(&d.name)).collect();
    let mut order: Vec<usize> = (0..documents.len()).collect();
    let direct = |ordering: Ordering| {
        if ascending {
            ordering
        } else {
            ordering.reverse()
        }
    };
    order.sort_by(|&a, &b| {
        let (da, db) = (&documents[a], &documents[b]);
        let primary = match key {
            SortKey::Name => direct(names[a].cmp(&names[b])),
            SortKey::Modified => direct(da.modified_ms.cmp(&db.modified_ms)),
            SortKey::Size => direct(da.size.cmp(&db.size)),
            SortKey::LastOpened => match (last_opened.get(&da.path), last_opened.get(&db.path)) {
                (Some(x), Some(y)) => direct(x.cmp(y)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
        };
        primary
            .then_with(|| names[a].cmp(&names[b]))
            .then_with(|| da.path.cmp(&db.path))
    });
    let sorted: Vec<CatalogDocument> = order.iter().map(|&i| documents[i].clone()).collect();
    for (slot, document) in documents.iter_mut().zip(sorted) {
        *slot = document;
    }
}

/// Compares two names the way a reader expects: case ignored, `ä`, `ö`, `ü` like `a`, `o`,
/// `u`, `ß` like `ss`, a run of digits as a number (`Blatt 2` before `Blatt 10`).
#[must_use]
pub fn compare_names(a: &str, b: &str) -> Ordering {
    NameKey::new(a).cmp(&NameKey::new(b))
}

/// Part of a name for sorting: text folded as [`compare_names`] describes, or a number.
#[derive(Debug, PartialEq, Eq)]
enum Segment {
    /// Digits without leading zeros, compared by length and then by digit.
    Number(String),
    Text(String),
}

impl Ord for Segment {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
            // A digit sorts before a letter, as in plain text.
            (Self::Number(_), Self::Text(_)) => Ordering::Less,
            (Self::Text(_), Self::Number(_)) => Ordering::Greater,
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for Segment {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Sort key of a name: its segments and, as a last resort, the name itself, so two
/// different names never compare equal (`Blatt 02` and `Blatt 2`).
#[derive(Debug, PartialEq, Eq)]
struct NameKey {
    segments: Vec<Segment>,
    raw: String,
}

impl NameKey {
    fn new(name: &str) -> Self {
        let mut segments = Vec::new();
        let mut text = String::new();
        let mut digits = String::new();
        for c in name.chars() {
            if c.is_ascii_digit() {
                if !text.is_empty() {
                    segments.push(Segment::Text(std::mem::take(&mut text)));
                }
                digits.push(c);
                continue;
            }
            if !digits.is_empty() {
                segments.push(Self::number(&mut digits));
            }
            fold(c, &mut text);
        }
        if !text.is_empty() {
            segments.push(Segment::Text(text));
        }
        if !digits.is_empty() {
            segments.push(Self::number(&mut digits));
        }
        Self {
            segments,
            raw: name.to_owned(),
        }
    }

    fn number(digits: &mut String) -> Segment {
        let taken = std::mem::take(digits);
        let trimmed = taken.trim_start_matches('0');
        Segment::Number(trimmed.to_owned())
    }
}

impl Ord for NameKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.segments
            .cmp(&other.segments)
            .then_with(|| self.raw.cmp(&other.raw))
    }
}

impl PartialOrd for NameKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Appends `c` folded for sorting: lower case, umlauts without dots, `ß` as `ss`.
/// Combining diacritical marks (U+0300 to U+036F) drop out, so a decomposed `Ü` (as file
/// names on Apple file systems often come) folds like the composed one.
fn fold(c: char, out: &mut String) {
    match c {
        '\u{0300}'..='\u{036f}' => {}
        'ä' | 'Ä' => out.push('a'),
        'ö' | 'Ö' => out.push('o'),
        'ü' | 'Ü' => out.push('u'),
        'ß' | 'ẞ' => out.push_str("ss"),
        _ => out.extend(c.to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileEntry {
        FileEntry {
            path: path.to_owned(),
            size: 1,
            modified_ms: 0,
            state: FileState::Local,
        }
    }

    fn doc(path: &str, size: u64, modified_ms: u64) -> CatalogDocument {
        let mut document = documents(&[file(path)]).pop().expect("a PDF");
        document.size = size;
        document.modified_ms = modified_ms;
        document
    }

    fn names(documents: &[CatalogDocument]) -> Vec<&str> {
        documents.iter().map(|d| d.name.as_str()).collect()
    }

    #[test]
    fn only_visible_pdfs_outside_the_companion_folder_count() {
        let listing = [
            file("Skript.pdf"),
            file("Statistik/Blatt 3.PDF"),
            file("Statistik/notizen.txt"),
            file("Amiscara Annotate/log/a/2026-11.jsonl"),
            file("Amiscara Annotate/assets/bild.pdf"),
            file(".versteckt.pdf"),
            file(".git/objects/alt.pdf"),
            file("Ordner/.Trash/weg.pdf"),
            file("pdf"),
            file(".pdf"),
            file("Ordner.pdf/innen.txt"),
        ];
        let found = documents(&listing);
        let paths: Vec<&str> = found.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["Skript.pdf", "Statistik/Blatt 3.PDF"]);
        assert_eq!(found[0].name, "Skript");
        assert_eq!(found[0].folder, "");
        assert_eq!(found[1].name, "Blatt 3");
        assert_eq!(found[1].folder, "Statistik");
    }

    #[test]
    fn a_document_keeps_size_time_and_state() {
        let listing = [FileEntry {
            path: "a/b.pdf".into(),
            size: 42,
            modified_ms: 7,
            state: FileState::NotDownloaded,
        }];
        let found = documents(&listing);
        assert_eq!(found[0].size, 42);
        assert_eq!(found[0].modified_ms, 7);
        assert_eq!(found[0].state, FileState::NotDownloaded);
    }

    #[test]
    fn folders_count_everything_below_them() {
        let found = documents(&[
            file("Wurzel.pdf"),
            file("Studium/Statistik/Skript 1.pdf"),
            file("Studium/Statistik/Blatt 3.pdf"),
            file("Studium/Methoden/Bayes.pdf"),
            file("Studium/Einleitung.pdf"),
            file("Leer/notizen.txt"),
        ]);
        let folders = folders(&found);
        let shown: Vec<(&str, &str, u32, u32)> = folders
            .iter()
            .map(|f| (f.path.as_str(), f.name.as_str(), f.depth, f.count))
            .collect();
        assert_eq!(
            shown,
            [
                ("Studium", "Studium", 0, 4),
                ("Studium/Methoden", "Methoden", 1, 1),
                ("Studium/Statistik", "Statistik", 1, 2),
            ]
        );
    }

    #[test]
    fn folders_sort_like_a_tree_with_natural_names() {
        let found = documents(&[
            file("Teil 10/a.pdf"),
            file("Teil 2/b.pdf"),
            file("Teil 2/Unter/c.pdf"),
            file("Teil 2 Anhang/d.pdf"),
        ]);
        let paths: Vec<String> = folders(&found).into_iter().map(|f| f.path).collect();
        assert_eq!(
            paths,
            ["Teil 2", "Teil 2/Unter", "Teil 2 Anhang", "Teil 10"]
        );
    }

    #[test]
    fn names_compare_like_a_reader_expects() {
        assert_eq!(compare_names("Blatt 2", "Blatt 10"), Ordering::Less);
        assert_eq!(compare_names("blatt", "Blatt 1"), Ordering::Less);
        assert_eq!(compare_names("Äpfel", "Birnen"), Ordering::Less);
        assert_eq!(compare_names("Öl", "Ofen"), Ordering::Greater);
        assert_eq!(compare_names("Übung", "Uhr"), Ordering::Less);
        // Decomposed: U followed by the combining diaeresis.
        assert_eq!(compare_names("U\u{0308}bung", "Uhr"), Ordering::Less);
        assert_eq!(
            compare_names("U\u{0308}bung", "Ubung"),
            compare_names("Übung", "Ubung")
        );
        assert_eq!(compare_names("Straße", "Strasse b"), Ordering::Less);
        assert_eq!(compare_names("Maß", "Mast"), Ordering::Less);
        assert_eq!(compare_names("a", "B"), Ordering::Less);
        assert_eq!(compare_names("2024", "Abc"), Ordering::Less);
        // Leading zeros do not change the number, the raw text decides last.
        assert_ne!(compare_names("Blatt 02", "Blatt 2"), Ordering::Equal);
        assert_eq!(compare_names("Blatt 002", "Blatt 10"), Ordering::Less);
        // A run far beyond u64 still compares as a number.
        assert_eq!(
            compare_names("x 99999999999999999999999", "x 100000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn sorts_by_name_both_ways() {
        let mut found = vec![
            doc("Blatt 10.pdf", 1, 0),
            doc("blatt 2.pdf", 1, 0),
            doc("Über.pdf", 1, 0),
            doc("Anhang.pdf", 1, 0),
        ];
        let none = HashMap::new();
        sort(&mut found, SortKey::Name, true, &none);
        assert_eq!(names(&found), ["Anhang", "blatt 2", "Blatt 10", "Über"]);
        sort(&mut found, SortKey::Name, false, &none);
        assert_eq!(names(&found), ["Über", "Blatt 10", "blatt 2", "Anhang"]);
    }

    #[test]
    fn equal_values_fall_back_to_the_name() {
        let mut found = vec![doc("c.pdf", 5, 1), doc("a.pdf", 5, 1), doc("b.pdf", 9, 2)];
        let none = HashMap::new();
        sort(&mut found, SortKey::Size, true, &none);
        assert_eq!(names(&found), ["a", "c", "b"]);
        // Descending turns the size round, the name of equal sizes stays ascending.
        sort(&mut found, SortKey::Size, false, &none);
        assert_eq!(names(&found), ["b", "a", "c"]);
        sort(&mut found, SortKey::Modified, false, &none);
        assert_eq!(names(&found), ["b", "a", "c"]);
        sort(&mut found, SortKey::Modified, true, &none);
        assert_eq!(names(&found), ["a", "c", "b"]);
    }

    #[test]
    fn the_same_name_in_two_folders_is_ordered_by_path() {
        let mut found = vec![doc("z/Skript.pdf", 1, 0), doc("a/Skript.pdf", 1, 0)];
        sort(&mut found, SortKey::Name, true, &HashMap::new());
        let paths: Vec<&str> = found.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["a/Skript.pdf", "z/Skript.pdf"]);
    }

    #[test]
    fn never_opened_documents_come_last_either_way() {
        let mut found = vec![
            doc("nie.pdf", 1, 0),
            doc("alt.pdf", 1, 0),
            doc("neu.pdf", 1, 0),
            doc("auch nie.pdf", 1, 0),
        ];
        let opened: HashMap<String, u64> =
            [("alt.pdf".to_owned(), 100), ("neu.pdf".to_owned(), 200)].into();
        sort(&mut found, SortKey::LastOpened, false, &opened);
        assert_eq!(names(&found), ["neu", "alt", "auch nie", "nie"]);
        sort(&mut found, SortKey::LastOpened, true, &opened);
        assert_eq!(names(&found), ["alt", "neu", "auch nie", "nie"]);
    }

    #[test]
    fn five_hundred_documents_sort_quickly() {
        let mut found: Vec<CatalogDocument> = (0..500)
            .map(|i| doc(&format!("Ordner {}/Dokument {i}.pdf", i % 10), i, 500 - i))
            .collect();
        let none = HashMap::new();
        let start = std::time::Instant::now();
        for key in [
            SortKey::Name,
            SortKey::Size,
            SortKey::Modified,
            SortKey::LastOpened,
        ] {
            sort(&mut found, key, true, &none);
            sort(&mut found, key, false, &none);
        }
        assert_eq!(found.len(), 500);
        // Eight sorts of 500 documents stay far below a frame even in a debug build.
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
        sort(&mut found, SortKey::Name, true, &none);
        assert_eq!(found[0].name, "Dokument 0");
        assert_eq!(found[2].name, "Dokument 2");
        assert_eq!(found[499].name, "Dokument 499");
    }
}
