//! MuPDF ueber das `mupdf`-Crate (AGPL-3.0): Rendering, stext, native Suche.

use ::common::{Bitmap, Engine, Result, TextChar};
use mupdf::{Colorspace, Document, Matrix, TextPageFlags};
use std::path::Path;

struct MuPdf;

impl Engine for MuPdf {
    type Doc = Document;
    const NAME: &'static str = "mupdf";

    fn open(&self, path: &Path) -> Result<Document> {
        Ok(Document::open(path.to_str().ok_or("pfad")?)?)
    }

    fn page_count(&self, doc: &Document) -> usize {
        doc.page_count().unwrap_or(0) as usize
    }

    fn page_size(&self, doc: &Document, page: usize) -> Result<(f32, f32)> {
        let b = doc.load_page(page as i32)?.bounds()?;
        Ok((b.x1 - b.x0, b.y1 - b.y0))
    }

    fn render(&self, doc: &Document, page: usize, width: u32, height: u32) -> Result<Bitmap> {
        let p = doc.load_page(page as i32)?;
        let b = p.bounds()?;
        let m = Matrix::new_scale(width as f32 / (b.x1 - b.x0), height as f32 / (b.y1 - b.y0));
        let pix = p.to_pixmap(&m, &Colorspace::device_rgb(), false, true)?;
        let (w, h, n, stride) = (
            pix.width(),
            pix.height(),
            pix.n() as usize,
            pix.stride() as usize,
        );
        let s = pix.samples();
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            let row = &s[y * stride..y * stride + w as usize * n];
            for px in row.chunks_exact(n) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        Ok(Bitmap {
            width: w,
            height: h,
            rgba,
        })
    }

    fn text_chars(&self, doc: &Document, page: usize) -> Result<Vec<TextChar>> {
        let p = doc.load_page(page as i32)?;
        let tp = p.to_text_page(TextPageFlags::empty())?;
        let mut out = Vec::new();
        for block in tp.blocks() {
            for line in block.lines() {
                for c in line.chars() {
                    let Some(ch) = c.char() else { continue };
                    let q = c.quad();
                    let xs = [q.ul.x, q.ur.x, q.ll.x, q.lr.x];
                    let ys = [q.ul.y, q.ur.y, q.ll.y, q.lr.y];
                    out.push(TextChar {
                        ch,
                        x0: xs.iter().cloned().fold(f32::MAX, f32::min),
                        y0: ys.iter().cloned().fold(f32::MAX, f32::min),
                        x1: xs.iter().cloned().fold(f32::MIN, f32::max),
                        y1: ys.iter().cloned().fold(f32::MIN, f32::max),
                    });
                }
            }
        }
        Ok(out)
    }

    fn search(&self, doc: &Document, needle: &str) -> Result<(usize, &'static str)> {
        let mut hits = 0;
        for i in 0..self.page_count(doc) {
            hits += doc.load_page(i as i32)?.search(needle, 10_000)?.len();
        }
        Ok((hits, "fz_search_page"))
    }
}

fn main() -> Result<()> {
    ::common::run_cli(&MuPdf)
}
