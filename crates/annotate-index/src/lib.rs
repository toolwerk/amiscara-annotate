//! Full-text index of a library for Amiscara Annotate.
//!
//! [`TextIndex`] keeps the text of every page of the PDFs in a library in a Tantivy index in
//! a cache folder of the device. It knows no PDF engine and no file access: the caller
//! hands in the page texts (see `annotate-core`, module `index`) and asks for hits.
//!
//! Per PDF the index holds one file entry (path, size, time of change, a failure if the
//! text could not be read) and one entry per page with its text. A new [`TextIndex::put`]
//! of a path replaces everything stored for it.
//!
//! **Search rules:** case and diacritics do not count ("Schatzer" finds "Schätzer"), every
//! word of the query matches as the start of a word ("Konfidenz" finds
//! "Konfidenzintervall"), and all words have to stand on the same page. Hits come per
//! document, documents with more hit pages first. See `docs/index.md`.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tantivy::collector::{Collector, DocSetCollector, SegmentCollector};
use tantivy::columnar::StrColumn;
use tantivy::query::{BooleanQuery, FuzzyTermQuery, Occur, Query, TermQuery};
use tantivy::schema::{
    FAST, Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions, Value,
};
use tantivy::tokenizer::{
    AsciiFoldingFilter, LowerCaser, RemoveLongFilter, SimpleTokenizer, TextAnalyzer,
};
use tantivy::{
    DocAddress, DocId, Index, IndexReader, IndexWriter, ReloadPolicy, Score, SegmentOrdinal,
    SegmentReader, TantivyDocument, Term,
};

/// Version of the layout of the index. A folder with another version is built anew.
pub const SCHEMA_VERSION: u32 = 1;

/// File in the index folder that holds [`SCHEMA_VERSION`].
const VERSION_FILE: &str = "schema-version";

/// Name of the analyzer for page text and queries.
const ANALYZER: &str = "aa_text";

/// Words of this many bytes (UTF-8, before folding) or more are not indexed.
const MAX_WORD_BYTES: usize = 40;

/// Memory of the index writer.
const WRITER_BYTES: usize = 50_000_000;

/// Characters of a snippet before the first hit.
const SNIPPET_BEFORE: usize = 60;

/// Characters of a snippet after the first hit.
const SNIPPET_AFTER: usize = 100;

/// Hit pages per document in [`TextIndex::search`].
pub const PAGES_PER_DOCUMENT: usize = 3;

const KIND_FILE: &str = "file";
const KIND_PAGE: &str = "page";

/// Error of the index. Carries only owned data, so it can cross the FFI boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexError(pub String);

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "index error: {}", self.0)
    }
}

impl std::error::Error for IndexError {}

impl From<tantivy::TantivyError> for IndexError {
    fn from(err: tantivy::TantivyError) -> Self {
        Self(err.to_string())
    }
}

impl From<io::Error> for IndexError {
    fn from(err: io::Error) -> Self {
        Self(err.to_string())
    }
}

/// What the index knows about one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedFile {
    /// Size in bytes when it was indexed.
    pub size: u64,
    /// Time of change when it was indexed, milliseconds since 1970 (`0`: unknown).
    pub modified: u64,
    /// Why its text could not be read, `None` if it is indexed.
    pub failed: Option<String>,
}

/// A range of characters (Unicode scalar values).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharRange {
    pub start: u32,
    pub count: u32,
}

/// One page with a hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageHit {
    /// Page index, starting at 0.
    pub page: u32,
    /// Index of the first character of the first hit in the page text, that is in
    /// `PageText::chars` of the engine.
    pub char_start: u32,
    /// Number of characters of the first hit (the whole word).
    pub char_count: u32,
    /// Text around the first hit, on one line, with `…` where it was cut.
    pub snippet: String,
    /// The hits inside `snippet`, as character ranges of `snippet`.
    pub highlights: Vec<CharRange>,
}

/// The hits of one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentHits {
    /// Path of the file relative to the root of the library.
    pub path: String,
    /// Number of pages with a hit.
    pub page_count: u32,
    /// The first hit pages, at most [`PAGES_PER_DOCUMENT`], ascending.
    pub pages: Vec<PageHit>,
}

/// Result of [`TextIndex::search`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchResult {
    /// Documents with hits, more hit pages first, then by path. At most the number asked for.
    pub documents: Vec<DocumentHits>,
    /// Number of all documents with a hit, also those beyond the limit.
    pub document_count: u32,
    /// Number of all pages with a hit.
    pub page_count: u32,
}

