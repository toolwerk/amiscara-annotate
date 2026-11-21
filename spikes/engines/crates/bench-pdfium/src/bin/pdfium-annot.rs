//! Annotations- und Formular-Spike fuer PDFium.
//!
//!   list <pdf>                                        Annotationen und Felder zaehlen
//!   write <in> <out> <seite0> x0 y0 x1 y1 [feld=wert] pdfium-render, volles Neuschreiben
//!   incremental <in> <out> <seite0> x0 y0 x1 y1       rohe FFI, FPDF_INCREMENTAL
//!
//! pdfium-render 0.9.5 kann nur komplett neu schreiben (Flags fest auf 0, Dokument-
//! Handle ist crate-intern). PDFium selbst kann inkrementell speichern; das zeigt der
//! Befehl `incremental` ueber die rohen Bindings. Dafuer ist `unsafe` noetig, deshalb
//! hat dieses Crate eigene Lints (deny statt forbid), wie spaeter eine FFI-Hilfscrate.

use bench_pdfium::pdfium;
use pdfium_render::prelude::*;
use std::collections::BTreeMap;
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn list(path: &str) -> Result<()> {
    let t = Instant::now();
    let doc = pdfium().load_pdf_from_file(path, None)?;
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let mut fields = Vec::new();
    for page in doc.pages().iter() {
        for a in page.annotations().iter() {
            *types
                .entry(format!("{:?}", a.annotation_type()))
                .or_default() += 1;
            if let Some(f) = a.as_form_field() {
                let value = f.as_text_field().and_then(|t| t.value());
                fields.push(serde_json::json!({"name": f.name(), "type": format!("{:?}", f.field_type()), "value": value}));
            }
        }
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{}",
        serde_json::json!({"engine": "pdfium", "cmd": "annot_list", "file": path, "ms": ms,
        "annot_types": types, "fields": fields.len(), "first_fields": fields.iter().take(3).collect::<Vec<_>>()})
    );
    Ok(())
}

fn write(a: &[String]) -> Result<()> {
    let (input, output) = (&a[2], &a[3]);
    let page_no: i32 = a[4].parse()?;
    let r: Vec<f32> = a[5..9].iter().map(|s| s.parse().unwrap_or(0.0)).collect();
    let rect = PdfRect::new_from_values(r[1], r[0], r[3], r[2]);
    let t = Instant::now();
    let doc = pdfium().load_pdf_from_file(input, None)?;
    let mut page = doc.pages().get(page_no)?;
    {
        let mut hl = page.annotations_mut().create_highlight_annotation()?;
        hl.attachment_points_mut()
            .create_attachment_point_at_end(PdfQuadPoints::from_rect(&rect))?;
        hl.set_bounds(rect)?;
        hl.set_stroke_color(PdfColor::new(255, 230, 0, 160))?;
        hl.set_contents("Highlight von pdfium-render")?;
    }
    {
        let mut note = page
            .annotations_mut()
            .create_text_annotation("Notiz von pdfium-render")?;
        note.set_bounds(PdfRect::new_from_values(
            r[1],
            r[2] + 10.0,
            r[1] + 20.0,
            r[2] + 30.0,
        ))?;
    }
    let mut filled = None;
    if let Some((name, value)) = a.get(9).and_then(|s| s.split_once('=')) {
        'outer: for mut p in doc.pages().iter() {
            for mut ann in p.annotations_mut().iter() {
                if let Some(f) = ann.as_form_field_mut()
                    && f.name().as_deref() == Some(name)
                    && let Some(t) = f.as_text_field_mut()
                {
                    t.set_value(value)?;
                    filled = Some(name.to_string());
                    break 'outer;
                }
            }
        }
    }
    doc.save_to_file(output)?;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{}",
        serde_json::json!({"engine": "pdfium", "cmd": "annot_write_full", "file": input, "ms": ms, "filled": filled})
    );
    Ok(())
}

#[allow(unsafe_code)]
mod raw {
    //! Inkrementelles Speichern ueber die rohen PDFium-Funktionen.
    use super::*;
    use pdfium_render::prelude::PdfiumLibraryBindings;

