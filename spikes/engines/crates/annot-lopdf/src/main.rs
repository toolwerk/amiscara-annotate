//! Schreib-Spike mit lopdf (MIT, reines Rust): Highlight-, Ink- und Notiz-Annotation
//! samt eigener Appearance-Streams anlegen und als inkrementelles Update anhaengen.
//! Optional ein Textfeld ausfuellen (nur /V + NeedAppearances, kein neues Aussehen).
//!
//! Aufruf: annot-lopdf <in.pdf> <out.pdf> <seite0> <x0> <y0> <x1> <y1> [feldname=wert]
//! Koordinaten in PDF-Punkten (Ursprung unten links), Rechteck der Markierung.

use lopdf::{Dictionary, IncrementalDocument, Object, ObjectId, Stream, dictionary};
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn form_xobject(bbox: [f32; 4], content: &str, resources: Dictionary) -> Stream {
    Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => bbox.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>(),
            "Resources" => resources,
        },
        content.as_bytes().to_vec(),
    )
}

/// PDF-Textstring dekodieren (UTF-16BE mit BOM, sonst Latin-1/ASCII).
fn pdf_text(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let u: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u)
    } else {
        b.iter().map(|&c| c as char).collect()
    }
}

fn reals(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|x| Object::Real(*x)).collect())
}

