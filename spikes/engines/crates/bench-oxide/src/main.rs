//! pdf_oxide (reines Rust, MIT/Apache) als Zusatzkandidat: Rendering (tiny-skia),
//! Zeichen mit Boxen und eingebaute Suche.

use ::common::{Bitmap, Engine, Result, TextChar};
use pdf_oxide::PdfDocument;
use pdf_oxide::rendering::{ImageFormat, RenderOptions, render_page_fit};
use pdf_oxide::search::{SearchOptions, TextSearcher};
use std::path::Path;

struct Oxide;

impl Engine for Oxide {
    type Doc = PdfDocument;
    const NAME: &'static str = "oxide";

    fn open(&self, path: &Path) -> Result<PdfDocument> {
        Ok(PdfDocument::open(path)?)
    }

    fn page_count(&self, doc: &PdfDocument) -> usize {
        doc.page_count().unwrap_or(0)
    }

    fn page_size(&self, doc: &PdfDocument, page: usize) -> Result<(f32, f32)> {
        let (x0, y0, x1, y1) = doc.get_page_visible_box(page)?;
        Ok((x1 - x0, y1 - y0))
    }

    fn render(&self, doc: &PdfDocument, page: usize, width: u32, height: u32) -> Result<Bitmap> {
        let mut opts = RenderOptions::default();
        opts.format = ImageFormat::RawRgba8;
        opts.max_output_pixels = 200_000_000;
        let img = render_page_fit(doc, page, width, height, &opts)?;
        Ok(Bitmap {
            width: img.width,
            height: img.height,
            rgba: img.data,
        })
    }

    fn text_chars(&self, doc: &PdfDocument, page: usize) -> Result<Vec<TextChar>> {
        Ok(doc
            .extract_chars(page)?
            .into_iter()
            .map(|c| TextChar {
                ch: c.char,
                x0: c.bbox.x,
                y0: c.bbox.y,
                x1: c.bbox.x + c.bbox.width,
                y1: c.bbox.y + c.bbox.height,
            })
            .collect())
    }

    fn search(&self, doc: &PdfDocument, needle: &str) -> Result<(usize, &'static str)> {
        let opts = SearchOptions {
            case_insensitive: true,
            literal: true,
            ..Default::default()
        };
        Ok((
            TextSearcher::search(doc, needle, &opts)?.len(),
            "TextSearcher",
        ))
    }
}

fn main() -> Result<()> {
    ::common::run_cli(&Oxide)
}