#[derive(Clone, Copy)]
struct Fields {
    kind: Field,
    path: Field,
    page: Field,
    size: Field,
    modified: Field,
    failed: Field,
    text: Field,
}

fn schema() -> (Schema, Fields) {
    let mut builder = Schema::builder();
    let text_options = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(ANALYZER)
                .set_index_option(IndexRecordOption::Basic),
        )
        .set_stored();
    let fields = Fields {
        kind: builder.add_text_field("kind", STRING),
        path: builder.add_text_field("path", STRING | FAST | STORED),
        page: builder.add_u64_field("page", FAST | STORED),
        size: builder.add_u64_field("size", STORED),
        modified: builder.add_u64_field("modified", STORED),
        failed: builder.add_text_field("failed", STORED),
        text: builder.add_text_field("text", text_options),
    };
    (builder.build(), fields)
}

fn analyzer() -> TextAnalyzer {
    TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(RemoveLongFilter::limit(MAX_WORD_BYTES))
        .filter(LowerCaser)
        .filter(AsciiFoldingFilter)
        .build()
}

/// Full-text index of one library in a folder of its own. See the [crate docs](crate).
///
/// `Send + Sync`: one thread writes, any thread searches.
pub struct TextIndex {
    fields: Fields,
    /// `None` only while dropping.
    writer: Mutex<Option<IndexWriter>>,
    reader: IndexReader,
}

impl fmt::Debug for TextIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextIndex").finish_non_exhaustive()
    }
}

impl TextIndex {
    /// Opens the index in `dir` and creates the folder if needed.
    ///
    /// The folder belongs to the index alone: if its `schema-version` is missing or differs
    /// from [`SCHEMA_VERSION`], or the index in it cannot be opened, everything in it is
    /// deleted and the index starts empty.
    pub fn open(dir: &Path) -> Result<Self, IndexError> {
        fs::create_dir_all(dir)?;
        if let Some(index) = Self::open_existing(dir)? {
            match Self::start(&index) {
                Ok(this) => return Ok(this),
                // Another writer holds the folder, or the disk answers with an error that
                // may pass (no access yet, full, too many files): never clear for that.
                Err(
                    err @ (tantivy::TantivyError::LockFailure(..)
                    | tantivy::TantivyError::IoError(_)),
                ) => return Err(err.into()),
                // A missing or broken segment shows only here: build anew below.
                Err(_) => {}
            }
        }
        clear(dir)?;
        let (schema, _) = schema();
        let index = Index::create_in_dir(dir, schema)?;
        fs::write(dir.join(VERSION_FILE), SCHEMA_VERSION.to_string())?;
        Ok(Self::start(&index)?)
    }

    /// Writer and reader of an opened index.
    fn start(index: &Index) -> tantivy::Result<Self> {
        index.tokenizers().register(ANALYZER, analyzer());
        let (_, fields) = schema();
        let writer = index.writer_with_num_threads(1, WRITER_BYTES)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()?;
        Ok(Self {
            fields,
            writer: Mutex::new(Some(writer)),
            reader,
        })
    }

