//! Appending annotations to PDFs built here with lopdf, then reading them again.

use std::collections::BTreeMap;
use std::error::Error;

use annotate_pdfwrite::{
    BASE_KEY, DOC_ID_KEY, EmbedAnnotation, EmbedPoint, EmbedShape, EmbedStroke, EmbedUpdate,
    InkPen, PREV_KEY, Removal, TextMarkup, WriteError, append_annotations, cut_last, embed_update,
    inspect, own_base, remove_own,
};
use lopdf::IncrementalDocument;
use lopdf::encryption::{EncryptionState, EncryptionVersion, Permissions};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use sha2::{Digest, Sha256};

type TestResult = Result<(), Box<dyn Error>>;

/// How the test PDF lists the annotations of its first page.
#[derive(Clone, Copy)]
enum Annots {
    None,
    Direct,
    Reference,
}

/// A PDF with `pages` pages of 600 by 800 points, the first turned by `rotate`, with one
/// annotation already on the first page listed as `annots`.
fn pdf(pages: u32, rotate: Option<i64>, annots: Annots) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut doc = Document::with_version("1.7");
    let tree = doc.new_object_id();
    let content = doc.add_object(Stream::new(
        Dictionary::new(),
        b"BT /F1 12 Tf 72 700 Td (Ein Wort hier) Tj ET".to_vec(),
    ));
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let existing = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Square",
        "Rect" => vec![10.into(), 10.into(), 20.into(), 20.into()],
        "NM" => Object::string_literal("old"),
    });
    let mut kids = Vec::new();
    for index in 0..pages {
        let mut page = dictionary! {
            "Type" => "Page",
            "Parent" => tree,
            "Contents" => content,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        };
        if index == 0 {
            if let Some(rotate) = rotate {
                page.set("Rotate", rotate);
            }
            match annots {
                Annots::None => {}
                Annots::Direct => page.set("Annots", vec![Object::from(existing)]),
                Annots::Reference => {
                    let array = doc.add_object(vec![Object::from(existing)]);
                    page.set("Annots", array);
                }
            }
        }
        kids.push(Object::from(doc.add_object(page)));
    }
    doc.objects.insert(
        tree,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => i64::from(pages),
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(bytes)
}

fn item(page: u32, nm: &str, shape: EmbedShape) -> EmbedAnnotation {
    EmbedAnnotation {
        page,
        nm: nm.into(),
        author: Some("Jörg".into()),
        modified: Some("2026-12-07T10:41:05Z".into()),
        color: [1.0, 0.84, 0.04],
        opacity: 1.0,
        contents: Some("Hier **nachrechnen**.".into()),
        subject: None,
        shape,
    }
}

fn point(x: f64, y: f64, pressure: f64) -> EmbedPoint {
    EmbedPoint {
        x,
        y,
        pressure,
        azimuth: 0.5,
    }
}

/// One annotation of every kind on page `page`.
fn every_kind(page: u32) -> Vec<EmbedAnnotation> {
    let quad = [72.0, 714.0, 150.0, 714.0, 72.0, 698.0, 150.0, 698.0];
    let mut items = Vec::new();
    for (nm, kind) in [
        ("aa-highlight", TextMarkup::Highlight),
        ("aa-underline", TextMarkup::Underline),
        ("aa-strikeout", TextMarkup::StrikeOut),
        ("aa-squiggly", TextMarkup::Squiggly),
    ] {
        items.push(item(
            page,
            nm,
            EmbedShape::Markup {
                kind,
                quads: vec![quad],
            },
        ));
    }
    items.push(item(
        page,
        "aa-note",
        EmbedShape::Note { x: 300.0, y: 600.0 },
    ));
    let mut textbox = item(
        page,
        "aa-textbox",
        EmbedShape::TextBox {
            rect: [72.0, 500.0, 252.0, 536.0],
            font_size: 12.0,
        },
    );
    textbox.contents = Some("Klausur (Kapitel 3) über Ränder".into());
    items.push(textbox);
    for (nm, ellipse) in [("aa-rect", false), ("aa-ellipse", true)] {
        items.push(item(
            page,
            nm,
            EmbedShape::Rect {
                rect: [100.0, 300.0, 172.0, 348.0],
                width: 2.0,
                ellipse,
            },
        ));
    }
    for (nm, arrow) in [("aa-line", false), ("aa-arrow", true)] {
        items.push(item(
            page,
            nm,
            EmbedShape::Line {
                line: [72.0, 200.0, 144.0, 230.0],
                width: 2.0,
                arrow,
            },
        ));
    }
    for (nm, pen) in [
        ("aa-pen", InkPen::Pen),
        ("aa-marker", InkPen::Marker),
        ("aa-fountain", InkPen::Fountain),
    ] {
        let mut ink = item(
            page,
            nm,
            EmbedShape::Ink {
                strokes: vec![EmbedStroke {
                    points: vec![
                        point(300.0, 100.0, 1.0),
                        point(320.0, 110.0, 0.6),
                        point(340.0, 100.0, 0.8),
                    ],
                    width: 4.0,
                    height: if pen == InkPen::Marker { 1.0 } else { 4.0 },
                }],
                pen,
            },
        );
        ink.contents = None;
        ink.opacity = if pen == InkPen::Marker { 0.4 } else { 1.0 };
        items.push(ink);
    }
    items
}

