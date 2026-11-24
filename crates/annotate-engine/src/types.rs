//! Plain data exchanged through [`crate::PdfEngine`].
//!
//! Every type here is owned data without pointers or handles, so it can cross a process
//! boundary unchanged.
//!
//! Coordinates are in PDF points of the displayed page: after `/Rotate` and relative to the
//! crop box, origin at the top left, y growing downwards.

/// Handle of an open document. An engine never reuses an id, not even after `close`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocumentId(pub u64);

/// Size of a displayed page in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// Axis-aligned rectangle in points of the displayed page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

/// A rectangular part of a page, rendered at `scale` pixels per point.
///
/// `x` and `y` are pixels of the page scaled by `scale`: the tile covers the pixels
/// `x..x + width` and `y..y + height` of that scaled page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileRequest {
    pub page: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

/// Rendered pixels of a tile: RGBA8, rows top to bottom, stride `width * 4`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One character of the page text, in engine order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextChar {
    /// The character, U+FFFD if the engine knows no Unicode value for it.
    pub ch: char,
    /// Box of the character, `None` for generated characters and when the engine has none.
    pub bounds: Option<Rect>,
    /// `true` if the engine inserted the character (for example a space or line break
    /// between text runs) and it is not drawn on the page.
    pub generated: bool,
}

/// All characters of a page. The position in `chars` is the character index.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageText {
    pub chars: Vec<TextChar>,
    /// How the displayed page lies in PDF page space, to turn the boxes in `chars` back
    /// into PDF coordinates (for example for the quads of an anchor).
    pub frame: PageFrame,
}

/// How the displayed page lies in PDF page space: the visible box and the page rotation.
///
/// PDF page space is the unrotated user space of the page, origin bottom left, y growing
/// upwards. The displayed page is the visible box turned by `rotation`, origin top left,
/// y growing downwards (see [`crate::types`]). [`PageFrame::default`] is all zero: a page
/// whose frame is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PageFrame {
    /// Bottom left corner of the visible box (crop box clipped to the media box) in PDF
    /// page space.
    pub origin_x: f32,
    pub origin_y: f32,
    /// Size of the visible box, unrotated.
    pub width: f32,
    pub height: f32,
    /// Clockwise rotation of the page in degrees: 0, 90, 180 or 270. Other values count
    /// as 0.
    pub rotation: u16,
}

impl PageFrame {
    /// The displayed point of the point `x`, `y` in PDF page space.
    #[must_use]
    pub fn to_display(&self, x: f32, y: f32) -> (f32, f32) {
        let (u, v) = (x - self.origin_x, y - self.origin_y);
        let (w, h) = (self.width, self.height);
        match self.rotation {
            90 => (v, u),
            180 => (w - u, v),
            270 => (h - v, w - u),
            _ => (u, h - v),
        }
    }

    /// The point in PDF page space of the displayed point `x`, `y`; the inverse of
    /// [`PageFrame::to_display`].
    #[must_use]
    pub fn to_pdf(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = (self.width, self.height);
        let (u, v) = match self.rotation {
            90 => (y, x),
            180 => (w - x, y),
            270 => (w - y, h - x),
            _ => (x, h - y),
        };
        (u + self.origin_x, v + self.origin_y)
    }
}

impl PageText {
    /// The characters as one string.
    pub fn text(&self) -> String {
        self.chars.iter().map(|c| c.ch).collect()
    }
}

/// Options of a text search. Both default to `false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
}

/// One match of a search.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub page: u32,
    /// Index of the first matched character in [`PageText::chars`].
    pub char_start: u32,
    /// Number of matched characters.
    pub char_count: u32,
    /// Boxes covering the match, one per line or text run.
    pub rects: Vec<Rect>,
}

/// Where a link leads.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    /// A place in the same document. `left` and `top` are the point of the target page that
    /// belongs at the top left of the view, in points of the displayed page; `None` keeps
    /// that axis of the view as it is.
    Page {
        page: u32,
        left: Option<f32>,
        top: Option<f32>,
    },
    /// An address outside the document, as written in the PDF.
    Uri(String),
}

/// A link on a page: the area to click, in points of the displayed page, and its target.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLink {
    pub rect: Rect,
    pub target: LinkTarget,
}

/// One entry of the document outline (the bookmarks of the PDF), in reading order.
///
/// The outline is a tree; [`crate::PdfEngine::outline`] lists it flat, depth first, with the
/// depth in `level` (0 for the top entries). A child directly follows its parent.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineEntry {
    /// Title of the entry, empty if the PDF has none.
    pub title: String,
    /// Depth in the tree, 0 for the top entries.
    pub level: u32,
    /// Where the entry leads, `None` if it has no target in this document.
    pub target: Option<OutlineTarget>,
}

/// Target of an outline entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlineTarget {
    pub page: u32,
    /// Top edge of the target in points of the displayed page, `None` for the top of the page.
    pub top: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_maps_there_and_back_for_every_rotation() {
        for rotation in [0, 90, 180, 270, 45] {
            let frame = PageFrame {
                origin_x: 50.0,
                origin_y: 20.0,
                width: 200.0,
                height: 100.0,
                rotation,
            };
            for (x, y) in [(50.0, 20.0), (250.0, 120.0), (60.5, 110.25), (149.0, 21.0)] {
                let (dx, dy) = frame.to_display(x, y);
                assert_eq!(frame.to_pdf(dx, dy), (x, y), "rotation {rotation}");
            }
        }
    }

    #[test]
    fn frame_puts_the_corners_where_the_page_shows_them() {
        let frame = |rotation| PageFrame {
            origin_x: 50.0,
            origin_y: 20.0,
            width: 200.0,
            height: 100.0,
            rotation,
        };
        // The top left corner of the visible box, unrotated, is the displayed origin.
        assert_eq!(frame(0).to_display(50.0, 120.0), (0.0, 0.0));
        // Turned clockwise by 90 degrees, the bottom left corner moves to the top left.
        assert_eq!(frame(90).to_display(50.0, 20.0), (0.0, 0.0));
        // Upside down, the bottom right corner is at the top left.
        assert_eq!(frame(180).to_display(250.0, 20.0), (0.0, 0.0));
        // Turned by 270 degrees, the top right corner is at the top left.
        assert_eq!(frame(270).to_display(250.0, 120.0), (0.0, 0.0));
        // Unknown rotation counts as upright.
        assert_eq!(frame(45).to_display(50.0, 120.0), (0.0, 0.0));
    }
}
