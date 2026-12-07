//! The text engine: turns a run of text into positioned glyphs and draws
//! them. Layout and pagination only see this trait, so M3 can replace the
//! baked fonts with runtime TTF shaping (`rustybuzz`) and a rasterizer
//! behind the same calls.
//!
//! Layout shapes whole runs to break lines, and drawing shapes each line's
//! part of a run again. So an engine must give the same advances for a
//! substring that starts and ends at a space as it gave inside the run.
//! Shaping with kerning and marks keeps that: nothing joins across a space.

use alloc::vec::Vec;

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::doc::Face;
use crate::gfx::text::{Font, READER_FONTS};

/// What to shape a run with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub face: Face,
    /// The body size in px; the engine picks its nearest size.
    pub size: u32,
    /// Steps above the body size, for headings (0: body).
    pub step: u8,
}

/// One shaped glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    /// The engine's glyph id.
    pub id: u16,
    /// Pen advance in 1/16 px.
    pub advance16: i32,
    /// Byte offset in the document's text of the character it comes from.
    pub cluster: u32,
    /// Where to draw it relative to the pen, 1/16 px (mark placement in
    /// shaped text; 0 for baked fonts).
    pub x_offset16: i16,
    pub y_offset16: i16,
}

/// Vertical metrics of a style, in px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub ascent: i32,
    pub descent: i32,
    /// The size the engine draws at, which may differ from the asked size.
    pub size: u32,
}

pub trait TextEngine {
    fn metrics(&self, style: Style) -> Metrics;

    /// Appends the glyphs of `text`, which starts at byte `base` of the
    /// document, to `out`. Characters with no glyph (soft hyphens, line
    /// breaks) still get one, with advance 0 and id `u16::MAX`, so every
    /// character has a cluster.
    fn shape(&self, style: Style, text: &str, base: u32, out: &mut Vec<Glyph>);

    /// The glyph for a hyphen added at a line break.
    fn hyphen(&self, style: Style) -> Glyph;

    /// Draws `glyph` with the pen at `x16` (1/16 px) on baseline `y`.
    fn draw<D: DrawTarget<Color = Gray4>>(&self, style: Style, glyph: &Glyph, x16: i32, y: i32, target: &mut D) -> Result<(), D::Error>;
}

/// Literata baked at fixed sizes (`build.rs`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Baked;

/// Id of a glyph that draws nothing.
pub const NONE: u16 = u16::MAX;

impl Baked {
    fn font(style: Style) -> &'static Font {
        // The baked size nearest to the asked one, then `step` sizes up.
        let nearest = READER_FONTS
            .iter()
            .enumerate()
            .min_by_key(|(_, (px, _))| px.abs_diff(style.size))
            .map_or(0, |(i, _)| i);
        let i = (nearest + usize::from(style.step)).min(READER_FONTS.len() - 1);
        READER_FONTS[i].1[style.face.index()]
    }
}

impl TextEngine for Baked {
    fn metrics(&self, style: Style) -> Metrics {
        let font = Self::font(style);
        Metrics { ascent: font.ascent(), descent: font.descent(), size: font.size }
    }

    fn shape(&self, style: Style, text: &str, base: u32, out: &mut Vec<Glyph>) {
        let font = Self::font(style);
        let fallback = font.index('?').unwrap_or(NONE);
        out.reserve(text.len());
        for (i, c) in text.char_indices() {
            let cluster = base + i as u32;
            let id = match c {
                '\u{AD}' | '\n' | '\u{200B}' | '\u{FEFF}' => NONE,
                '\u{A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' => font.index(' ').unwrap_or(NONE),
                _ => font.index(c).unwrap_or(fallback),
            };
            let advance16 = if id == NONE { 0 } else { i32::from(font.glyphs[usize::from(id)].advance) };
            out.push(Glyph { id, advance16, cluster, x_offset16: 0, y_offset16: 0 });
        }
    }

    fn hyphen(&self, style: Style) -> Glyph {
        let font = Self::font(style);
        let id = font.index('-').unwrap_or(NONE);
        let advance16 = if id == NONE { 0 } else { i32::from(font.glyphs[usize::from(id)].advance) };
        Glyph { id, advance16, cluster: 0, x_offset16: 0, y_offset16: 0 }
    }

    fn draw<D: DrawTarget<Color = Gray4>>(&self, style: Style, glyph: &Glyph, x16: i32, y: i32, target: &mut D) -> Result<(), D::Error> {
        if glyph.id == NONE {
            return Ok(());
        }
        let (x, y) = (x16 + i32::from(glyph.x_offset16), y - (i32::from(glyph.y_offset16) + 8).div_euclid(16));
        Self::font(style).draw_glyph(target, glyph.id, x, y, crate::gfx::INK)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_nearest_size_and_steps_up() {
        let body = Style { face: Face::Regular, size: 31, step: 0 };
        assert_eq!(Baked.metrics(body).size, 32);
        assert_eq!(Baked.metrics(Style { step: 1, ..body }).size, 36);
        assert_eq!(Baked.metrics(Style { step: 9, ..body }).size, 48);
        assert_eq!(Baked.metrics(Style { size: 10, ..body }).size, 24);
    }

    #[test]
    fn every_character_gets_a_cluster() {
        let mut out = Vec::new();
        let style = Style { face: Face::Italic, size: 32, step: 0 };
        Baked.shape(style, "a\u{AD}ệ ", 10, &mut out);
        let clusters: Vec<u32> = out.iter().map(|g| g.cluster).collect();
        assert_eq!(clusters, [10, 11, 13, 16]);
        assert_eq!(out[1].id, NONE);
        assert_eq!(out[1].advance16, 0);
        assert!(out.iter().filter(|g| g.id != NONE).all(|g| g.advance16 > 0));
    }
}