/// The annotation dictionaries of the page `number` (from 1) of `doc`, by `/NM`.
fn annotations(
    doc: &Document,
    number: u32,
) -> Result<BTreeMap<String, Dictionary>, Box<dyn Error>> {
    let page = *doc.get_pages().get(&number).ok_or("no page")?;
    let mut out = BTreeMap::new();
    for annotation in doc.get_page_annotations(page)? {
        let nm = match annotation.get(b"NM")? {
            Object::String(bytes, _) => String::from_utf8_lossy(bytes).into_owned(),
            _ => String::new(),
        };
        out.insert(nm, annotation.clone());
    }
    Ok(out)
}

fn name(dict: &Dictionary, key: &[u8]) -> String {
    dict.get(key)
        .and_then(Object::as_name)
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .unwrap_or_default()
}

/// The appearance stream of `annotation`, decompressed.
fn appearance(doc: &Document, annotation: &Dictionary) -> Result<Stream, Box<dyn Error>> {
    let id: ObjectId = annotation
        .get(b"AP")?
        .as_dict()?
        .get(b"N")?
        .as_reference()?;
    let mut stream = doc.get_object(id)?.as_stream()?.clone();
    stream.decompress()?;
    Ok(stream)
}

#[test]
fn every_kind_is_appended_with_its_appearance() -> TestResult {
    let original = pdf(2, None, Annots::Direct)?;
    let items = every_kind(1);
    let written = append_annotations(&original, &items)?;
    assert!(
        written.starts_with(&original),
        "the original stays a prefix"
    );
    let doc = Document::load_mem(&written)?;
    let found = annotations(&doc, 2)?;
    assert_eq!(found.len(), items.len());
    assert!(annotations(&doc, 1)?.contains_key("old"));
    for (nm, subtype) in [
        ("aa-highlight", "Highlight"),
        ("aa-underline", "Underline"),
        ("aa-strikeout", "StrikeOut"),
        ("aa-squiggly", "Squiggly"),
        ("aa-note", "Text"),
        ("aa-textbox", "FreeText"),
        ("aa-rect", "Square"),
        ("aa-ellipse", "Circle"),
        ("aa-line", "Line"),
        ("aa-arrow", "Line"),
        ("aa-pen", "Ink"),
        ("aa-marker", "Ink"),
        ("aa-fountain", "Ink"),
    ] {
        let annotation = found.get(nm).ok_or(nm)?;
        assert_eq!(name(annotation, b"Subtype"), subtype, "{nm}");
        let rect: Vec<f32> = annotation
            .get(b"Rect")?
            .as_array()?
            .iter()
            .map(Object::as_float)
            .collect::<Result<_, _>>()?;
        assert!(rect[0] < rect[2] && rect[1] < rect[3], "{nm}: {rect:?}");
        let stream = appearance(&doc, annotation)?;
        let bbox: Vec<f32> = stream
            .dict
            .get(b"BBox")?
            .as_array()?
            .iter()
            .map(Object::as_float)
            .collect::<Result<_, _>>()?;
        if nm == "aa-textbox" || nm == "aa-note" {
            // A note and a text box draw in a form of their own size, without a turn here.
            assert_eq!(bbox, [0.0, 0.0, rect[2] - rect[0], rect[3] - rect[1]]);
            assert!(stream.dict.get(b"Matrix").is_err());
        } else {
            assert_eq!(bbox, rect, "{nm}: an upright page draws in page space");
        }
        assert!(!stream.content.is_empty(), "{nm}");
        assert_eq!(
            annotation.get(b"F")?.as_i64()?,
            if nm == "aa-note" { 28 } else { 4 }
        );
    }
    // Text: author in UTF-16, the note as plain and rich text, the time.
    let highlight = &found["aa-highlight"];
    assert_eq!(highlight.get(b"Contents")?.as_str()?, b"Hier nachrechnen.");
    assert!(
        String::from_utf8_lossy(highlight.get(b"RC")?.as_str()?).contains("<b>nachrechnen</b>")
    );
    assert!(highlight.get(b"T")?.as_str()?.starts_with(&[0xFE, 0xFF]));
    assert_eq!(highlight.get(b"M")?.as_str()?, b"D:20261207104105Z");
    // The text box keeps its text as written, without rich text.
    let textbox = &found["aa-textbox"];
    assert!(textbox.get(b"RC").is_err());
    assert!(textbox.get(b"DA").is_ok());
    let text = String::from_utf8_lossy(&appearance(&doc, textbox)?.content).into_owned();
    assert!(
        text.contains("(Klausur \\(Kapitel 3\\) \\374ber R\\344nder) Tj"),
        "{text}"
    );
    assert_eq!(name(&found["aa-arrow"], b"Subtype"), "Line");
    assert_eq!(
        found["aa-arrow"].get(b"LE")?.as_array()?.len(),
        2,
        "the arrow names its ends"
    );
    assert!(found["aa-line"].get(b"LE").is_err());
    assert_eq!(found["aa-pen"].get(b"InkList")?.as_array()?.len(), 1);
    Ok(())
}

