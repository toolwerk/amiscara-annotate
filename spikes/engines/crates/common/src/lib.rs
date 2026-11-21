//! Gemeinsamer Benchmark-Treiber fuer alle Engine-Spikes.
//!
//! Jede Engine implementiert [`Engine`]; [`run_cli`] stellt fuer alle die
//! gleichen Unterbefehle bereit und gibt pro Messung eine JSON-Zeile aus.

use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// RGBA8-Bitmap (nicht vormultipliert), Zeilen ohne Padding.
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Ein Zeichen mit Box in Seitenkoordinaten (Punkte, Ursprung oben links).
#[derive(Clone, Debug, serde::Serialize)]
pub struct TextChar {
    pub ch: char,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

pub trait Engine: Sync {
    type Doc;
    const NAME: &'static str;

    fn open(&self, path: &Path) -> Result<Self::Doc>;
    fn page_count(&self, doc: &Self::Doc) -> usize;
    /// Seitengroesse in Punkten (nach Rotation).
    fn page_size(&self, doc: &Self::Doc, page: usize) -> Result<(f32, f32)>;
    /// Rendert eine Seite in `width` x `height` Pixel (weisser Hintergrund).
    fn render(&self, doc: &Self::Doc, page: usize, width: u32, height: u32) -> Result<Bitmap>;
    /// Zeichen mit Positionen. Leerer Vektor, wenn die Engine das nicht kann.
    fn text_chars(&self, doc: &Self::Doc, page: usize) -> Result<Vec<TextChar>>;
    /// Volltextsuche (Treffer im ganzen Dokument). Standard: Textextraktion + naive Suche.
    fn search(&self, doc: &Self::Doc, needle: &str) -> Result<(usize, &'static str)> {
        let needle = needle.to_lowercase();
        let mut hits = 0;
        for p in 0..self.page_count(doc) {
            let text: String = self.text_chars(doc, p)?.iter().map(|c| c.ch).collect();
            hits += text.to_lowercase().matches(&needle).count();
        }
        Ok((hits, "textextraktion+naiv"))
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

pub fn target_size(w_pt: f32, h_pt: f32, scale: f32) -> (u32, u32) {
    (
        ((w_pt * scale).round() as u32).max(1),
        ((h_pt * scale).round() as u32).max(1),
    )
}

pub fn write_png(path: &Path, bmp: &Bitmap) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(BufWriter::new(file), bmp.width, bmp.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.write_header()?.write_image_data(&bmp.rgba)?;
    Ok(())
}

fn emit(v: serde_json::Value) {
    println!("{v}");
}

const USAGE: &str = "Befehle:
  open   <pdf> [runs]
  render <pdf> <page> <scale> [runs] [png]
  thumbs <pdf> <width_px> <threads> [max_pages]
  text   <pdf> [max_pages] [dump_page]
  search <pdf> <needle> [runs]
  pngs   <pdf> <scale> <outdir> [pages, z.B. 0,3,7]";

/// Gemeinsamer CLI-Einstieg. `make` erzeugt eine Engine-Instanz (pro Thread fuer `thumbs`).
pub fn run_cli<E: Engine>(engine: &E) -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let cmd = arg(0).ok_or(USAGE)?;
    let pdf = PathBuf::from(arg(1).ok_or(USAGE)?);
    let file = pdf.file_name().unwrap().to_string_lossy().to_string();
    match cmd {
        "open" => {
            let runs: usize = arg(2).map_or(5, |s| s.parse().unwrap());
            let mut times = Vec::new();
            let mut pages = 0;
            for _ in 0..runs {
                let t = Instant::now();
                let doc = engine.open(&pdf)?;
                pages = engine.page_count(&doc);
                // Seite 1 laden zaehlt zum "Oeffnen" dazu (Groesse abfragen).
                let _ = engine.page_size(&doc, 0)?;
                times.push(ms(t));
            }
            emit(
                serde_json::json!({"engine": E::NAME, "cmd": "open", "file": file,
                "pages": pages, "median_ms": median(times.clone()), "first_ms": times[0]}),
            );
        }
        "render" => {
            let page: usize = arg(2).ok_or(USAGE)?.parse()?;
            let scale: f32 = arg(3).ok_or(USAGE)?.parse()?;
            let runs: usize = arg(4).map_or(5, |s| s.parse().unwrap());
            let doc = engine.open(&pdf)?;
            let (w, h) = engine.page_size(&doc, page)?;
            let (pw, ph) = target_size(w, h, scale);
            let mut times = Vec::new();
            let mut last = None;
            for _ in 0..runs {
                let t = Instant::now();
                let bmp = engine.render(&doc, page, pw, ph)?;
                times.push(ms(t));
                last = Some(bmp);
            }
            if let (Some(out), Some(bmp)) = (arg(5), last.as_ref()) {
                write_png(Path::new(out), bmp)?;
            }
            emit(
                serde_json::json!({"engine": E::NAME, "cmd": "render", "file": file,
                "page": page, "scale": scale, "px": [pw, ph],
                "median_ms": median(times.clone()), "first_ms": times[0]}),
            );
        }
        "pngs" => {
            let scale: f32 = arg(2).ok_or(USAGE)?.parse()?;
            let outdir = PathBuf::from(arg(3).ok_or(USAGE)?);
            let doc = engine.open(&pdf)?;
            let pages: Vec<usize> = match arg(4) {
                Some(s) => s.split(',').map(|p| p.parse().unwrap()).collect(),
                None => (0..engine.page_count(&doc)).collect(),
            };
            let stem = pdf.file_stem().unwrap().to_string_lossy().to_string();
            for p in pages {
                let (w, h) = engine.page_size(&doc, p)?;
                let (pw, ph) = target_size(w, h, scale);
                let t = Instant::now();
                match engine.render(&doc, p, pw, ph) {
                    Ok(bmp) => {
                        let t_ms = ms(t);
                        write_png(&outdir.join(format!("{stem}_p{p}.png")), &bmp)?;
                        emit(
                            serde_json::json!({"engine": E::NAME, "cmd": "pngs", "file": file, "page": p, "ms": t_ms}),
                        );
                    }
                    Err(e) => emit(
                        serde_json::json!({"engine": E::NAME, "cmd": "pngs", "file": file, "page": p, "error": e.to_string()}),
                    ),
                }
            }
        }
        "thumbs" => {
            let width: u32 = arg(2).ok_or(USAGE)?.parse()?;
            let threads: usize = arg(3).ok_or(USAGE)?.parse()?;
            let total = {
                let doc = engine.open(&pdf)?;
                let n = engine.page_count(&doc);
                arg(4).map_or(n, |s| s.parse::<usize>().unwrap().min(n))
            };
            let next = AtomicUsize::new(0);
            let errors = AtomicUsize::new(0);
            let t = Instant::now();
            std::thread::scope(|s| {
                for _ in 0..threads {
                    s.spawn(|| {
                        // Jeder Thread oeffnet das Dokument selbst.
                        let doc = engine.open(&pdf).expect("open");
                        loop {
                            let p = next.fetch_add(1, Ordering::Relaxed);
                            if p >= total {
                                break;
                            }
                            let ok = engine.page_size(&doc, p).and_then(|(w, h)| {
                                let s = width as f32 / w;
                                let (pw, ph) = target_size(w, h, s);
                                engine.render(&doc, p, pw, ph)
                            });
                            if ok.is_err() {
                                errors.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    });
                }
            });
            let total_ms = ms(t);
            emit(
                serde_json::json!({"engine": E::NAME, "cmd": "thumbs", "file": file,
                "pages": total, "width": width, "threads": threads, "total_ms": total_ms,
                "ms_per_page": total_ms / total as f64, "errors": errors.load(Ordering::Relaxed)}),
            );
        }
        "text" => {
            let doc = engine.open(&pdf)?;
            let n = engine.page_count(&doc);
            let max = arg(2).map_or(n, |s| s.parse::<usize>().unwrap().min(n));
            let t = Instant::now();
            let mut chars = 0;
            let mut nonspace = 0;
            for p in 0..max {
                let v = engine.text_chars(&doc, p)?;
                chars += v.len();
                nonspace += v.iter().filter(|c| !c.ch.is_whitespace()).count();
            }
            let total_ms = ms(t);
            if let Some(dp) = arg(3) {
                let dp: usize = dp.parse()?;
                let v = engine.text_chars(&doc, dp)?;
                let text: String = v.iter().map(|c| c.ch).collect();
                let sample: Vec<_> = v
                    .iter()
                    .filter(|c| !c.ch.is_whitespace())
                    .take(5)
                    .cloned()
                    .collect();
                emit(
                    serde_json::json!({"engine": E::NAME, "cmd": "text_dump", "file": file,
                    "page": dp, "text_head": text.chars().take(300).collect::<String>(), "first_chars": sample}),
                );
            }
            emit(
                serde_json::json!({"engine": E::NAME, "cmd": "text", "file": file,
                "pages": max, "chars": chars, "nonspace_chars": nonspace, "total_ms": total_ms,
                "ms_per_page": total_ms / max as f64}),
            );
        }
        "search" => {
            let needle = arg(2).ok_or(USAGE)?;
            let runs: usize = arg(3).map_or(3, |s| s.parse().unwrap());
            let doc = engine.open(&pdf)?;
            let mut times = Vec::new();
            let mut hits = (0, "");
            for _ in 0..runs {
                let t = Instant::now();
                hits = engine.search(&doc, needle)?;
                times.push(ms(t));
            }
            emit(
                serde_json::json!({"engine": E::NAME, "cmd": "search", "file": file,
                "needle": needle, "hits": hits.0, "method": hits.1,
                "median_ms": median(times.clone()), "first_ms": times[0]}),
            );
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