    /// The index in `dir` if it has the current version and the expected fields.
    /// `None` means: build anew. An error reading `schema-version` other than "missing"
    /// may pass and is returned instead, so the index is not thrown away for it.
    fn open_existing(dir: &Path) -> Result<Option<Index>, IndexError> {
        let version = match fs::read(dir.join(VERSION_FILE)) {
            Ok(version) => version,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        if String::from_utf8_lossy(&version).trim() != SCHEMA_VERSION.to_string() {
            return Ok(None);
        }
        let index = match Index::open_in_dir(dir) {
            Ok(index) => index,
            Err(err @ tantivy::TantivyError::IoError(_)) => return Err(err.into()),
            Err(_) => return Ok(None),
        };
        let (expected, _) = schema();
        Ok((index.schema() == expected).then_some(index))
    }

    fn writer(&self) -> MutexGuard<'_, Option<IndexWriter>> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Commits and makes the change visible to searches.
    fn commit(&self, writer: &mut IndexWriter) -> Result<(), IndexError> {
        writer.commit()?;
        self.reader.reload()?;
        Ok(())
    }

    fn file_document(&self, path: &str, size: u64, modified: u64) -> TantivyDocument {
        let mut doc = TantivyDocument::default();
        doc.add_text(self.fields.kind, KIND_FILE);
        doc.add_text(self.fields.path, path);
        doc.add_u64(self.fields.size, size);
        doc.add_u64(self.fields.modified, modified);
        doc
    }

    /// Stores the text of the file at `path`, one string per page, and replaces what was
    /// stored for it before.
    pub fn put(
        &self,
        path: &str,
        size: u64,
        modified: u64,
        pages: &[String],
    ) -> Result<(), IndexError> {
        let mut guard = self.writer();
        let writer = guard
            .as_mut()
            .ok_or_else(|| IndexError("index closed".into()))?;
        writer.delete_term(Term::from_field_text(self.fields.path, path));
        writer.add_document(self.file_document(path, size, modified))?;
        for (page, text) in pages.iter().enumerate() {
            let mut doc = TantivyDocument::default();
            doc.add_text(self.fields.kind, KIND_PAGE);
            doc.add_text(self.fields.path, path);
            doc.add_u64(self.fields.page, page as u64);
            doc.add_text(self.fields.text, text);
            writer.add_document(doc)?;
        }
        self.commit(writer)
    }

    /// Notes that the text of the file at `path` cannot be read, with the reason, and
    /// drops what was stored for it before.
    pub fn put_failed(
        &self,
        path: &str,
        size: u64,
        modified: u64,
        reason: &str,
    ) -> Result<(), IndexError> {
        let mut guard = self.writer();
        let writer = guard
            .as_mut()
            .ok_or_else(|| IndexError("index closed".into()))?;
        writer.delete_term(Term::from_field_text(self.fields.path, path));
        let mut doc = self.file_document(path, size, modified);
        doc.add_text(self.fields.failed, reason);
        writer.add_document(doc)?;
        self.commit(writer)
    }

    /// Drops everything stored for the file at `path`.
    pub fn remove(&self, path: &str) -> Result<(), IndexError> {
        let mut guard = self.writer();
        let writer = guard
            .as_mut()
            .ok_or_else(|| IndexError("index closed".into()))?;
        writer.delete_term(Term::from_field_text(self.fields.path, path));
        self.commit(writer)
    }

    /// All files the index knows, by path.
    pub fn files(&self) -> Result<BTreeMap<String, IndexedFile>, IndexError> {
        let searcher = self.reader.searcher();
        let query = TermQuery::new(
            Term::from_field_text(self.fields.kind, KIND_FILE),
            IndexRecordOption::Basic,
        );
        let mut files = BTreeMap::new();
        for address in searcher.search(&query, &DocSetCollector)? {
            let doc: TantivyDocument = searcher.doc(address)?;
            let Some(path) = doc.get_first(self.fields.path).and_then(|v| v.as_str()) else {
                continue;
            };
            let number = |field| doc.get_first(field).and_then(|v| v.as_u64()).unwrap_or(0);
            files.insert(
                path.to_owned(),
                IndexedFile {
                    size: number(self.fields.size),
                    modified: number(self.fields.modified),
                    failed: doc
                        .get_first(self.fields.failed)
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                },
            );
        }
        Ok(files)
    }

    /// The words of `query` as the index sees them, without repeats. `None` if a word is
    /// too long for the index, so no page can hold it.
    fn words(query: &str) -> Option<Vec<String>> {
        let mut analyzer = TextAnalyzer::builder(SimpleTokenizer::default())
            .filter(LowerCaser)
            .filter(AsciiFoldingFilter)
            .build();
        let mut stream = analyzer.token_stream(query);
        let mut words: Vec<String> = Vec::new();
        while let Some(token) = stream.next() {
            // The same measure as `RemoveLongFilter` on the page text: original bytes.
            if token.offset_to - token.offset_from >= MAX_WORD_BYTES {
                return None;
            }
            if !words.contains(&token.text) {
                words.push(token.text.clone());
            }
        }
        Some(words)
    }

    /// Query for pages that hold every word as the start of a word.
    fn query(&self, words: &[String], path: Option<&str>) -> BooleanQuery {
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = words
            .iter()
            .map(|word| {
                let term = Term::from_field_text(self.fields.text, word);
                (
                    Occur::Must,
                    Box::new(FuzzyTermQuery::new_prefix(term, 0, false)) as Box<dyn Query>,
                )
            })
            .collect();
        if let Some(path) = path {
            clauses.push((
                Occur::Must,
                Box::new(TermQuery::new(
                    Term::from_field_text(self.fields.path, path),
                    IndexRecordOption::Basic,
                )),
            ));
        }
        BooleanQuery::new(clauses)
    }

    /// Hit pages of `words`, by path.
    fn hit_pages(
        &self,
        searcher: &tantivy::Searcher,
        words: &[String],
        path: Option<&str>,
    ) -> Result<HashMap<String, Vec<(u32, DocAddress)>>, IndexError> {
        let query = self.query(words, path);
        Ok(searcher.search(&query, &PageCollector)?)
    }

    /// Searches every page of the library. Returns up to `max_documents` documents with
    /// their first [`PAGES_PER_DOCUMENT`] hit pages. An empty query finds nothing.
    pub fn search(&self, query: &str, max_documents: usize) -> Result<SearchResult, IndexError> {
        let Some(words) = Self::words(query).filter(|words| !words.is_empty()) else {
            return Ok(SearchResult::default());
        };
        let searcher = self.reader.searcher();
        let hits = self.hit_pages(&searcher, &words, None)?;
        let page_count = hits.values().map(Vec::len).sum::<usize>();
        let mut documents: Vec<(String, Vec<(u32, DocAddress)>)> = hits.into_iter().collect();
        documents.sort_by(|(a_path, a), (b_path, b)| {
            b.len().cmp(&a.len()).then_with(|| a_path.cmp(b_path))
        });
        let document_count = documents.len();
        let mut result = Vec::new();
        for (path, mut pages) in documents.into_iter().take(max_documents) {
            pages.sort_by_key(|(page, _)| *page);
            let mut shown = Vec::new();
            for &(page, address) in pages.iter().take(PAGES_PER_DOCUMENT) {
                shown.push(self.page_hit(&searcher, page, address, &words)?);
            }
            result.push(DocumentHits {
                path,
                page_count: to_u32(pages.len()),
                pages: shown,
            });
        }
        Ok(SearchResult {
            documents: result,
            document_count: to_u32(document_count),
            page_count: to_u32(page_count),
        })
    }

    /// Searches one document. Returns all hit pages, ascending.
    pub fn search_document(&self, query: &str, path: &str) -> Result<Vec<PageHit>, IndexError> {
        let Some(words) = Self::words(query).filter(|words| !words.is_empty()) else {
            return Ok(Vec::new());
        };
        let searcher = self.reader.searcher();
        let mut pages = self
            .hit_pages(&searcher, &words, Some(path))?
            .remove(path)
            .unwrap_or_default();
        pages.sort_by_key(|(page, _)| *page);
        pages
            .into_iter()
            .map(|(page, address)| self.page_hit(&searcher, page, address, &words))
            .collect()
    }

    fn page_hit(
        &self,
        searcher: &tantivy::Searcher,
        page: u32,
        address: DocAddress,
        words: &[String],
    ) -> Result<PageHit, IndexError> {
        let doc: TantivyDocument = searcher.doc(address)?;
        let text = doc
            .get_first(self.fields.text)
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        Ok(page_hit(page, text, words))
    }
}

impl Drop for TextIndex {
    /// Waits for the merges of the writer: they run on threads of their own and would
    /// otherwise still write into the folder, for example while a new index clears it.
    fn drop(&mut self) {
        let writer = self
            .writer
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(writer) = writer {
            let _ = writer.wait_merging_threads();
        }
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Deletes everything inside `dir`, not `dir` itself.
fn clear(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path: PathBuf = entry?.path();
        if path.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Words of a page text that start with one of `words`, as character ranges.
fn matches(text: &str, words: &[String]) -> Vec<CharRange> {
    let mut analyzer = analyzer();
    let mut stream = analyzer.token_stream(text);
    let mut found = Vec::new();
    // Byte offsets come in ascending order: count characters as we go.
    let mut chars_before = 0usize;
    let mut bytes_before = 0usize;
    while let Some(token) = stream.next() {
        if !words
            .iter()
            .any(|word| token.text.starts_with(word.as_str()))
        {
            continue;
        }
        let (Some(gap), Some(word)) = (
            text.get(bytes_before..token.offset_from),
            text.get(token.offset_from..token.offset_to),
        ) else {
            continue;
        };
        chars_before += gap.chars().count();
        bytes_before = token.offset_from;
        found.push(CharRange {
            start: to_u32(chars_before),
            count: to_u32(word.chars().count()),
        });
    }
    found
}

/// Hit of one page: the first match, a snippet around it and every match in the snippet.
fn page_hit(page: u32, text: &str, words: &[String]) -> PageHit {
    let found = matches(text, words);
    let chars: Vec<char> = text
        .chars()
        .map(|c| {
            if c.is_whitespace() || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let first = found
        .first()
        .copied()
        .unwrap_or(CharRange { start: 0, count: 0 });
    let hit_start = first.start as usize;
    let hit_end = hit_start + first.count as usize;

    // The window is cut at spaces, not inside a word.
    let mut start = hit_start.saturating_sub(SNIPPET_BEFORE);
    if start > 0
        && chars[start - 1] != ' '
        && let Some(space) = chars[start..hit_start].iter().position(|&c| c == ' ')
    {
        start += space + 1;
    }
    let mut end = (hit_end + SNIPPET_AFTER).min(chars.len());
    if end < chars.len()
        && chars[end] != ' '
        && let Some(space) = chars[hit_end..end].iter().rposition(|&c| c == ' ')
    {
        end = hit_end + space;
    }
    let lead = if start > 0 { "…" } else { "" };
    let tail = if end < chars.len() { "…" } else { "" };
    // Spaces at the edges of the window are left out.
    while start < hit_start && chars[start] == ' ' {
        start += 1;
    }
    while end > hit_end && chars[end - 1] == ' ' {
        end -= 1;
    }
    let body: String = chars[start..end].iter().collect();
    let snippet = format!("{lead}{body}{tail}");
    let shift = lead.chars().count();
    let highlights = found
        .iter()
        .filter(|hit| hit.start as usize >= start && (hit.start + hit.count) as usize <= end)
        .map(|hit| CharRange {
            start: to_u32(hit.start as usize - start + shift),
            count: hit.count,
        })
        .collect();

    PageHit {
        page,
        char_start: first.start,
        char_count: first.count,
        snippet,
        highlights,
    }
}

/// Collects every matching page as (path, page, address), grouped by path.
struct PageCollector;

struct PageSegmentCollector {
    segment: SegmentOrdinal,
    paths: Option<StrColumn>,
    pages: tantivy::columnar::Column<u64>,
    /// Hits per term ordinal of `path`.
    hits: HashMap<u64, Vec<(u32, DocAddress)>>,
}

impl Collector for PageCollector {
    type Fruit = HashMap<String, Vec<(u32, DocAddress)>>;
    type Child = PageSegmentCollector;

    fn for_segment(
        &self,
        segment: SegmentOrdinal,
        reader: &SegmentReader,
    ) -> tantivy::Result<Self::Child> {
        Ok(PageSegmentCollector {
            segment,
            paths: reader.fast_fields().str("path")?,
            pages: reader.fast_fields().u64("page")?,
            hits: HashMap::new(),
        })
    }

    fn requires_scoring(&self) -> bool {
        false
    }

    fn merge_fruits(&self, fruits: Vec<Self::Fruit>) -> tantivy::Result<Self::Fruit> {
        let mut merged: Self::Fruit = HashMap::new();
        for fruit in fruits {
            for (path, mut pages) in fruit {
                merged.entry(path).or_default().append(&mut pages);
            }
        }
        Ok(merged)
    }
}

impl SegmentCollector for PageSegmentCollector {
    type Fruit = HashMap<String, Vec<(u32, DocAddress)>>;

    fn collect(&mut self, doc: DocId, _score: Score) {
        let Some(paths) = &self.paths else {
            return;
        };
        let (Some(ord), Some(page)) = (paths.term_ords(doc).next(), self.pages.first(doc)) else {
            return;
        };
        self.hits.entry(ord).or_default().push((
            u32::try_from(page).unwrap_or(u32::MAX),
            DocAddress::new(self.segment, doc),
        ));
    }

    fn harvest(self) -> Self::Fruit {
        let mut fruit = HashMap::new();
        let Some(paths) = self.paths else {
            return fruit;
        };
        let mut path = String::new();
        for (ord, pages) in self.hits {
            path.clear();
            if paths.ord_to_str(ord, &mut path).unwrap_or(false) {
                fruit.insert(path.clone(), pages);
            }
        }
        fruit
    }
}