#[test]
fn annots_as_a_reference_and_missing_both_take_the_new_ones() -> TestResult {
    for annots in [Annots::Reference, Annots::None] {
        let original = pdf(1, None, annots)?;
        let written = append_annotations(
            &original,
            &[item(0, "aa-1", EmbedShape::Note { x: 50.0, y: 50.0 })],
        )?;
        let doc = Document::load_mem(&written)?;
        let found = annotations(&doc, 1)?;
        assert!(found.contains_key("aa-1"));
        assert_eq!(
            found.contains_key("old"),
            matches!(annots, Annots::Reference)
        );
    }
    Ok(())
}

#[test]
fn a_second_update_appends_again() -> TestResult {
    let original = pdf(1, None, Annots::Direct)?;
    let once = append_annotations(
        &original,
        &[item(0, "aa-1", EmbedShape::Note { x: 50.0, y: 50.0 })],
    )?;
    let twice = append_annotations(
        &once,
        &[item(0, "aa-2", EmbedShape::Note { x: 80.0, y: 50.0 })],
    )?;
    assert!(twice.starts_with(&once));
    let found = annotations(&Document::load_mem(&twice)?, 1)?;
    assert_eq!(found.keys().collect::<Vec<_>>(), ["aa-1", "aa-2", "old"]);
    Ok(())
}

#[test]
fn a_text_box_stands_upright_on_a_turned_page_and_a_note_by_its_flags() -> TestResult {
    for (rotate, matrix) in [
        (90, [0.0, 1.0, -1.0, 0.0]),
        (-90, [0.0, -1.0, 1.0, 0.0]),
        (180, [-1.0, 0.0, 0.0, -1.0]),
    ] {
        let original = pdf(1, Some(rotate), Annots::None)?;
        let written = append_annotations(
            &original,
            &[
                item(
                    0,
                    "aa-box",
                    EmbedShape::TextBox {
                        rect: [100.0, 100.0, 136.0, 280.0],
                        font_size: 12.0,
                    },
                ),
                item(0, "aa-note", EmbedShape::Note { x: 300.0, y: 300.0 }),
            ],
        )?;
        let doc = Document::load_mem(&written)?;
        let found = annotations(&doc, 1)?;
        let got: Vec<f32> = appearance(&doc, &found["aa-box"])?
            .dict
            .get(b"Matrix")?
            .as_array()?
            .iter()
            .map(Object::as_float)
            .collect::<Result<_, _>>()?;
        assert_eq!(&got[..4], matrix.map(|v: f64| v as f32), "{rotate}");
        // The viewer keeps a note upright by itself (NoRotate).
        assert!(
            appearance(&doc, &found["aa-note"])?
                .dict
                .get(b"Matrix")
                .is_err()
        );
        assert_eq!(found["aa-note"].get(b"F")?.as_i64()?, 28);
        let stream = appearance(&doc, &found["aa-box"])?;
        let bbox: Vec<f32> = stream
            .dict
            .get(b"BBox")?
            .as_array()?
            .iter()
            .map(Object::as_float)
            .collect::<Result<_, _>>()?;
        let expected = if rotate == 180 {
            [0.0, 0.0, 36.0, 180.0]
        } else {
            [0.0, 0.0, 180.0, 36.0]
        };
        assert_eq!(bbox, expected, "{rotate}: the box as the page shows it");
    }
    Ok(())
}

