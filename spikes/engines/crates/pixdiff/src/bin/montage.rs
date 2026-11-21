//! Stapelt PNGs untereinander (zum Anschauen von Vergleichen).
//! Aufruf: montage <out.png> <a.png> <b.png> ...

use std::fs::File;
use std::io::BufWriter;

fn load(path: &str) -> (u32, u32, Vec<u8>) {
    let mut r = png::Decoder::new(std::io::BufReader::new(File::open(path).expect(path)))
        .read_info()
        .expect("png");
    let mut buf = vec![0; r.output_buffer_size().expect("size")];
    let info = r.next_frame(&mut buf).expect("frame");
    let ch = info.color_type.samples();
    let mut rgba = Vec::new();
    for px in buf[..info.buffer_size()].chunks_exact(ch) {
        match ch {
            4 => rgba.extend_from_slice(px),
            3 => rgba.extend_from_slice(&[px[0], px[1], px[2], 255]),
            _ => rgba.extend_from_slice(&[px[0], px[0], px[0], 255]),
        }
    }
    (info.width, info.height, rgba)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let imgs: Vec<_> = a[2..].iter().map(|p| load(p)).collect();
    let w = imgs.iter().map(|i| i.0).max().unwrap_or(1);
    let h: u32 = imgs.iter().map(|i| i.1 + 6).sum();
    let mut out = vec![128u8; (w * h * 4) as usize];
    let mut y0 = 0;
    for (iw, ih, d) in &imgs {
        for y in 0..*ih {
            let src = &d[(y * iw * 4) as usize..((y + 1) * iw * 4) as usize];
            let o = (((y0 + y) * w) * 4) as usize;
            out[o..o + src.len()].copy_from_slice(src);
        }
        y0 += ih + 6;
    }
    let mut enc = png::Encoder::new(BufWriter::new(File::create(&a[1]).expect("out")), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("hdr")
        .write_image_data(&out)
        .expect("write");
}
