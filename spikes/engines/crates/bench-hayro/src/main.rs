//! hayro (reines Rust): Rendering ueber `hayro`, Text ueber ein eigenes
//! `Device` auf `hayro-interpret` (hayro hat keine fertige Textextraktion).

use common::{Bitmap, Engine, Result, TextChar};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Point, Rect};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, RenderContent, SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use std::path::Path;
use std::sync::Arc;

struct Hayro;

/// Sammelt Glyphen samt Geraeteposition (Punkte, Ursprung oben links).
struct TextCollector {
    chars: Vec<TextChar>,
}

impl<'a> Device<'a> for TextCollector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for g in run.glyphs() {
            let t: Affine = props.transform * g.transform();
            let Some(u) = g.as_unicode() else { continue };
            // Glyphraum in 1/1000 em (UNITS_PER_EM = 1000).
            let adv = match &**g {
                Glyph::Outline(o) => o.advance_width().unwrap_or(500.0),
                Glyph::Type3(t3) => t3.advance_width().unwrap_or(500.0),
            };
            let quad = [
                t * Point::new(0.0, -200.0),
                t * Point::new(adv as f64, -200.0),
                t * Point::new(adv as f64, 800.0),
                t * Point::new(0.0, 800.0),
            ];
            let r = quad
                .iter()
                .fold(Rect::new(f64::MAX, f64::MAX, f64::MIN, f64::MIN), |r, p| {
                    Rect::new(r.x0.min(p.x), r.y0.min(p.y), r.x1.max(p.x), r.y1.max(p.y))
                });
            let s = match u {
                hayro::hayro_interpret::hayro_cmap::BfString::Char(c) => c.to_string(),
                hayro::hayro_interpret::hayro_cmap::BfString::String(s) => s,
            };
            for ch in s.chars() {
                self.chars.push(TextChar {
                    ch,
                    x0: r.x0 as f32,
                    y0: r.y0 as f32,
                    x1: r.x1 as f32,
                    y1: r.y1 as f32,
                });
            }
        }
    }
}

impl Engine for Hayro {
    type Doc = Pdf;
    const NAME: &'static str = "hayro";

    fn open(&self, path: &Path) -> Result<Pdf> {
        let data = std::fs::read(path)?;
        Pdf::new(Arc::new(data)).map_err(|e| format!("hayro: {e:?}").into())
    }

    fn page_count(&self, doc: &Pdf) -> usize {
        doc.pages().len()
    }

    fn page_size(&self, doc: &Pdf, page: usize) -> Result<(f32, f32)> {
        let p = doc.pages().get(page).ok_or("page")?;
        Ok(p.render_dimensions())
    }

    fn render(&self, doc: &Pdf, page: usize, width: u32, height: u32) -> Result<Bitmap> {
        let p = doc.pages().get(page).ok_or("page")?;
        let (w, h) = p.render_dimensions();
        let cache = RenderCache::new();
        // Kleine Zugabe, weil hayro die Zielgroesse abschneidet statt rundet.
        let pix = render(
            p,
            &cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: (width as f32 + 0.01) / w,
                y_scale: (height as f32 + 0.01) / h,
                bg_color: WHITE,
            },
        );
        // Weisser Hintergrund => voll deckend, vormultipliert == nicht vormultipliert.
        Ok(Bitmap {
            width: pix.width() as u32,
            height: pix.height() as u32,
            rgba: pix.data_as_u8_slice().to_vec(),
        })
    }

    fn text_chars(&self, doc: &Pdf, page: usize) -> Result<Vec<TextChar>> {
        let p = doc.pages().get(page).ok_or("page")?;
        let (w, h) = p.render_dimensions();
        let cache = InterpreterCache::new();
        let settings = InterpreterSettings {
            render_content: RenderContent::PAGE,
            ..Default::default()
        };
        let mut ctx = Context::new(
            p.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, w as f64, h as f64),
            &cache,
            p.xref(),
            settings,
        );
        let mut dev = TextCollector { chars: Vec::new() };
        interpret_page(p, &mut ctx, &mut dev);
        Ok(dev.chars)
    }
}

use hayro::hayro_interpret::util::TransformExt;

fn main() -> Result<()> {
    common::run_cli(&Hayro)
}
