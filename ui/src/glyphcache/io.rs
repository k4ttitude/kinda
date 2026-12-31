//! The glyph cache's interface. Claude's file: the renderer and the
//! rasterizer use these types. Ask if something here is in your way.

use alloc::boxed::Box;

/// Which loaded font a glyph comes from. The text engine numbers the fonts
/// it holds; a new engine (another family) starts a new cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontId(pub u16);

/// What a cached glyph is looked up by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GlyphKey {
    pub font: FontId,
    /// The glyph id in the font (after shaping), not a character.
    pub glyph: u16,
    /// The pixel size it was rasterized at.
    pub size: u16,
}

/// A rasterized glyph: anti-aliased coverage plus where it sits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u16,
    pub height: u16,
    /// Left edge of the bitmap, from the pen, in 1/16 px: full hinting moves
    /// ink by parts of a pixel, and the pen makes up for it.
    pub left: i16,
    /// Rows from the baseline up to the bitmap's top row.
    pub top: i16,
    /// `width * height` coverage values, row by row: 0 is paper, 255 ink.
    pub coverage: Box<[u8]>,
}

/// What every cached glyph costs besides its coverage: the key, the bitmap's
/// fields and some bookkeeping. A guess, but it keeps a cache full of
/// spaces (no pixels) from growing without bound.
pub const ENTRY_OVERHEAD: usize = 32;

impl Bitmap {
    /// A glyph with no pixels, such as a space.
    pub fn empty() -> Self {
        Self { width: 0, height: 0, left: 0, top: 0, coverage: Box::new([]) }
    }

    /// The bytes this glyph counts against the cache's budget.
    pub fn cost(&self) -> usize {
        self.coverage.len() + ENTRY_OVERHEAD
    }
}
