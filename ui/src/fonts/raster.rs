//! Glyph outlines to anti-aliased coverage: `ttf-parser` (through
//! `rustybuzz`) walks a glyph's outline, `zeno` fills it. Both handle
//! TrueType and CFF (OTF) outlines. No hinting: at 24 px and up on a
//! 300 ppi panel it isn't needed.

use alloc::{vec, vec::Vec};

use rustybuzz::ttf_parser::{self, GlyphId, OutlineBuilder};
use zeno::{Command, Mask, Scratch, Vector};

use crate::glyphcache::Bitmap;

/// The slant of a made-up italic, as x per y (about 12°), for a family
/// without an italic face.
const OBLIQUE: f32 = 0.2;

/// How much a made-up bold widens strokes, as a share of the size: FreeType's
/// `FT_GlyphSlot_Embolden` strength, 1/24 em.
pub const EMBOLDEN: f32 = 1.0 / 24.0;

/// A glyph wider or taller than this many sizes is broken (or hostile) and
/// draws nothing, so a bad font on the card can't ask for a huge mask.
const MAX_EXTENT: f32 = 4.0;

/// How to draw a face the family lacks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Synthetic {
    /// Slant the outlines (a made-up italic).
    pub oblique: bool,
    /// Widen the strokes (a made-up bold).
    pub bold: bool,
}

/// Rasterizes glyphs, reusing its outline and coverage buffers and zeno's
/// scratch memory between them. Allocation is slow on the device, so the
/// only one per glyph is the bitmap it returns.
#[derive(Default)]
pub struct Rasterizer {
    path: Vec<Command>,
    coverage: Vec<u8>,
    scratch: Scratch,
}

impl Rasterizer {
    /// Glyph `glyph` of `face` at `size` px, with `synthetic` styling. A
    /// glyph without an outline (space) gives an empty bitmap.
    pub fn rasterize(&mut self, face: &ttf_parser::Face<'_>, glyph: u16, size: u16, synthetic: Synthetic) -> Bitmap {
        let scale = f32::from(size) / f32::from(face.units_per_em());
        let skew = if synthetic.oblique { OBLIQUE } else { 0.0 };
        self.path.clear();
        let mut builder = Builder { path: &mut self.path, scale, skew };
        // ttf-parser computes the box from the outline's points, so it holds
        // every point, whatever the font's own header says.
        let Some(bbox) = face.outline_glyph(GlyphId(glyph), &mut builder) else { return Bitmap::empty() };
        if self.path.is_empty() {
            return Bitmap::empty();
        }
        // The bitmap's box: the glyph's, slanted, in pixels with y down, one
        // pixel bigger on each side for rounding. Telling zeno saves it
        // walking the path for its bounds.
        let (x_min, x_max) = (f32::from(bbox.x_min), f32::from(bbox.x_max));
        let (y_min, y_max) = (f32::from(bbox.y_min), f32::from(bbox.y_max));
        let left = libm::floorf((x_min + skew * y_min) * scale) - 1.0;
        let right = libm::ceilf((x_max + skew * y_max) * scale) + 1.0;
        let top = libm::floorf(-y_max * scale) - 1.0;
        let bottom = libm::ceilf(-y_min * scale) + 1.0;
        let limit = f32::from(size) * MAX_EXTENT;
        if right - left > limit || bottom - top > limit || right <= left || bottom <= top {
            return Bitmap::empty();
        }
        let (width, height) = ((right - left) as u16, (bottom - top) as u16);
        self.coverage.clear();
        self.coverage.resize(usize::from(width) * usize::from(height), 0);
        Mask::with_scratch(&self.path[..], &mut self.scratch)
            .size(u32::from(width), u32::from(height))
            .offset(Vector::new(-left, -top))
            .render_into(&mut self.coverage, None);
        let (left, top) = (left as i16, (-top) as i16);
        if synthetic.bold {
            let (coverage, width) = embolden(&self.coverage, usize::from(width), f32::from(size) * EMBOLDEN);
            return Bitmap { width, height, left, top, coverage };
        }
        Bitmap { width, height, left, top, coverage: self.coverage.as_slice().into() }
    }
}

/// Widens every stroke of `coverage` (rows `w` wide) to the right by
/// `amount` px: each pixel takes the most coverage of the pixels up to
/// `amount` to its left. Returns the wider coverage and its width. The
/// advance grows by the same amount (the engine adds it).
fn embolden(coverage: &[u8], w: usize, amount: f32) -> (alloc::boxed::Box<[u8]>, u16) {
    let whole = amount as usize;
    let part = ((amount - whole as f32) * 256.0) as u32;
    let out_w = w + whole + usize::from(part > 0);
    let mut out = vec![0u8; out_w * (coverage.len() / w.max(1))];
    for (src, dst) in coverage.chunks_exact(w).zip(out.chunks_exact_mut(out_w)) {
        for (x, d) in dst.iter_mut().enumerate() {
            let at = |s: usize| x.checked_sub(s).and_then(|i| src.get(i)).copied().unwrap_or(0);
            let mut v = (0..=whole).map(at).max().unwrap_or(0);
            if part > 0 {
                v = v.max(((u32::from(at(whole + 1)) * part) >> 8) as u8);
            }
            *d = v;
        }
    }
    (out.into_boxed_slice(), out_w as u16)
}

/// Collects a glyph's outline in pixels, y down, slanted by `skew`.
struct Builder<'a> {
    path: &'a mut Vec<Command>,
    scale: f32,
    skew: f32,
}

impl Builder<'_> {
    fn at(&self, x: f32, y: f32) -> Vector {
        Vector::new((x + y * self.skew) * self.scale, -y * self.scale)
    }
}

impl OutlineBuilder for Builder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.path.push(Command::MoveTo(p));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.path.push(Command::LineTo(p));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = (self.at(x1, y1), self.at(x, y));
        self.path.push(Command::QuadTo(c, p));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, p) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.push(Command::CurveTo(c1, c2, p));
    }

    fn close(&mut self) {
        self.path.push(Command::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embolden_widens_to_the_right() {
        let (out, width) = embolden(&[0, 255, 0, 255, 0, 0], 3, 1.5);
        assert_eq!(width, 5);
        assert_eq!(&*out, &[0, 255, 255, 127, 0, 255, 255, 127, 0, 0]);
    }

    #[test]
    fn rasterizes_and_emboldens() {
        let face = ttf_parser::Face::parse(include_bytes!("../../fonts/Literata-Regular.ttf"), 0).unwrap();
        let o = face.glyph_index('o').unwrap().0;
        let mut r = Rasterizer::default();
        let b = r.rasterize(&face, o, 32, Synthetic::default());
        assert!(b.width > 10 && b.height > 10);
        assert_eq!(b.coverage.len(), usize::from(b.width) * usize::from(b.height));
        let bold = r.rasterize(&face, o, 32, Synthetic { bold: true, oblique: false });
        assert_eq!(bold.width, b.width + 2);
    }
}
