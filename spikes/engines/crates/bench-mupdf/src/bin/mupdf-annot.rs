//! Annotations- und Formular-Spike fuer MuPDF.
//!
//!   list <pdf>
//!   write <in> <out> <seite0> x0 y0 x1 y1 [feld=wert]   inkrementell gespeichert
//!
//! Rechteck in PDF-Punkten (Ursprung unten links) wie bei den anderen Spikes;
//! MuPDF arbeitet intern mit Ursprung oben links, daher die Umrechnung.

use mupdf::pdf::{PdfDocument, PdfWriteOptions};
use mupdf::{Point, Quad, Rect};
use std::collections::BTreeMap;
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn list(path: &str) -> Result<()> {
    let t = Instant::now();
    let doc = PdfDocument::open(path)?;
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let mut fields = 0;
    let mut first = Vec::new();
    for i in 0..doc.page_count()? {
        let page = doc.load_pdf_page(i)?;
        for a in page.annotations() {
            *types.entry(format!("{:?}", a.r#type()?)).or_default() += 1;
        }
        for w in page.widgets() {
            fields += 1;
            if first.len() < 3 {
                first.push(format!("{:?}={:?}", w.name()?, w.value()?));
            }
        }
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{{\"engine\":\"mupdf\",\"cmd\":\"annot_list\",\"file\":\"{path}\",\"ms\":{ms:.2},\"annot_types\":{types:?},\"fields\":{fields},\"first_fields\":{first:?}}}"
    );
    Ok(())
}

fn write(a: &[String]) -> Result<()> {
    let (input, output) = (&a[2], &a[3]);
    let page_no: i32 = a[4].parse()?;
    let r: Vec<f32> = a[5..9].iter().map(|s| s.parse().unwrap_or(0.0)).collect();
    let t = Instant::now();
    let mut doc = PdfDocument::open(input)?;
    let mut page = doc.load_pdf_page(page_no)?;
    let h = {
        let b = page.bounds()?;
        b.y1 - b.y0
    };
    let (x0, x1, top, bottom) = (r[0], r[2], h - r[3], h - r[1]);
    let quad = Quad::new(
        Point::new(x0, top),
        Point::new(x1, top),
        Point::new(x0, bottom),
        Point::new(x1, bottom),
    );
    let mut hl = page.add_highlight_annotation(vec![quad])?;
    hl.set_contents("Highlight von MuPDF")?;
    hl.update()?;
    let stroke: Vec<Point> = (0..20)
        .map(|k| {
            Point::new(
                x0 + k as f32 * 8.0,
                top - 35.0 - 12.0 * ((k as f32) / 2.0).sin(),
            )
        })
        .collect();
    let mut ink = page.add_ink_annotation(vec![stroke])?;
    ink.update()?;
    let mut note = page.add_text_annotation(
        Rect::new(x1 + 10.0, top, x1 + 30.0, top + 20.0),
        "Notiz von MuPDF",
    )?;
    note.update()?;
    page.update()?;

    let mut filled = None;
    if let Some((name, value)) = a.get(9).and_then(|s| s.split_once('=')) {
        'outer: for i in 0..doc.page_count()? {
            let p = doc.load_pdf_page(i)?;
            for mut w in p.widgets() {
                if w.name()?.is_some_and(|n| n.ends_with(name)) {
                    w.set_value(&mut doc, value, true)?;
                    w.update()?;
                    filled = Some(name.to_string());
                    break 'outer;
                }
            }
        }
    }
    let mut opts = PdfWriteOptions::default();
    opts.set_incremental(true);
    doc.save_with_options(output, opts)?;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{{\"engine\":\"mupdf\",\"cmd\":\"annot_write_incremental\",\"file\":\"{input}\",\"ms\":{ms:.2},\"filled\":{filled:?}}}"
    );
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("list") => list(&a[2]),
        Some("write") => write(&a),
        _ => Err("list | write".into()),
    }
}