#[test]
fn the_rotation_is_inherited_from_the_page_tree() -> TestResult {
    let mut doc = Document::load_mem(&pdf(1, None, Annots::None)?)?;
    let tree = doc.catalog()?.get(b"Pages")?.as_reference()?;
    doc.get_dictionary_mut(tree)?.set("Rotate", 270);
    let mut original = Vec::new();
    doc.save_to(&mut original)?;
    let written = append_annotations(
        &original,
        &[item(
            0,
            "aa-box",
            EmbedShape::TextBox {
                rect: [100.0, 100.0, 136.0, 280.0],
                font_size: 12.0,
            },
        )],
    )?;
    let doc = Document::load_mem(&written)?;
    let stream = appearance(&doc, &annotations(&doc, 1)?["aa-box"])?;
    assert_eq!(stream.dict.get(b"Matrix")?.as_array()?[1].as_float()?, -1.0);
    Ok(())
}

#[test]
fn nothing_to_write_returns_the_pdf_as_it_is() -> TestResult {
    let original = pdf(1, None, Annots::None)?;
    assert_eq!(append_annotations(&original, &[])?, original);
    Ok(())
}

#[test]
fn a_missing_page_writes_nothing() -> TestResult {
    let original = pdf(1, None, Annots::None)?;
    let items = [
        item(0, "aa-1", EmbedShape::Note { x: 1.0, y: 1.0 }),
        item(3, "aa-2", EmbedShape::Note { x: 1.0, y: 1.0 }),
    ];
    assert_eq!(
        append_annotations(&original, &items),
        Err(WriteError::PageMissing(3))
    );
    Ok(())
}

#[test]
fn broken_and_encrypted_pdfs_are_refused() -> TestResult {
    let note = [item(0, "aa-1", EmbedShape::Note { x: 1.0, y: 1.0 })];
    assert!(matches!(
        append_annotations(b"kein PDF", &note),
        Err(WriteError::Parse(_))
    ));
    for user_password in ["geheim", ""] {
        let mut doc = Document::load_mem(&pdf(1, None, Annots::None)?)?;
        doc.trailer.set(
            "ID",
            vec![
                Object::string_literal(b"0123456789abcdef".to_vec()),
                Object::string_literal(b"0123456789abcdef".to_vec()),
            ],
        );
        let state = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &doc,
            owner_password: "besitzer",
            user_password,
            key_length: 128,
            permissions: Permissions::default(),
        })?;
        doc.encrypt(&state)?;
        let mut encrypted = Vec::new();
        doc.save_to(&mut encrypted)?;
        assert_eq!(
            append_annotations(&encrypted, &note),
            Err(WriteError::Encrypted),
            "user password {user_password:?}"
        );
    }
    Ok(())
}

const DOC: &str = "urn:uuid:01937c1d-5b6a-7e8f-9a0b-1c2d3e4f5a6b";

fn note(nm: &str, x: f64) -> EmbedAnnotation {
    item(0, nm, EmbedShape::Note { x, y: 50.0 })
}

fn removal(index: u32, nm: &str, subtype: &str) -> Removal {
    Removal {
        page: 0,
        index,
        nm: Some(nm.into()),
        subtype: subtype.into(),
    }
}

fn mine(_: &str) -> bool {
    true
}

fn update(items: Vec<EmbedAnnotation>, remove: Vec<Removal>) -> EmbedUpdate {
    EmbedUpdate {
        items,
        remove,
        doc_id: DOC.into(),
    }
}

/// `/NM` of every entry in `/Annots` of the first page, in order, with doubles.
fn names(pdf: &[u8]) -> Result<Vec<String>, Box<dyn Error>> {
    let doc = Document::load_mem(pdf)?;
    let page = *doc.get_pages().get(&1).ok_or("no page")?;
    Ok(doc
        .get_page_annotations(page)?
        .iter()
        .map(|annotation| {
            annotation
                .get(b"NM")
                .and_then(lopdf::decode_text_string)
                .unwrap_or_default()
        })
        .collect())
}

