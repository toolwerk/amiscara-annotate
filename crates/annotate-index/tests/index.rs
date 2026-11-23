//! Tests of the text index: search rules, replacing and removing files, snippets and the
//! rebuild of a folder with another schema version.

use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use annotate_index::{CharRange, IndexedFile, SCHEMA_VERSION, TextIndex};

type TestResult = Result<(), Box<dyn Error>>;

/// A folder of its own in the temp folder, removed again when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "amiscara-annotate-index-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pages(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| (*t).to_owned()).collect()
}

fn paths(index: &TextIndex, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
    Ok(index
        .search(query, 100)?
        .documents
        .into_iter()
        .map(|d| d.path)
        .collect())
}

#[test]
fn finds_words_ignoring_case_and_diacritics() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put(
        "a.pdf",
        10,
        1,
        &pages(&["Der Schätzer ist erwartungstreu."]),
    )?;
    index.put("b.pdf", 10, 1, &pages(&["Nichts davon."]))?;
    assert_eq!(paths(&index, "schatzer")?, ["a.pdf"]);
    assert_eq!(paths(&index, "SCHÄTZER")?, ["a.pdf"]);
    assert_eq!(paths(&index, "Erwartungstreu")?, ["a.pdf"]);
    Ok(())
}

#[test]
fn a_word_matches_as_the_start_of_a_word() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put(
        "a.pdf",
        1,
        1,
        &pages(&["Das Konfidenzintervall wird breiter."]),
    )?;
    assert_eq!(paths(&index, "Konfidenz")?, ["a.pdf"]);
    assert!(paths(&index, "intervall")?.is_empty(), "only word starts");
    Ok(())
}

#[test]
fn all_words_have_to_stand_on_the_same_page() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put("split.pdf", 1, 1, &pages(&["Alpha hier", "Beta dort"]))?;
    index.put("both.pdf", 1, 1, &pages(&["Alpha und Beta"]))?;
    assert_eq!(paths(&index, "alpha beta")?, ["both.pdf"]);
    Ok(())
}

#[test]
fn an_empty_query_finds_nothing() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put("a.pdf", 1, 1, &pages(&["Text"]))?;
    let result = index.search("  ,; ", 10)?;
    assert!(result.documents.is_empty());
    assert_eq!((result.document_count, result.page_count), (0, 0));
    assert!(index.search_document("", "a.pdf")?.is_empty());
    Ok(())
}

#[test]
fn documents_with_more_hit_pages_come_first_and_are_limited() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put("b.pdf", 1, 1, &pages(&["Wort", "Wort", "leer"]))?;
    index.put("a.pdf", 1, 1, &pages(&["Wort"]))?;
    index.put("c.pdf", 1, 1, &pages(&["Wort"]))?;
    index.put(
        "many.pdf",
        1,
        1,
        &pages(&["Wort", "leer", "Wort", "Wort", "Wort", "Wort"]),
    )?;

    let result = index.search("wort", 3)?;
    assert_eq!(result.document_count, 4);
    assert_eq!(result.page_count, 9);
    let found: Vec<_> = result
        .documents
        .iter()
        .map(|d| (d.path.as_str(), d.page_count))
        .collect();
    assert_eq!(found, [("many.pdf", 5), ("b.pdf", 2), ("a.pdf", 1)]);
    let shown: Vec<_> = result.documents[0].pages.iter().map(|p| p.page).collect();
    assert_eq!(shown, [0, 2, 3], "first three hit pages, ascending");

    let all: Vec<_> = index
        .search_document("wort", "many.pdf")?
        .iter()
        .map(|p| p.page)
        .collect();
    assert_eq!(all, [0, 2, 3, 4, 5]);
    Ok(())
}

#[test]
fn put_replaces_and_remove_drops_a_file() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put("a.pdf", 1, 1, &pages(&["altes Wort"]))?;
    index.put("a.pdf", 2, 2, &pages(&["neues Wort"]))?;
    assert!(paths(&index, "altes")?.is_empty());
    assert_eq!(paths(&index, "neues")?, ["a.pdf"]);
    assert_eq!(
        index.files()?.get("a.pdf"),
        Some(&IndexedFile {
            size: 2,
            modified: 2,
            failed: None
        })
    );

    index.remove("a.pdf")?;
    assert!(paths(&index, "neues")?.is_empty());
    assert!(index.files()?.is_empty());
    Ok(())
}

#[test]
fn a_failed_file_is_remembered_without_text() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put("a.pdf", 1, 1, &pages(&["Wort"]))?;
    index.put_failed("a.pdf", 3, 4, "password")?;
    assert!(paths(&index, "wort")?.is_empty());
    assert_eq!(
        index.files()?.get("a.pdf"),
        Some(&IndexedFile {
            size: 3,
            modified: 4,
            failed: Some("password".into())
        })
    );
    Ok(())
}

