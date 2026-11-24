//! Boxes of lines and the quads of an anchor.

use annotate_engine::{PageText, Rect, TextChar};

/// Boxes of the lines that `chars` cover, in their order, in points of the displayed page.
/// Characters without a box (generated ones) are left out. A character joins the box being
/// built if it overlaps it vertically by at least half the smaller of both heights and the
/// horizontal gap between them is at most its own height; otherwise it starts a new box.
#[must_use]
pub fn line_rects(chars: &[TextChar]) -> Vec<Rect> {
    let mut rects: Vec<Rect> = Vec::new();
    for bounds in chars.iter().filter_map(|c| c.bounds) {
        if let Some(line) = rects.last_mut()
            && same_line(line, &bounds)
        {
            line.left = line.left.min(bounds.left);
            line.top = line.top.min(bounds.top);
            line.right = line.right.max(bounds.right);
            line.bottom = line.bottom.max(bounds.bottom);
        } else {
            rects.push(bounds);
        }
    }
    rects
}

/// Whether `next` continues the line `line` (see [`line_rects`]).
#[must_use]
pub fn same_line(line: &Rect, next: &Rect) -> bool {
    let overlap = line.bottom.min(next.bottom) - line.top.max(next.top);
    let smaller = line.height().min(next.height());
    let gap = (next.left - line.right).max(line.left - next.right);
    overlap >= 0.5 * smaller && gap <= next.height()
}

/// Quads of the characters `start..end` of `text`, one per line box ([`line_rects`]), as
/// PDF QuadPoints `[x1, y1, x2, y2, x3, y3, x4, y4]` in PDF page space: the displayed
/// corners top left, top right, bottom left and bottom right, each turned back with
/// [`PageText::frame`] and rounded to 1/100 point. The range is cut at the end of the text.
#[must_use]
pub fn quads(text: &PageText, start: usize, end: usize) -> Vec<[f64; 8]> {
    let end = end.min(text.chars.len());
    let start = start.min(end);
    line_rects(&text.chars[start..end])
        .iter()
        .map(|r| {
            let corner = |x: f32, y: f32| {
                let (px, py) = text.frame.to_pdf(x, y);
                (round(px), round(py))
            };
            let (x1, y1) = corner(r.left, r.top);
            let (x2, y2) = corner(r.right, r.top);
            let (x3, y3) = corner(r.left, r.bottom);
            let (x4, y4) = corner(r.right, r.bottom);
            [x1, y1, x2, y2, x3, y3, x4, y4]
        })
        .collect()
}

/// `value` rounded to 1/100, `-0.0` as `0.0`.
fn round(value: f32) -> f64 {
    let rounded = (f64::from(value) * 100.0).round() / 100.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

#[cfg(test)]
mod tests {
    use annotate_engine::PageFrame;

    use super::*;

    fn char_at(left: f32, top: f32) -> TextChar {
        TextChar {
            ch: 'x',
            bounds: Some(Rect {
                left,
                top,
                right: left + 5.0,
                bottom: top + 10.0,
            }),
            generated: false,
        }
    }

    #[test]
    fn line_rects_join_a_line_and_split_lines() {
        assert!(line_rects(&[]).is_empty());
        let space = TextChar {
            ch: ' ',
            bounds: None,
            generated: true,
        };
        // One line: the space has no box, the gap of 5 points is below the height.
        let one = line_rects(&[char_at(10.0, 20.0), space, char_at(20.0, 21.0)]);
        assert_eq!(
            one,
            [Rect {
                left: 10.0,
                top: 20.0,
                right: 25.0,
                bottom: 31.0
            }]
        );
        // The next line starts left again, below the first.
        let two = line_rects(&[
            char_at(10.0, 20.0),
            char_at(15.0, 20.0),
            char_at(10.0, 32.0),
        ]);
        assert_eq!(two.len(), 2, "{two:?}");
        assert_eq!((two[1].left, two[1].top), (10.0, 32.0));
        // Same height, but far apart: two boxes.
        assert_eq!(
            line_rects(&[char_at(10.0, 20.0), char_at(100.0, 20.0)]).len(),
            2
        );
    }

    /// A page of 200 x 100 points from (50, 20), turned by `rotation`, with one word of two
    /// characters whose displayed boxes span `left..left + 10` and `top..top + 10`.
    fn word(rotation: u16, left: f32, top: f32) -> PageText {
        PageText {
            chars: vec![char_at(left, top), char_at(left + 5.0, top)],
            frame: PageFrame {
                origin_x: 50.0,
                origin_y: 20.0,
                width: 200.0,
                height: 100.0,
                rotation,
            },
        }
    }

    #[test]
    fn quads_turn_back_for_every_rotation() {
        // Upright: displayed (10, 30)..(20, 40) is x 60..70, y 80..90 in PDF space; the
        // top edge is the larger y.
        assert_eq!(
            quads(&word(0, 10.0, 30.0), 0, 2),
            [[60.0, 90.0, 70.0, 90.0, 60.0, 80.0, 70.0, 80.0]]
        );
        // Turned by 90 degrees: displayed x is PDF y, displayed y is PDF x.
        assert_eq!(
            quads(&word(90, 10.0, 30.0), 0, 2),
            [[80.0, 30.0, 80.0, 40.0, 90.0, 30.0, 90.0, 40.0]]
        );
        // Upside down: x = 250 - displayed x, y = 20 + displayed y.
        assert_eq!(
            quads(&word(180, 10.0, 30.0), 0, 2),
            [[240.0, 50.0, 230.0, 50.0, 240.0, 60.0, 230.0, 60.0]]
        );
        // Turned by 270 degrees: x = 250 - displayed y, y = 120 - displayed x.
        assert_eq!(
            quads(&word(270, 10.0, 30.0), 0, 2),
            [[220.0, 110.0, 220.0, 100.0, 210.0, 110.0, 210.0, 100.0]]
        );
    }

    #[test]
    fn quads_round_to_a_hundredth_and_cut_the_range() {
        let text = word(0, 10.004, 30.0051);
        let quads = quads(&text, 0, 99);
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0][0], 60.0);
        assert_eq!(quads[0][1], 89.99);
        assert!(super::quads(&text, 5, 9).is_empty());
        // Rounding never gives a negative zero.
        assert!(round(-0.001).is_sign_positive());
    }
}
