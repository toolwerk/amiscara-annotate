//! PDFium ueber pdfium-render: Rendering, Text mit Positionen, native Suche.

use ::common::{Bitmap, Engine, Result, TextChar};
use bench_pdfium::pdfium;
use pdfium_render::prelude::*;
use std::path::Path;

struct Pdfium_;

impl Engine for Pdfium_ {
    type Doc = PdfDocument<'static>;
    const NAME: &'static str = "pdfium";

    fn open(&self, path: &Path) -> Result<Self::Doc> {
        Ok(pdfium().load_pdf_from_file(path, None)?)
    }

    fn page_count(&self, doc: &Self::Doc) -> usize {
        doc.pages().len() as usize
    }

    fn page_size(&self, doc: &Self::Doc, page: usize) -> Result<(f32, f32)> {
        let p = doc.pages().get(page as PdfPageIndex)?;
        Ok((p.width().value, p.height().value))
    }

    fn render(&self, doc: &Self::Doc, page: usize, width: u32, height: u32) -> Result<Bitmap> {
        let p = doc.pages().get(page as PdfPageIndex)?;
        let cfg = PdfRenderConfig::new()
            .set_target_width(width as Pixels)
            .set_target_height(height as Pixels)
            .render_annotations(true)
            .render_form_data(true);
        let bmp = p.render_with_config(&cfg)?;
        Ok(Bitmap {
            width: bmp.width() as u32,
            height: bmp.height() as u32,
            rgba: bmp.as_rgba_bytes(),
        })
    }

    fn text_chars(&self, doc: &Self::Doc, page: usize) -> Result<Vec<TextChar>> {
        let p = doc.pages().get(page as PdfPageIndex)?;
        let h = p.height().value;
        let text = p.text()?;
        let mut out = Vec::new();
        for c in text.chars().iter() {
            let Some(ch) = c.unicode_char() else { continue };
            let r = c.loose_bounds().unwrap_or(PdfRect::zero());
            out.push(TextChar {
                ch,
                x0: r.left().value,
                y0: h - r.top().value,
                x1: r.right().value,
                y1: h - r.bottom().value,
            });
        }
        Ok(out)
    }

    fn search(&self, doc: &Self::Doc, needle: &str) -> Result<(usize, &'static str)> {
        let mut hits = 0;
        let opts = PdfSearchOptions::new();
        for p in doc.pages().iter() {
            let text = p.text()?;
            let s = text.search(needle, &opts)?;
            while s.find_next().is_some() {
                hits += 1;
            }
        }
        Ok((hits, "FPDFText_Find"))
    }
}

fn main() -> Result<()> {
    // Bibliothek vor den Messungen binden, damit `open` nur das Oeffnen misst.
    let _ = pdfium();
    ::common::run_cli(&Pdfium_)
}