fn info(pdf: &[u8], key: &str) -> Result<String, Box<dyn Error>> {
    let doc = Document::load_mem(pdf)?;
    let info = doc.trailer.get(b"Info")?.as_reference()?;
    Ok(lopdf::decode_text_string(
        doc.get_dictionary(info)?.get(key.as_bytes())?,
    )?)
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `pdf` with an update of another program: a title in a new info dictionary.
fn foreign_update(pdf: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut doc = IncrementalDocument::load_from(pdf)?;
    let prev = doc.get_prev_documents();
    let info = prev.trailer.get(b"Info")?.as_reference()?;
    let mut copy = prev.get_dictionary(info)?.clone();
    copy.set("Title", Object::string_literal("Anders"));
    let id = doc.new_document.add_object(copy);
    doc.new_document.trailer.set("Info", id);
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

#[test]
fn a_second_embedding_replaces_and_removes_and_each_can_be_cut_off() -> TestResult {
    let original = pdf(1, None, Annots::Direct)?;
    // A text of the update that names the end of a section does not hide its mark.
    let mut tricky = note("aa-2", 80.0);
    tricky.contents = Some("startxref 0 %%EOF".into());
    let once = embed_update(&original, &update(vec![note("aa-1", 50.0), tricky], vec![]))?.pdf;
    assert!(once.starts_with(&original));
    assert_eq!(names(&once)?, ["old", "aa-1", "aa-2"]);
    assert_eq!(info(&once, DOC_ID_KEY)?, DOC);
    assert_eq!(
        info(&once, PREV_KEY)?,
        format!("{}:{}", sha(&original), original.len())
    );
    assert_eq!(info(&once, BASE_KEY)?, sha(&original));
    let found = inspect(&once)?;
    assert_eq!(found.doc_id.as_deref(), Some(DOC));
    assert_eq!(found.last_own, Some(original.len()));
    assert!(!found.signed && !found.encrypted);
    assert_eq!(cut_last(&once).as_deref(), Some(original.as_slice()));

    // aa-1 changed, aa-2 deleted, the old one of the PDF removed by its index.
    let removals = vec![
        removal(0, "old", "Square"),
        removal(1, "aa-1", "Text"),
        removal(2, "aa-2", "Text"),
    ];
    let done = embed_update(&once, &update(vec![note("aa-1", 60.0)], removals))?;
    assert_eq!(
        (done.written, done.removed),
        (1, 3),
        "aa-1, aa-2 and the old one"
    );
    let twice = done.pdf;
    assert_eq!(names(&twice)?, ["aa-1"], "every /NM once");
    assert_eq!(info(&twice, BASE_KEY)?, sha(&original), "the base stays");
    assert_eq!(inspect(&twice)?.last_own, Some(once.len()));
    assert_eq!(cut_last(&twice).as_deref(), Some(once.as_slice()));
    assert_eq!(
        own_base(&twice, &info(&twice, PREV_KEY)?, &sha(&original)),
        Some(sha(&original)),
        "two own updates keep the base"
    );
    assert_eq!(
        own_base(&twice, &info(&twice, PREV_KEY)?, "kein-hash"),
        None
    );
    let other = pdf(2, None, Annots::Direct)?;
    assert_ne!(sha(&other), sha(&original));
    assert_eq!(
        own_base(&twice, &info(&twice, PREV_KEY)?, &sha(&other)),
        None,
        "marks that only claim another base: the bytes before are not it"
    );
    assert_eq!(
        own_base(&original, &info(&twice, PREV_KEY)?, &sha(&original)),
        None
    );
    assert!(inspect(&original)?.last_own.is_none());
    assert!(cut_last(&original).is_none());

    // The same once more: it stands in the file as it would be written.
    let again = embed_update(&twice, &update(vec![note("aa-1", 60.0)], vec![]))?;
    assert_eq!((again.written, again.removed), (0, 0));
    assert_eq!(again.pdf, twice);
    // A removal of a standing one is no change either; another one is written beside it.
    let beside = embed_update(
        &twice,
        &update(
            vec![note("aa-1", 60.0), note("aa-3", 90.0)],
            vec![removal(0, "aa-1", "Text")],
        ),
    )?;
    assert_eq!((beside.written, beside.removed), (1, 0));
    assert_eq!(names(&beside.pdf)?, ["aa-1", "aa-3"]);
    Ok(())
}

#[test]
fn only_the_annotations_the_caller_owns_are_taken_out() -> TestResult {
    let original = pdf(1, None, Annots::Reference)?;
    let once = embed_update(
        &original,
        &update(vec![note("aa-1", 50.0), note("aa-2", 80.0)], vec![]),
    )?
    .pdf;
    // Another document: nothing of it.
    let other = "urn:uuid:01937c1d-0000-7e8f-9a0b-1c2d3e4f5a6b";
    assert_eq!(remove_own(&once, other, &mine)?.removed, 0);
    // aa-2 came from another library under the same id: it stays.
    let done = remove_own(&once, DOC, &|nm| nm == "aa-1")?;
    assert_eq!(done.removed, 1);
    assert_eq!(names(&done.pdf)?, ["old", "aa-2"]);
    // Embedding never takes out what the caller does not name.
    let twice = embed_update(&once, &update(vec![note("aa-3", 20.0)], vec![]))?.pdf;
    assert_eq!(names(&twice)?, ["old", "aa-1", "aa-2", "aa-3"]);
    Ok(())
}

#[test]
fn pages_that_share_their_annotations_lose_one_once() -> TestResult {
    let mut doc = Document::load_mem(&pdf(2, None, Annots::Reference)?)?;
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let first = doc.get_dictionary(pages[0])?.get(b"Annots")?.clone();
    let array = first.as_reference()?;
    let other = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Square", "NM" => Object::string_literal("other"),
        "Rect" => vec![30.into(), 30.into(), 40.into(), 40.into()],
    });
    doc.get_object_mut(array)?
        .as_array_mut()?
        .push(other.into());
    doc.get_dictionary_mut(pages[1])?.set("Annots", first);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    let done = embed_update(&bytes, &update(vec![], vec![removal(0, "old", "Square")]))?;
    assert_eq!(done.removed, 1);
    assert_eq!(names(&done.pdf)?, ["other"]);
    Ok(())
}