#[test]
fn the_index_survives_reopening() -> TestResult {
    let dir = TempDir::new();
    {
        let index = TextIndex::open(&dir.0)?;
        index.put("a.pdf", 5, 6, &pages(&["bleibt"]))?;
    }
    let index = TextIndex::open(&dir.0)?;
    assert_eq!(paths(&index, "bleibt")?, ["a.pdf"]);
    assert_eq!(index.files()?.len(), 1);
    Ok(())
}

#[test]
fn another_schema_version_rebuilds_the_folder() -> TestResult {
    let dir = TempDir::new();
    {
        let index = TextIndex::open(&dir.0)?;
        index.put("a.pdf", 1, 1, &pages(&["weg"]))?;
    }
    std::fs::write(dir.0.join("schema-version"), "0")?;
    std::fs::write(dir.0.join("stray"), "x")?;
    let index = TextIndex::open(&dir.0)?;
    assert!(index.files()?.is_empty());
    assert!(!dir.0.join("stray").exists(), "folder cleared");
    assert_eq!(
        std::fs::read_to_string(dir.0.join("schema-version"))?,
        SCHEMA_VERSION.to_string()
    );
    Ok(())
}

#[test]
fn a_broken_index_is_rebuilt() -> TestResult {
    let dir = TempDir::new();
    {
        let index = TextIndex::open(&dir.0)?;
        index.put("a.pdf", 1, 1, &pages(&["weg"]))?;
    }
    std::fs::write(dir.0.join("meta.json"), "kaputt")?;
    let index = TextIndex::open(&dir.0)?;
    assert!(index.files()?.is_empty());
    index.put("b.pdf", 1, 1, &pages(&["neu"]))?;
    assert_eq!(paths(&index, "neu")?, ["b.pdf"]);
    Ok(())
}

#[test]
fn a_missing_segment_file_rebuilds_the_index() -> TestResult {
    let dir = TempDir::new();
    {
        let index = TextIndex::open(&dir.0)?;
        index.put("a.pdf", 1, 1, &pages(&["weg"]))?;
    }
    for entry in std::fs::read_dir(&dir.0)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !name.starts_with('.') && name != "meta.json" && name != "schema-version" {
            std::fs::remove_file(&path)?;
        }
    }
    let index = TextIndex::open(&dir.0)?;
    assert!(index.files()?.is_empty());
    index.put("b.pdf", 1, 1, &pages(&["neu"]))?;
    assert_eq!(paths(&index, "neu")?, ["b.pdf"]);
    Ok(())
}

#[test]
fn a_query_word_too_long_for_the_index_finds_nothing() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    let long = "a".repeat(40);
    index.put("a.pdf", 1, 1, &pages(&[&format!("Wort {long}")]))?;
    assert!(paths(&index, &format!("Wort {long}"))?.is_empty());
    assert!(
        paths(&index, &"a".repeat(39))?.is_empty(),
        "40 bytes not indexed"
    );
    assert_eq!(paths(&index, "Wort")?, ["a.pdf"]);
    Ok(())
}

#[test]
fn a_hit_carries_its_position_snippet_and_highlights() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    index.put(
        "a.pdf",
        1,
        1,
        &pages(&["Erste Zeile\r\nÜber Schätzer und schätzen."]),
    )?;
    let hit = &index.search("schatz", 10)?.documents[0].pages[0];
    assert_eq!(hit.page, 0);
    // "Erste Zeile\r\nÜber " has 18 characters.
    assert_eq!((hit.char_start, hit.char_count), (18, 8));
    assert_eq!(hit.snippet, "Erste Zeile  Über Schätzer und schätzen.");
    assert_eq!(
        hit.highlights,
        [
            CharRange {
                start: 18,
                count: 8
            },
            CharRange {
                start: 31,
                count: 8
            }
        ]
    );
    Ok(())
}

#[test]
fn a_long_page_is_cut_at_spaces() -> TestResult {
    let dir = TempDir::new();
    let index = TextIndex::open(&dir.0)?;
    let before = "vorher ".repeat(20);
    let after = " nachher".repeat(30);
    let text = format!("{before}Treffer{after}");
    index.put("a.pdf", 1, 1, &[text])?;
    let hit = &index.search("treffer", 10)?.documents[0].pages[0];
    assert_eq!(hit.char_start, 140);
    assert!(hit.snippet.starts_with("…vorher "), "{}", hit.snippet);
    assert!(hit.snippet.ends_with(" nachher…"), "{}", hit.snippet);
    let chars: Vec<char> = hit.snippet.chars().collect();
    let [mark] = hit.highlights[..] else {
        return Err(format!("one highlight expected: {:?}", hit.highlights).into());
    };
    let marked: String = chars[mark.start as usize..(mark.start + mark.count) as usize]
        .iter()
        .collect();
    assert_eq!(marked, "Treffer");
    // 60 characters before the hit at most, plus the mark.
    assert!(mark.start <= 61, "{}", mark.start);
    Ok(())
}
