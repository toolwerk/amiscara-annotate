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