/// Haengt `annot` an das /Annots-Array der Seite (inline oder referenziert).
fn push_annot(doc: &mut IncrementalDocument, page_id: ObjectId, annot: ObjectId) -> Result<()> {
    doc.opt_clone_object_to_new_document(page_id)?;
    let annots = doc
        .new_document
        .get_object(page_id)?
        .as_dict()?
        .get(b"Annots")
        .ok()
        .cloned();
    match annots {
        Some(Object::Reference(arr_id)) => {
            doc.opt_clone_object_to_new_document(arr_id)?;
            doc.new_document
                .get_object_mut(arr_id)?
                .as_array_mut()?
                .push(annot.into());
        }
        Some(Object::Array(_)) => {
            let page = doc.new_document.get_object_mut(page_id)?.as_dict_mut()?;
            page.get_mut(b"Annots")?.as_array_mut()?.push(annot.into());
        }
        _ => {
            let page = doc.new_document.get_object_mut(page_id)?.as_dict_mut()?;
            page.set("Annots", vec![Object::from(annot)]);
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (input, output) = (&a[1], &a[2]);
    let page_no: u32 = a[3].parse::<u32>()? + 1;
    let r: Vec<f32> = a[4..8].iter().map(|s| s.parse().unwrap_or(0.0)).collect();
    let (x0, y0, x1, y1) = (r[0], r[1], r[2], r[3]);

    let t = Instant::now();
    let mut doc = IncrementalDocument::load(input)?;
    let t_load = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let page_id = *doc
        .get_prev_documents()
        .get_pages()
        .get(&page_no)
        .ok_or("seite")?;
    doc.new_document.version = doc.get_prev_documents().version.clone();

    // 1) Highlight mit Multiply-Appearance (so sieht es in jedem Viewer gleich aus)
    let gs = dictionary! { "Type" => "ExtGState", "BM" => "Multiply", "ca" => 0.6, "CA" => 0.6 };
    let res = dictionary! { "ExtGState" => dictionary! { "GS0" => gs } };
    let ap = form_xobject(
        [x0, y0, x1, y1],
        &format!(
            "q /GS0 gs 1 0.9 0 rg {x0} {y0} {} {} re f Q",
            x1 - x0,
            y1 - y0
        ),
        res,
    );
    let ap_id = doc.new_document.add_object(ap);
    let hl = doc.new_document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Highlight",
        "Rect" => reals(&[x0, y0, x1, y1]),
        "QuadPoints" => reals(&[x0, y1, x1, y1, x0, y0, x1, y0]),
        "C" => reals(&[1.0, 0.9, 0.0]), "CA" => 0.6, "F" => 4, "P" => page_id,
        "T" => Object::string_literal("Amiscara Spike"),
        "Contents" => Object::string_literal("Highlight von lopdf"),
        "NM" => Object::string_literal("spike-hl-1"),
        "M" => Object::string_literal("D:20261120120000Z"),
        "AP" => dictionary! { "N" => ap_id },
    });
    push_annot(&mut doc, page_id, hl)?;

    // 2) Ink (Freihand) mit Stroke-Appearance
    let (ix, iy) = (x0, y1 + 20.0);
    let pts: Vec<(f32, f32)> = (0..20)
        .map(|k| {
            (
                ix + k as f32 * 8.0,
                iy + 15.0 + 12.0 * ((k as f32) / 2.0).sin(),
            )
        })
        .collect();
    let mut path = format!("{} {} m ", pts[0].0, pts[0].1);
    for (x, y) in &pts[1..] {
        path.push_str(&format!("{x} {y} l "));
    }
    let ibox = [ix - 2.0, iy - 2.0, ix + 160.0, iy + 32.0];
    let ink_ap = doc.new_document.add_object(form_xobject(
        ibox,
        &format!("q 1 0 0 RG 2 w 1 J 1 j {path} S Q"),
        Dictionary::new(),
    ));
    let ink = doc.new_document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Ink", "Rect" => reals(&ibox),
        "InkList" => vec![Object::Array(pts.iter().flat_map(|(x, y)| [Object::Real(*x), Object::Real(*y)]).collect())],
        "C" => reals(&[1.0, 0.0, 0.0]), "BS" => dictionary! { "W" => 2 }, "F" => 4, "P" => page_id,
        "NM" => Object::string_literal("spike-ink-1"),
        "AP" => dictionary! { "N" => ink_ap },
    });
    push_annot(&mut doc, page_id, ink)?;

    // 3) Notiz (Text-Annotation) mit einfachem Symbol als Appearance
    let nbox = [x1 + 10.0, y0, x1 + 30.0, y0 + 20.0];
    let note_ap = doc.new_document.add_object(form_xobject(
        nbox,
        &format!("q 1 0.8 0 rg 0 0 0 RG {} {} 20 20 re B Q", nbox[0], nbox[1]),
        Dictionary::new(),
    ));
    let note = doc.new_document.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Text", "Rect" => reals(&nbox), "Name" => "Comment",
        "Contents" => Object::string_literal("Notiz von lopdf"), "Open" => false,
        "C" => reals(&[1.0, 0.8, 0.0]), "F" => 28, "P" => page_id,
        "NM" => Object::string_literal("spike-note-1"),
        "AP" => dictionary! { "N" => note_ap },
    });
    push_annot(&mut doc, page_id, note)?;

    // 4) Optional: Formularfeld ausfuellen (nur Wert, Aussehen erzeugt der Viewer)
    let mut filled = None;
    if let Some((name, value)) = a.get(8).and_then(|s| s.split_once('=')) {
        let prev = doc.get_prev_documents();
        let field = prev.objects.iter().find_map(|(id, o)| {
            let d = o.as_dict().ok()?;
            let Object::String(t, _) = d.get(b"T").ok()? else {
                return None;
            };
            (pdf_text(t) == name).then_some(*id)
        });
        let root_id = prev.trailer.get(b"Root")?.as_reference()?;
        let acro = prev.catalog()?.get(b"AcroForm").ok().cloned();
        if let (Some(fid), Some(acro)) = (field, acro) {
            doc.opt_clone_object_to_new_document(fid)?;
            doc.new_document
                .get_object_mut(fid)?
                .as_dict_mut()?
                .set("V", Object::string_literal(value));
            // /AcroForm kann referenziert oder direkt im Katalog stehen.
            let acro_dict = match acro {
                Object::Reference(id) => {
                    doc.opt_clone_object_to_new_document(id)?;
                    doc.new_document.get_object_mut(id)?.as_dict_mut()?
                }
                _ => {
                    doc.opt_clone_object_to_new_document(root_id)?;
                    doc.new_document
                        .get_object_mut(root_id)?
                        .as_dict_mut()?
                        .get_mut(b"AcroForm")?
                        .as_dict_mut()?
                }
            };
            acro_dict.set("NeedAppearances", true);
            filled = Some(name.to_string());
        }
    }

    doc.save(output)?;
    let t_save = t.elapsed().as_secs_f64() * 1000.0;
    let in_len = std::fs::metadata(input)?.len();
    let out_len = std::fs::metadata(output)?.len();
    println!(
        "{{\"engine\":\"lopdf\",\"cmd\":\"annot\",\"file\":\"{input}\",\"load_ms\":{t_load:.2},\"edit_save_ms\":{t_save:.2},\"in_bytes\":{in_len},\"out_bytes\":{out_len},\"filled\":{}}}",
        filled.map_or("null".into(), |f| format!("\"{f}\""))
    );
    Ok(())
}
