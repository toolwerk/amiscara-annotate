//! Colours of the rendered page: normal, sepia or night.
//!
//! The core recolours the pixels of a tile itself instead of leaving it to a layer filter
//! of the shell, which the iPad does not offer. Every shell gets the same pages.

use annotate_engine::{PageSize, Rect, Tile, TileRequest};

/// How a page is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PageStyle {
    /// Colours of the PDF.
    #[default]
    Normal,
    /// Warm paper: white becomes [`SEPIA_PAPER`], black becomes [`SEPIA_INK`]. Images too.
    Sepia,
    /// Dark page with light text, hues kept; images stay as they are (see [`apply`]).
    Night,
}

/// Paper colour of [`PageStyle::Sepia`], `#F4ECD8`.
pub const SEPIA_PAPER: [u8; 3] = [0xF4, 0xEC, 0xD8];
/// Ink colour of [`PageStyle::Sepia`], `#433422`.
pub const SEPIA_INK: [u8; 3] = [0x43, 0x34, 0x22];
/// Darkest value of [`PageStyle::Night`]: white paper becomes this grey.
pub const NIGHT_DARKEST: u8 = 30;
/// Lightest value of [`PageStyle::Night`]: black text becomes this grey.
pub const NIGHT_LIGHTEST: u8 = 225;
/// Share of the page area from which an image counts as a scan and is inverted in
/// [`PageStyle::Night`]; a scan would otherwise stay a bright page.
pub const SCAN_SHARE: f32 = 0.8;

/// Recolours `tile`, rendered for `request`, in `style`.
///
/// `page` is the size of the displayed page, `images` the image boxes of the page in its
/// points ([`annotate_engine::PdfEngine::image_rects`]); only [`PageStyle::Night`] reads
/// them. Night leaves the pixels of images unchanged, except images that cover at least
/// [`SCAN_SHARE`] of the page. Alpha stays unchanged.
pub fn apply(
    tile: &mut Tile,
    request: &TileRequest,
    page: PageSize,
    images: &[Rect],
    style: PageStyle,
) {
    match style {
        PageStyle::Normal => {}
        PageStyle::Sepia => {
            let table: [[u8; 256]; 3] = std::array::from_fn(|channel| {
                let (ink, paper) = (
                    u32::from(SEPIA_INK[channel]),
                    u32::from(SEPIA_PAPER[channel]),
                );
                std::array::from_fn(|v| {
                    // paper >= ink in every channel, the result stays within ink..=paper.
                    (ink + v as u32 * (paper - ink) / 255) as u8
                })
            });
            for px in tile.rgba.as_chunks_mut::<4>().0 {
                for channel in 0..3 {
                    px[channel] = table[channel][usize::from(px[channel])];
                }
            }
        }
        PageStyle::Night => {
            let kept = kept_areas(tile, request, page, images);
            // One mask per tile instead of testing every area at every pixel: the cost is
            // the pixels plus the kept areas, however many images the page has.
            let width = tile.width as usize;
            let mut mask = vec![
                false;
                if kept.is_empty() {
                    0
                } else {
                    tile.rgba.len() / 4
                }
            ];
            for area in &kept {
                for y in area.y0..area.y1 {
                    let row = y as usize * width;
                    mask[row + area.x0 as usize..row + area.x1 as usize].fill(true);
                }
            }
            for (index, px) in tile.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                if !mask.get(index).copied().unwrap_or(false) {
                    night(px);
                }
            }
        }
    }
}

/// Inverts the lightness of one RGBA pixel and keeps its hue: each channel becomes
/// `c + 255 - max - min`, then the range is pressed into `NIGHT_DARKEST..=NIGHT_LIGHTEST`.
fn night(px: &mut [u8; 4]) {
    let (r, g, b) = (u32::from(px[0]), u32::from(px[1]), u32::from(px[2]));
    let sum = r.max(g).max(b) + r.min(g).min(b);
    let span = u32::from(NIGHT_LIGHTEST - NIGHT_DARKEST);
    for c in &mut px[..3] {
        // max + min - c lies within min..=max, so the inverted value stays in 0..=255.
        let inverted = 255 + u32::from(*c) - sum;
        *c = (u32::from(NIGHT_DARKEST) + inverted * span / 255) as u8;
    }
}

/// Pixel area of a tile: `x0..x1` and `y0..y1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