#[test]
fn nothing_to_do_writes_nothing() -> TestResult {
    let original = pdf(1, None, Annots::Direct)?;
    assert_eq!(
        embed_update(&original, &update(vec![], vec![]))?.pdf,
        original
    );
    let removed = remove_own(&original, DOC, &mine)?;
    assert_eq!((removed.pdf, removed.removed), (original, 0));
    Ok(())
}

#[test]
fn a_removal_must_name_its_annotation() -> TestResult {
    let original = pdf(1, None, Annots::Direct)?;
    let wrong_kind = |page, index, nm: Option<&str>, subtype: &str| {
        embed_update(
            &original,
            &update(
                vec![note("aa-1", 50.0)],
                vec![Removal {
                    page,
                    index,
                    nm: nm.map(str::to_owned),
                    subtype: subtype.into(),
                }],
            ),
        )
    };
    let wrong = |page, index, nm| wrong_kind(page, index, nm, "Square");
    assert_eq!(
        wrong_kind(0, 0, Some("old"), "Text"),
        Err(WriteError::Mismatch { page: 0, index: 0 })
    );
    assert_eq!(
        wrong(0, 0, Some("anders")),
        Err(WriteError::Mismatch { page: 0, index: 0 })
    );
    assert_eq!(
        wrong(0, 0, None),
        Err(WriteError::Mismatch { page: 0, index: 0 })
    );
    assert_eq!(
        wrong(0, 5, Some("old")),
        Err(WriteError::Mismatch { page: 0, index: 5 })
    );
    assert_eq!(wrong(4, 0, Some("old")), Err(WriteError::PageMissing(4)));
    Ok(())
}

#[test]
fn after_a_foreign_update_only_the_own_annotations_are_removed() -> TestResult {
    let original = pdf(1, None, Annots::Direct)?;
    let once = embed_update(
        &original,
        &update(vec![note("aa-1", 50.0), note("aa-2", 80.0)], vec![]),
    )?
    .pdf;
    let base = info(&once, BASE_KEY)?;
    assert_eq!(
        own_base(&once, &info(&once, PREV_KEY)?, &base).as_deref(),
        Some(base.as_str()),
        "the file ends with the own update"
    );
    let foreign = foreign_update(&once)?;
    assert!(foreign.starts_with(&once));
    assert_eq!(
        own_base(
            &foreign,
            &info(&foreign, PREV_KEY)?,
            &info(&foreign, BASE_KEY)?
        ),
        None,
        "another program appended after it"
    );
    let found = inspect(&foreign)?;
    assert_eq!(
        found.last_own, None,
        "the file no longer ends with the own update"
    );
    assert_eq!(found.doc_id.as_deref(), Some(DOC));
    assert!(cut_last(&foreign).is_none());
    let done = remove_own(&foreign, DOC, &mine)?;
    assert_eq!(done.removed, 2);
    let removed = done.pdf;
    assert!(removed.starts_with(&foreign));
    assert_eq!(names(&removed)?, ["old"]);
    let after = inspect(&removed)?;
    assert_eq!(after.doc_id.as_deref(), Some(DOC));
    assert_eq!(after.last_own, None, "taking out is not cut off again");
    assert_eq!(info(&removed, "Title")?, "Anders");
    Ok(())
}

#[test]
fn a_popup_goes_with_its_annotation() -> TestResult {
    let mut doc = Document::load_mem(&pdf(1, None, Annots::None)?)?;
    let page = *doc.get_pages().get(&1).ok_or("no page")?;
    let parent = doc.new_object_id();
    let popup = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Popup", "Parent" => parent,
        "Rect" => vec![0.into(), 0.into(), 1.into(), 1.into()],
    });
    doc.objects.insert(
        parent,
        Object::Dictionary(dictionary! {
            "Type" => "Annot", "Subtype" => "Text", "NM" => Object::string_literal("weg"),
            "Popup" => popup, "Rect" => vec![0.into(), 0.into(), 1.into(), 1.into()],
        }),
    );
    doc.get_dictionary_mut(page)?
        .set("Annots", vec![Object::from(parent), Object::from(popup)]);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    let done = embed_update(&bytes, &update(vec![], vec![removal(0, "weg", "Text")]))?;
    assert_eq!(done.removed, 2, "the note and its pop-up");
    let written = done.pdf;
    assert!(names(&written)?.is_empty());
    Ok(())
}

