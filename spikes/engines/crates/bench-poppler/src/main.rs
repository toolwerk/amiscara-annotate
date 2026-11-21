//! Poppler (GPL) ueber poppler-rs/poppler-glib + Cairo. Nur Vergleichsmessung.
//! poppler-rs bietet keine sichere API fuer Zeichenpositionen
//! (poppler_page_get_text_layout), daher liefert `text_chars` Boxen = 0.

use ::common::{Bitmap, Engine, Result, TextChar};
use poppler::Document;
use std::path::Path;

struct Poppler;

impl Engine for Poppler {
    type Doc = Document;
    const NAME: &'static str = "poppler";

    fn open(&self, path: &Path) -> Result<Document> {
        let uri = format!("file://{}", std::fs::canonicalize(path)?.display());
        Ok(Document::from_file(&uri, None)?)
    }

    fn page_count(&self, doc: &Document) -> usize {
        doc.n_pages() as usize
    }

    fn page_size(&self, doc: &Document, page: usize) -> Result<(f32, f32)> {
        let (w, h) = doc.page(page as i32).ok_or("page")?.size();
        Ok((w as f32, h as f32))
    }

    fn render(&self, doc: &Document, page: usize, width: u32, height: u32) -> Result<Bitmap> {
        let p = doc.page(page as i32).ok_or("page")?;
        let (pw, ph) = p.size();
        let mut surf =
            cairo::ImageSurface::create(cairo::Format::Rgb24, width as i32, height as i32)?;
        {
            let cr = cairo::Context::new(&surf)?;
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.paint()?;
            cr.scale(width as f64 / pw, height as f64 / ph);
            p.render(&cr);
        }
        surf.flush();
        let stride = surf.stride() as usize;
        let data = surf.data()?;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height as usize {
            for px in data[y * stride..y * stride + width as usize * 4].chunks_exact(4) {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        Ok(Bitmap {
            width,
            height,
            rgba,
        })
    }

    fn text_chars(&self, doc: &Document, page: usize) -> Result<Vec<TextChar>> {
        let p = doc.page(page as i32).ok_or("page")?;
        let t = p.text().map(|s| s.to_string()).unwrap_or_default();
        Ok(t.chars()
            .map(|ch| TextChar {
                ch,
                x0: 0.0,
                y0: 0.0,
                x1: 0.0,
                y1: 0.0,
            })
            .collect())
    }

    fn search(&self, doc: &Document, needle: &str) -> Result<(usize, &'static str)> {
        let mut hits = 0;
        for i in 0..doc.n_pages() {
            hits += doc.page(i).ok_or("page")?.find_text(needle).len();
        }
        Ok((hits, "poppler_page_find_text"))
    }
}

fn main() -> Result<()> {
    ::common::run_cli(&Poppler)
}