/// Areas of the tile that night mode leaves unchanged: every image box scaled to the tile,
/// rounded outwards and clipped to it. Images of at least [`SCAN_SHARE`] of the page are
/// not kept.
fn kept_areas(tile: &Tile, request: &TileRequest, page: PageSize, images: &[Rect]) -> Vec<Area> {
    let page_area = page.width * page.height;
    let scale = request.scale;
    // A pixel of the scaled page, already rounded, as a pixel of the tile.
    let to_tile = |value: f32, origin: u32, limit: u32| -> u32 {
        let value = value - origin as f32;
        if value.is_nan() || value <= 0.0 {
            0
        } else {
            // `as` saturates, the minimum keeps it on the tile.
            (value as u32).min(limit)
        }
    };
    images
        .iter()
        .filter(|r| !(page_area > 0.0 && r.width() * r.height() >= SCAN_SHARE * page_area))
        .filter_map(|r| {
            let area = Area {
                x0: to_tile((r.left * scale).floor(), request.x, tile.width),
                y0: to_tile((r.top * scale).floor(), request.y, tile.height),
                x1: to_tile((r.right * scale).ceil(), request.x, tile.width),
                y1: to_tile((r.bottom * scale).ceil(), request.y, tile.height),
            };
            (area.x0 < area.x1 && area.y0 < area.y1).then_some(area)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: PageSize = PageSize {
        width: 100.0,
        height: 100.0,
    };

    fn request(x: u32, y: u32, size: u32, scale: f32) -> TileRequest {
        TileRequest {
            page: 0,
            x,
            y,
            width: size,
            height: size,
            scale,
        }
    }

    fn filled(size: u32, rgba: [u8; 4]) -> Tile {
        Tile {
            width: size,
            height: size,
            rgba: rgba.repeat(size as usize * size as usize),
        }
    }

    fn pixel(tile: &Tile, x: u32, y: u32) -> [u8; 4] {
        let start = (y as usize * tile.width as usize + x as usize) * 4;
        let mut px = [0; 4];
        px.copy_from_slice(&tile.rgba[start..start + 4]);
        px
    }

    fn styled(rgba: [u8; 4], style: PageStyle) -> [u8; 4] {
        let mut tile = filled(1, rgba);
        apply(&mut tile, &request(0, 0, 1, 1.0), PAGE, &[], style);
        pixel(&tile, 0, 0)
    }

    #[test]
    fn normal_changes_nothing() {
        assert_eq!(
            styled([12, 34, 56, 255], PageStyle::Normal),
            [12, 34, 56, 255]
        );
    }

    #[test]
    fn night_inverts_lightness() {
        assert_eq!(
            styled([255, 255, 255, 255], PageStyle::Night),
            [30, 30, 30, 255]
        );
        assert_eq!(
            styled([0, 0, 0, 255], PageStyle::Night),
            [225, 225, 225, 255]
        );
        // Alpha stays.
        assert_eq!(styled([255, 255, 255, 128], PageStyle::Night)[3], 128);
    }

    #[test]
    fn night_keeps_the_hue() {
        let [r, g, b, _] = styled([255, 0, 0, 255], PageStyle::Night);
        assert!(r > g && g == b, "red became {r} {g} {b}");
        // Dark blue becomes a lighter blue.
        let [r, g, b, _] = styled([0, 0, 128, 255], PageStyle::Night);
        assert!(b > r && r == g && r > 30, "blue became {r} {g} {b}");
    }

    #[test]
    fn sepia_maps_white_and_black() {
        let [r, g, b, a] = styled([255, 255, 255, 255], PageStyle::Sepia);
        assert_eq!([r, g, b], SEPIA_PAPER);
        assert_eq!(a, 255);
        let [r, g, b, _] = styled([0, 0, 0, 255], PageStyle::Sepia);
        assert_eq!([r, g, b], SEPIA_INK);
    }

    #[test]
    fn sepia_tints_images_too() {
        let mut tile = filled(4, [255, 255, 255, 255]);
        let image = Rect {
            left: 0.0,
            top: 0.0,
            right: 4.0,
            bottom: 4.0,
        };
        apply(
            &mut tile,
            &request(0, 0, 4, 1.0),
            PAGE,
            &[image],
            PageStyle::Sepia,
        );
        let [r, g, b, _] = pixel(&tile, 1, 1);
        assert_eq!([r, g, b], SEPIA_PAPER);
    }

    #[test]
    fn night_leaves_image_pixels_alone() {
        // Tile 10..20 x 10..20 of the page at scale 2 (pixels 20..40); image 12.2..15.6
        // x 11..14, rounded outwards to pixels 24..32 x 22..28 of the page.
        let mut tile = filled(20, [255, 255, 255, 255]);
        let image = Rect {
            left: 12.2,
            top: 11.0,
            right: 15.6,
            bottom: 14.0,
        };
        apply(
            &mut tile,
            &request(20, 20, 20, 2.0),
            PAGE,
            &[image],
            PageStyle::Night,
        );
        for (x, y) in [(4, 2), (11, 7), (8, 5)] {
            assert_eq!(
                pixel(&tile, x, y),
                [255, 255, 255, 255],
                "image pixel {x},{y}"
            );
        }
        for (x, y) in [(3, 2), (12, 2), (4, 1), (4, 8), (0, 0), (19, 19)] {
            assert_eq!(pixel(&tile, x, y), [30, 30, 30, 255], "page pixel {x},{y}");
        }
    }

    #[test]
    fn night_clips_images_to_the_tile() {
        // Image reaches past the left and top edge of the tile.
        let mut tile = filled(10, [255, 255, 255, 255]);
        let image = Rect {
            left: 0.0,
            top: 0.0,
            right: 15.0,
            bottom: 12.0,
        };
        apply(
            &mut tile,
            &request(10, 10, 10, 1.0),
            PAGE,
            &[image],
            PageStyle::Night,
        );
        assert_eq!(pixel(&tile, 0, 0), [255, 255, 255, 255]);
        assert_eq!(pixel(&tile, 4, 1), [255, 255, 255, 255]);
        assert_eq!(pixel(&tile, 5, 1), [30, 30, 30, 255]);
        assert_eq!(pixel(&tile, 4, 2), [30, 30, 30, 255]);
    }

    #[test]
    fn night_inverts_a_scan() {
        // An image over 90 % of the page is a scan: it is inverted like the page.
        let mut tile = filled(10, [255, 255, 255, 255]);
        let scan = Rect {
            left: 0.0,
            top: 0.0,
            right: 100.0,
            bottom: 90.0,
        };
        apply(
            &mut tile,
            &request(0, 0, 10, 1.0),
            PAGE,
            &[scan],
            PageStyle::Night,
        );
        assert_eq!(pixel(&tile, 5, 5), [30, 30, 30, 255]);
    }
}