/// A one-page PDF whose catalog gets `extra`.
fn with_catalog(extra: Dictionary) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut doc = Document::load_mem(&pdf(1, None, Annots::None)?)?;
    let root = doc.trailer.get(b"Root")?.as_reference()?;
    let catalog = doc.get_dictionary_mut(root)?;
    for (key, value) in extra {
        catalog.set(key, value);
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(bytes)
}

/// A PDF whose form lists one field, `field`, as an object of its own; `kids` go in as
/// further objects, each listed under `/Kids` of the fields named in `parents`.
fn with_field_objects(
    fields: &[Dictionary],
    kid: Option<(Dictionary, &[usize])>,
) -> Result<(Vec<u8>, Vec<ObjectId>), Box<dyn Error>> {
    let mut doc = Document::load_mem(&pdf(1, None, Annots::None)?)?;
    let ids: Vec<ObjectId> = fields
        .iter()
        .map(|field| doc.add_object(field.clone()))
        .collect();
    if let Some((kid, parents)) = kid {
        let kid_id = doc.add_object(kid);
        for &parent in parents {
            let field = doc.get_dictionary_mut(ids[parent])?;
            field.set("Kids", vec![Object::Reference(kid_id)]);
        }
    }
    let root = doc.trailer.get(b"Root")?.as_reference()?;
    let catalog = doc.get_dictionary_mut(root)?;
    catalog.set(
        "AcroForm",
        dictionary! { "Fields" => ids.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>() },
    );
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok((bytes, ids))
}

#[test]
fn a_signature_field_lopdf_cannot_read_counts_as_signed() -> TestResult {
    let (mut bytes, ids) = with_field_objects(
        &[dictionary! { "FT" => "Sig", "V" => dictionary! { "Type" => "Sig" } }],
        None,
    )?;
    // The table lists the field, but its object is broken: lopdf skips it.
    let head = format!("{} {} obj", ids[0].0, ids[0].1);
    let at = bytes
        .windows(head.len())
        .position(|window| window == head.as_bytes())
        .ok_or("no field object")?;
    bytes[at + head.len() - 3..at + head.len()].copy_from_slice(b"xbj");
    assert!(inspect(&bytes)?.signed);
    Ok(())
}

#[test]
fn a_kid_of_two_fields_is_read_for_each() -> TestResult {
    // The same kid with a value under a text field and a signature field, in both orders.
    for order in [[0, 1], [1, 0]] {
        let parents = [
            dictionary! { "FT" => "Tx", "T" => Object::string_literal("text") },
            dictionary! { "FT" => "Sig", "T" => Object::string_literal("sig") },
        ];
        let fields = [parents[order[0]].clone(), parents[order[1]].clone()];
        let (bytes, _) = with_field_objects(
            &fields,
            Some((
                dictionary! { "V" => dictionary! { "Type" => "Sig" } },
                &[0, 1],
            )),
        )?;
        assert!(inspect(&bytes)?.signed, "{order:?}");
    }
    Ok(())
}

#[test]
fn signatures_are_found() -> TestResult {
    let field = |value: Option<Object>| {
        let mut field = dictionary! { "FT" => "Sig", "T" => Object::string_literal("s") };
        if let Some(value) = value {
            field.set("V", value);
        }
        dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Dictionary(field)] } }
    };
    let kid = dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Dictionary(dictionary! {
        "FT" => "Sig",
        "Kids" => vec![Object::Dictionary(dictionary! { "V" => dictionary! { "Type" => "Sig" } })],
    })] } };
    for (extra, signed) in [
        (Dictionary::new(), false),
        (
            dictionary! { "Perms" => dictionary! { "DocMDP" => dictionary! {} } },
            true,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "SigFlags" => 3, "Fields" => vec![] } },
            true,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "SigFlags" => 2, "Fields" => vec![] } },
            false,
        ),
        (
            field(Some(Object::Dictionary(dictionary! { "Type" => "Sig" }))),
            true,
        ),
        (field(None), false),
        (field(Some(Object::Null)), false),
        (kid, true),
        // Entries that cannot be read count as signed.
        (field(Some(Object::Reference((999, 0)))), true),
        (
            dictionary! { "AcroForm" => dictionary! { "SigFlags" => 3.0, "Fields" => vec![] } },
            true,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "SigFlags" => "Drei", "Fields" => vec![] } },
            true,
        ),
        (dictionary! { "AcroForm" => 5 }, true),
        (dictionary! { "Perms" => Object::Reference((999, 0)) }, true),
        (dictionary! { "Perms" => dictionary! {} }, false),
        // A field missing from the file is null.
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Reference((999, 0))] } },
            false,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => Object::Null } },
            false,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Dictionary(dictionary! {
                "FT" => "Sig",
                "Kids" => Object::Null,
            })] } },
            false,
        ),
        // The value inherited from the parent.
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Dictionary(dictionary! {
                "V" => dictionary! { "Type" => "Sig" },
                "Kids" => vec![Object::Dictionary(dictionary! { "FT" => "Sig" })],
            })] } },
            true,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => Object::Reference((999, 0)) } },
            false,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Dictionary(dictionary! {
                "FT" => "Sig",
                "Kids" => 7,
            })] } },
            true,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Dictionary(dictionary! {
                "FT" => Object::Reference((999, 0)),
                "V" => dictionary! { "Type" => "Sig" },
            })] } },
            true,
        ),
        (
            dictionary! { "AcroForm" => dictionary! { "Fields" => vec![Object::Null, Object::Dictionary(dictionary! {
                "FT" => "Tx",
                "V" => Object::string_literal("Text"),
            })] } },
            false,
        ),
    ] {
        let label = format!("{extra:?}");
        assert_eq!(inspect(&with_catalog(extra)?)?.signed, signed, "{label}");
    }
    Ok(())
}

