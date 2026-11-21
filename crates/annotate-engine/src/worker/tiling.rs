//! Tile grid of a page: pages are rendered in square tiles of [`TILE_SIZE`] pixels.

use super::{JobError, WorkerDocument};
use crate::types::PageSize;

/// Edge length of a tile in pixels. Tiles in the last column and row can be smaller.
pub const TILE_SIZE: u32 = 512;

/// A tile of a page in the tile grid, addressed by column and row at a scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileCoord {
    pub doc: WorkerDocument,
    pub page: u32,
    /// Pixels per point. Rounded to thousandths for rendering and the cache.
    pub scale: f32,
    pub col: u32,
    pub row: u32,
}

impl TileCoord {
    /// Cache key of the tile. Fails for a scale that is not finite, not positive or rounds
    /// to 0 or beyond `u32::MAX` thousandths.
    pub fn key(&self) -> Result<TileKey, JobError> {
        let milli = f64::from(self.scale) * 1000.0;
        if !milli.is_finite() || self.scale <= 0.0 {
            return Err(JobError::InvalidRequest(format!(
                "scale {} not finite and positive",
                self.scale
            )));
        }
        let milli = milli.round();
        if milli < 1.0 || milli > f64::from(u32::MAX) {
            return Err(JobError::InvalidRequest(format!(
                "scale {} out of range",
                self.scale
            )));
        }
        Ok(TileKey {
            doc: self.doc,
            page: self.page,
            scale_milli: milli as u32,
            col: self.col,
            row: self.row,
        })
    }
}

/// Identity of a rendered tile: document, page, scale in thousandths, column and row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub doc: WorkerDocument,
    pub page: u32,
    pub scale_milli: u32,
    pub col: u32,
    pub row: u32,
}

impl TileKey {
    /// The scale the tile is rendered at.
    pub fn scale(&self) -> f32 {
        self.scale_milli as f32 / 1000.0
    }
}

/// Pixel rectangle of a tile in the scaled page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Tile grid of a page at a scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileGrid {
    /// Width of the scaled page in pixels, `round(points * scale)` as the engine renders it.
    pub width: u32,
    /// Height of the scaled page in pixels, `round(points * scale)` as the engine renders it.
    pub height: u32,
    /// Number of tile columns, `ceil(width / TILE_SIZE)`.
    pub columns: u32,
    /// Number of tile rows, `ceil(height / TILE_SIZE)`.
    pub rows: u32,
}

impl TileGrid {
    /// Grid of a page of `size` points at `scale` pixels per point.
    pub fn new(size: PageSize, scale: f32) -> Result<Self, JobError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(JobError::InvalidRequest(format!(
                "scale {scale} not finite and positive"
            )));
        }
        let width = pixels(size.width, scale)?;
        let height = pixels(size.height, scale)?;
        Ok(Self {
            width,
            height,
            columns: width.div_ceil(TILE_SIZE),
            rows: height.div_ceil(TILE_SIZE),
        })
    }

    /// Rectangle of the tile at `col`, `row`, `None` outside the grid.
    pub fn tile_rect(&self, col: u32, row: u32) -> Option<TileRect> {
        if col >= self.columns || row >= self.rows {
            return None;
        }
        let x = col * TILE_SIZE;
        let y = row * TILE_SIZE;
        Some(TileRect {
            x,
            y,
            width: (self.width - x).min(TILE_SIZE),
            height: (self.height - y).min(TILE_SIZE),
        })
    }
}

fn pixels(points: f32, scale: f32) -> Result<u32, JobError> {
    // In f32 like `PdfiumEngine::render_tile`, so the grid covers exactly the rendered page.
    let px = f64::from((points * scale).round());
    if !px.is_finite() || px < 0.0 || px > f64::from(u32::MAX) {
        return Err(JobError::InvalidRequest(format!(
            "page of {points} pt at scale {scale} out of range"
        )));
    }
    Ok(px as u32)
}
