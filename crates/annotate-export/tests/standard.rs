//! The standard template against the expected Markdown in `tests/standard.md`: front matter
//! for a note vault, source of the document, quotes with page link, meaning, tags, notes,
//! orphaned and suggested annotations (`docs/export.md`).
//!
//! After a deliberate change of the template, `UPDATE_EXPECTED=1 cargo test -p
//! annotate-export --test standard` writes the file anew.

use annotate_export::{ExportAnnotation, ExportDocument, STANDARD_TEMPLATE, Template};

fn document() -> ExportDocument {
    let link = |page: u32, annot: &str| {
        format!(
            "amiscara-annotate://open?lib=0190a0b0-0000-7000-8000-000000000001\
             &doc=0190a0b0-0000-7000-8000-000000000002&page={page}&annot={annot}"
        )
    };
    ExportDocument {
        title: "Statistik für Sozialwissenschaften: \"Kap. 3\"".into(),
        authors: "M. Weber".into(),
        file: "Statistik Kap 3.pdf".into(),
        link: "amiscara-annotate://open?lib=0190a0b0-0000-7000-8000-000000000001\
               &doc=0190a0b0-0000-7000-8000-000000000002"
            .into(),
        date: "2026-12-07".into(),
        annotations: vec![
            ExportAnnotation {
                quote: "Ein Konfidenzintervall gibt einen Bereich an,\nder den wahren Parameter überdeckt."
                    .into(),
                page: Some(47),
                color: "#FFD60A".into(),
                color_meaning: "Wichtig".into(),
                tags: vec!["klausur".into()],
                date: "2026-12-01".into(),
                link: link(47, "0190a0b0-0000-7000-8000-00000000000a"),
                ..ExportAnnotation::default()
            },
            ExportAnnotation {
                quote: "Das Konfidenzniveau beschreibt das Verfahren.".into(),
                note: "Typische Prüfungsfrage.\n\n- nicht: **mit 95 %** liegt μ darin".into(),
                page: Some(47),
                color: "#30D158".into(),
                color_meaning: "Definition".into(),
                tags: vec!["klausur".into(), "kapitel drei".into()],
                author: "Lena".into(),
                date: "2026-12-02".into(),
                link: link(47, "0190a0b0-0000-7000-8000-00000000000b"),
                ..ExportAnnotation::default()
            },
            ExportAnnotation {
                note: "Verbindung zu Kap. 2.4 prüfen.".into(),
                page: Some(48),
                color: "#BF5AF2".into(),
                date: "2026-12-03".into(),
                link: link(48, "0190a0b0-0000-7000-8000-00000000000c"),
                generator: "Ollama".into(),
                ..ExportAnnotation::default()
            },
            ExportAnnotation {
                quote: "Es enthält μ entweder oder nicht.".into(),
                page: Some(49),
                color: "#FF453A".into(),
                color_meaning: "Widerspruch".into(),
                date: "2026-12-04".into(),
                link: link(49, "0190a0b0-0000-7000-8000-00000000000d"),
                orphaned: true,
                ..ExportAnnotation::default()
            },
        ],
        quotes_withheld: false,
    }
}

#[test]
fn the_standard_template_writes_the_expected_markdown() {
    let template = Template::parse(STANDARD_TEMPLATE).expect("standard template");
    let written = template.render(&document());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/standard.md");
    if std::env::var_os("UPDATE_EXPECTED").is_some() {
        std::fs::write(path, &written).expect("write expected");
    }
    let expected = std::fs::read_to_string(path).expect("expected file");
    assert_eq!(written, expected);
}

#[test]
fn a_document_without_authors_annotations_or_tags_stays_valid() {
    let template = Template::parse(STANDARD_TEMPLATE).expect("standard template");
    let document = ExportDocument {
        title: "Leer".into(),
        file: "Leer.pdf".into(),
        date: "2026-12-07".into(),
        ..ExportDocument::default()
    };
    let written = template.render(&document);
    assert_eq!(
        written,
        "---\ntitle: \"Leer\"\nsource: \"\"\nfile: \"Leer.pdf\"\ntags:\nexported: 2026-12-07\n---\n\n\
         # Leer\n\nQuelle: Leer ([Leer.pdf]())\n\n"
    );
}