#[test]
fn encrypted_and_broken_pdfs_are_inspected() -> TestResult {
    assert!(matches!(inspect(b"kein PDF"), Err(WriteError::Parse(_))));
    let mut doc = Document::load_mem(&pdf(1, None, Annots::None)?)?;
    doc.trailer.set(
        "ID",
        vec![
            Object::string_literal(b"0123456789abcdef".to_vec()),
            Object::string_literal(b"0123456789abcdef".to_vec()),
        ],
    );
    let state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: &doc,
        owner_password: "besitzer",
        user_password: "geheim",
        key_length: 128,
        permissions: Permissions::default(),
    })?;
    doc.encrypt(&state)?;
    let mut encrypted = Vec::new();
    doc.save_to(&mut encrypted)?;
    assert!(inspect(&encrypted)?.encrypted);
    assert_eq!(
        embed_update(&encrypted, &update(vec![note("aa-1", 1.0)], vec![])),
        Err(WriteError::Encrypted)
    );
    Ok(())
}

#[test]
fn a_signature_field_with_an_indirect_kind_is_found() -> TestResult {
    let mut doc = Document::load_mem(&pdf(1, None, Annots::None)?)?;
    let kind = doc.add_object(Object::Name(b"Sig".to_vec()));
    let root = doc.trailer.get(b"Root")?.as_reference()?;
    doc.get_dictionary_mut(root)?.set(
        "AcroForm",
        dictionary! { "Fields" => vec![Object::Dictionary(dictionary! {
            "FT" => kind, "V" => dictionary! { "Type" => "Sig" },
        })] },
    );
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    assert!(inspect(&bytes)?.signed);
    Ok(())
}

#[test]
fn a_damaged_pdf_gets_no_update() -> TestResult {
    let original = pdf(1, None, Annots::None)?;
    let mut junk = b"Vorspann\n".to_vec();
    junk.extend_from_slice(&original);
    let at = original
        .windows(9)
        .rposition(|part| part == b"startxref")
        .ok_or("no startxref")?;
    let mut broken = original[..at].to_vec();
    broken.extend_from_slice(b"startxref\n999999\n%%EOF\n");
    for bytes in [junk, broken] {
        assert_eq!(
            embed_update(&bytes, &update(vec![note("aa-1", 1.0)], vec![])),
            Err(WriteError::Damaged)
        );
    }
    Ok(())
}

#[test]
fn an_annotation_another_program_changed_is_written_anew() -> TestResult {
    let original = pdf(1, None, Annots::None)?;
    let once = embed_update(&original, &update(vec![note("aa-1", 50.0)], vec![]))?.pdf;
    // Another program changes the text and keeps every other key.
    let mut doc = IncrementalDocument::load_from(once.as_slice())?;
    let prev = doc.get_prev_documents();
    let page = *prev.get_pages().get(&1).ok_or("no page")?;
    let id = prev.get_dictionary(page)?.get(b"Annots")?.as_array()?[0].as_reference()?;
    let mut changed = prev.get_dictionary(id)?.clone();
    changed.set("Contents", Object::string_literal("Anders"));
    doc.new_document
        .objects
        .insert(id, Object::Dictionary(changed));
    let mut foreign = Vec::new();
    doc.save_to(&mut foreign)?;
    let again = embed_update(
        &foreign,
        &update(vec![note("aa-1", 50.0)], vec![removal(0, "aa-1", "Text")]),
    )?;
    assert_eq!((again.written, again.removed), (1, 1));
    assert_eq!(names(&again.pdf)?, ["aa-1"]);
    Ok(())
}
