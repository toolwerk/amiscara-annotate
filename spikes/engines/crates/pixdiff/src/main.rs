//! Pixelvergleich zweier PNGs: mittlere absolute Abweichung (0-255) und Anteil
//! der Pixel, deren groesste Kanalabweichung > Schwelle ist. Bei abweichender
//! Groesse wird auf die gemeinsame Flaeche beschnitten (Rundungsdifferenzen).
//! Aufruf: pixdiff <a.png> <b.png> [diff.png] [schwelle=48]

use std::fs::File;
use std::io::BufWriter;

fn load(path: &str) -> (u32, u32, Vec<u8>) {
    let dec = png::Decoder::new(std::io::BufReader::new(File::open(path).expect(path)));
    let mut r = dec.read_info().expect("png");
    let mut buf = vec![0; r.output_buffer_size().expect("size")];
    let info = r.next_frame(&mut buf).expect("frame");
    let ch = info.color_type.samples();
    let mut rgba = Vec::with_capacity((info.width * info.height * 4) as usize);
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
    let (aw, ah, ad) = load(&a[1]);
    let (bw, bh, bd) = load(&a[2]);
    let thr: i32 = a.get(4).map_or(48, |s| s.parse().expect("schwelle"));
    let (w, h) = (aw.min(bw), ah.min(bh));
    let mut sum = 0u64;
    let mut bad = 0u64;
    let mut diff = vec![255u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let ia = ((y * aw + x) * 4) as usize;
            let ib = ((y * bw + x) * 4) as usize;
            let mut m = 0;
            for c in 0..3 {
                let d = (ad[ia + c] as i32 - bd[ib + c] as i32).abs();
                sum += d as u64;
                m = m.max(d);
            }
            let o = ((y * w + x) * 4) as usize;
            if m > thr {
                bad += 1;
                diff[o..o + 4].copy_from_slice(&[255, 0, 0, 255]);
            } else {
                let g = 255 - (255 - ad[ia + 1]) / 4;
                diff[o..o + 4].copy_from_slice(&[g, g, g, 255]);
            }
        }
    }
    let n = (w * h) as f64;
    if let Some(out) = a.get(3).filter(|s| !s.is_empty()) {
        let mut enc = png::Encoder::new(BufWriter::new(File::create(out).expect("out")), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .expect("hdr")
            .write_image_data(&diff)
            .expect("write");
    }
    println!(
        "{{\"a\":\"{}\",\"b\":\"{}\",\"size_a\":[{aw},{ah}],\"size_b\":[{bw},{bh}],\"mae\":{:.3},\"bad_pct\":{:.3}}}",
        a[1],
        a[2],
        sum as f64 / (n * 3.0),
        bad as f64 * 100.0 / n
    );
}
