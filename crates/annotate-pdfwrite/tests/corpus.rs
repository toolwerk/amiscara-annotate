//! One highlight appended to every PDF of the test corpus (`tests/corpus/pdf`, loaded by
//! `scripts/fetch-corpus.sh`). The copies go to `corpus/` in `AMISCARA_EMBED_OUT`, else in
//! `target/einbetten`, in the folders of the corpus; `scripts/check.sh` checks each with
//! `qpdf --check` against the original (step
//! "Einbetten", `docs/einbetten.md`). Encrypted files are left out: the crate refuses them.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use annotate_pdfwrite::{EmbedAnnotation, EmbedShape, TextMarkup, WriteError, append_annotations};

fn pdfs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            pdfs(&path, out)?;
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            out.push(path);
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs the corpus, runs in scripts/check.sh"]
fn a_highlight_goes_into_every_corpus_pdf() -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus = root.join("tests/corpus/pdf");
    if !corpus.is_dir() {
        return Err(format!(
            "{} is missing: run scripts/fetch-corpus.sh",
            corpus.display()
        )
        .into());
    }
    let out = std::env::var_os("AMISCARA_EMBED_OUT")
        .map_or_else(|| root.join("target/einbetten"), PathBuf::from)
        .join("corpus");
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out)?;
    let mut files = Vec::new();
    pdfs(&corpus, &mut files)?;
    files.sort();
    let highlight = EmbedAnnotation {
        page: 0,
        nm: "aa-0193a0000000700080000000000000aa".into(),
        author: None,
        modified: Some("2026-12-07T10:41:05Z".into()),
        color: [1.0, 0.84, 0.04],
        opacity: 0.4,
        contents: Some("Eingebettet über den **Korpus**.".into()),
        subject: None,
        shape: EmbedShape::Markup {
            kind: TextMarkup::Highlight,
            quads: vec![[72.0, 120.0, 220.0, 120.0, 72.0, 100.0, 220.0, 100.0]],
        },
    };
    let mut problems = Vec::new();
    let mut written = 0;
    for file in &files {
        let relative = file.strip_prefix(&corpus)?;
        let bytes = fs::read(file)?;
        match append_annotations(&bytes, std::slice::from_ref(&highlight)) {
            Ok(copy) => {
                if !copy.starts_with(&bytes) {
                    problems.push(format!("{}: the original is no prefix", relative.display()));
                }
                let doc = lopdf::Document::load_mem(&copy)?;
                let page = *doc.get_pages().get(&1).ok_or("no page")?;
                let found = doc.get_page_annotations(page)?.iter().any(|annotation| {
                    matches!(annotation.get(b"NM"), Ok(lopdf::Object::String(nm, _)) if *nm == highlight.nm.as_bytes())
                });
                if !found {
                    problems.push(format!(
                        "{}: the highlight is not on page 1",
                        relative.display()
                    ));
                }
                let target = out.join(relative);
                if let Some(folder) = target.parent() {
                    fs::create_dir_all(folder)?;
                }
                fs::write(target, copy)?;
                written += 1;
            }
            Err(WriteError::Encrypted) => println!("{}: encrypted, left out", relative.display()),
            Err(err) => problems.push(format!("{}: {err}", relative.display())),
        }
    }
    println!(
        "{written} of {} files written to {}",
        files.len(),
        out.display()
    );
    assert!(written > 0, "no file written");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}