    // Konstanten aus fpdf_annot.h / fpdf_save.h (pdfium-render exportiert sie nicht).
    const FPDF_ANNOT_HIGHLIGHT: FPDF_ANNOTATION_SUBTYPE = 9;
    const FPDF_ANNOT_INK: FPDF_ANNOTATION_SUBTYPE = 15;
    const FPDFANNOT_COLORTYPE_COLOR: FPDFANNOT_COLORTYPE = 0;
    const FPDF_INCREMENTAL: FPDF_DWORD = 1;

    #[repr(C)]
    struct Sink {
        base: FPDF_FILEWRITE,
        buf: Vec<u8>,
    }

    unsafe extern "C" fn write_block(
        this: *mut FPDF_FILEWRITE,
        data: *const std::ffi::c_void,
        size: std::ffi::c_ulong,
    ) -> std::ffi::c_int {
        // SAFETY: `this` zeigt auf das erste Feld eines `Sink` (repr(C)), PDFium liefert
        // `size` gueltige Bytes ab `data`.
        unsafe {
            let sink = &mut *(this as *mut Sink);
            sink.buf
                .extend_from_slice(std::slice::from_raw_parts(data as *const u8, size as usize));
        }
        1
    }

    pub fn incremental(a: &[String]) -> Result<()> {
        let (input, output) = (&a[2], &a[3]);
        let page_no: i32 = a[4].parse()?;
        let r: Vec<f32> = a[5..9].iter().map(|s| s.parse().unwrap_or(0.0)).collect();
        let pdfium = pdfium();
        let b: &dyn PdfiumLibraryBindings = pdfium.bindings();
        let t = Instant::now();
        // SAFETY: Handles stammen aus PDFium und werden in umgekehrter Reihenfolge geschlossen.
        let (ok, bytes) = unsafe {
            let doc = b.FPDF_LoadDocument(input, None);
            if doc.is_null() {
                return Err("laden fehlgeschlagen".into());
            }
            let page = b.FPDF_LoadPage(doc, page_no);
            let annot = b.FPDFPage_CreateAnnot(page, FPDF_ANNOT_HIGHLIGHT);
            b.FPDFAnnot_SetColor(annot, FPDFANNOT_COLORTYPE_COLOR, 255, 230, 0, 160);
            let q = FS_QUADPOINTSF {
                x1: r[0],
                y1: r[3],
                x2: r[2],
                y2: r[3],
                x3: r[0],
                y3: r[1],
                x4: r[2],
                y4: r[1],
            };
            b.FPDFAnnot_AppendAttachmentPoints(annot, &q);
            let rect = FS_RECTF {
                left: r[0],
                top: r[3],
                right: r[2],
                bottom: r[1],
            };
            b.FPDFAnnot_SetRect(annot, &rect);
            let ink = b.FPDFPage_CreateAnnot(page, FPDF_ANNOT_INK);
            b.FPDFAnnot_SetColor(ink, FPDFANNOT_COLORTYPE_COLOR, 255, 0, 0, 255);
            let pts: Vec<FS_POINTF> = (0..20)
                .map(|k| FS_POINTF {
                    x: r[0] + k as f32 * 8.0,
                    y: r[3] + 35.0 + 12.0 * ((k as f32) / 2.0).sin(),
                })
                .collect();
            b.FPDFAnnot_AddInkStroke(ink, pts.as_ptr(), pts.len() as _);
            b.FPDFAnnot_SetRect(
                ink,
                &FS_RECTF {
                    left: r[0] - 2.0,
                    top: r[3] + 52.0,
                    right: r[0] + 160.0,
                    bottom: r[3] + 18.0,
                },
            );
            b.FPDFPage_CloseAnnot(ink);
            b.FPDFPage_CloseAnnot(annot);
            let mut sink = Sink {
                base: FPDF_FILEWRITE {
                    version: 1,
                    WriteBlock: Some(write_block),
                },
                buf: Vec::new(),
            };
            let ok = b.FPDF_SaveAsCopy(doc, &mut sink.base, FPDF_INCREMENTAL);
            b.FPDF_ClosePage(page);
            b.FPDF_CloseDocument(doc);
            (ok != 0, sink.buf)
        };
        std::fs::write(output, &bytes)?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "{}",
            serde_json::json!({"engine": "pdfium", "cmd": "annot_write_incremental", "file": input, "ok": ok, "ms": ms, "out_bytes": bytes.len()})
        );
        Ok(())
    }
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("list") => list(&a[2]),
        Some("write") => write(&a),
        Some("incremental") => raw::incremental(&a),
        _ => Err("list | write | incremental".into()),
    }
}
