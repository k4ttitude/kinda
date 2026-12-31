//! The bake-time half of the UI text: Inter's outlines to anti-aliased
//! 4-bit glyphs and the kerning pairs of its GPOS table. `build.rs` includes
//! this file, and `tests/bake_glyphs.rs` includes it too so the host tests
//! cover it (a build script has no tests of its own).
//!
//! Hinting runs here, on the build machine, so it costs nothing on the
//! device. `skrifa`'s auto-hinter snaps heights and baselines to whole
//! pixels (light mode) or stems too (full mode).
//!
//! A step that fails returns an error naming it, and `build.rs` stops the
//! build with that message: a font that silently lost its hinting or its
//! kerning would still build and only look wrong on the panel.

use skrifa::{
    FontRef, GlyphId,
    outline::{DrawSettings, Engine, HintingInstance, HintingOptions, OutlinePen, SmoothMode, Target},
    prelude::{LocationRef, Size},
};
use zeno::{Command, Mask, Vector};

#[path = "../src/fonts/outline.rs"]
mod outline;

use outline::Verb;

/// How the auto-hinter snaps a glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    /// Outlines as designed.
    Off,
    /// Heights and the baseline snap to whole pixels, stems keep their x.
    Light,
    /// Vertical stems snap to whole pixels too.
    Full,
}

/// A rasterized glyph: `levels` holds `width * height` ink levels, 0 for
/// paper to 15 for full ink, row by row.
#[derive(Debug, PartialEq, Eq)]
pub struct Glyph {
    /// The bitmap's left edge from the pen, in px.
    pub left: i32,
    /// Rows from the baseline up to the top row.
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub levels: Vec<u8>,
}

/// The hinter for `font` at `size` px, `None` for `Hint::Off`. An error
/// when the auto-hinter can't be set up for the font.
pub fn hinter(font: &FontRef<'_>, size: f32, hint: Hint) -> Result<Option<HintingInstance>, String> {
    use skrifa::MetadataProvider;
    let mode = match hint {
        Hint::Off => return Ok(None),
        Hint::Light => SmoothMode::Light,
        Hint::Full => SmoothMode::Normal,
    };
    let options = HintingOptions { engine: Engine::Auto(None), target: Target::from(mode) };
    HintingInstance::new(&font.outline_glyphs(), Size::new(size), LocationRef::default(), options)
        .map(Some)
        .map_err(|e| format!("auto-hinter ({hint:?}) at {size} px: {e}"))
}

/// A coverage of `cov` (0 to 255) as one of 16 levels. `gfx::gray_levels`
/// turns a level into the gray that shows that much ink.
pub fn ink_level(cov: u8) -> u8 {
    // At most 15.
    ((u16::from(cov) * 15 + 127) / 255) as u8
}

/// Two levels to a byte, the first in the high nibble; rows padded to whole
/// bytes (an odd width leaves the last low nibble 0).
pub fn pack_nibbles(levels: &[u8], width: usize) -> Vec<u8> {
    if width == 0 {
        return Vec::new();
    }
    levels.chunks(width).flat_map(|row| row.chunks(2).map(|p| p[0] << 4 | p.get(1).copied().unwrap_or(0))).collect()
}

/// Rasterizes `glyph` at `size` px with the pen `x_offset` px right of a
/// whole pixel, hinted by `hint` if given, its strokes `weight` px heavier.
/// They grow up from the baseline, so the feet of the letters stay sharp.
/// A weight that isn't whole pixels leaves a gray row on top, as in the reader.
/// A glyph with an empty outline (space) gives `Ok(None)`. An error when
/// the font has no outline entry for `glyph`, or the outline can't be
/// scaled or hinted.
pub fn rasterize(font: &FontRef<'_>, glyph: u16, size: f32, hint: Option<&HintingInstance>, x_offset: f32, weight: f32) -> Result<Option<Glyph>, String> {
    use skrifa::MetadataProvider;
    let outline = font.outline_glyphs().get(GlyphId::new(u32::from(glyph))).ok_or_else(|| format!("glyph {glyph}: the font has no outline for it"))?;
    let settings = match hint {
        Some(h) => DrawSettings::hinted(h, false),
        None => DrawSettings::unhinted(Size::new(size), LocationRef::default()),
    };
    let mut pen = Pen::default();
    outline.draw(settings, &mut pen).map_err(|e| format!("glyph {glyph} at {size} px: drawing its outline: {e}"))?;
    if pen.points.is_empty() {
        return Ok(None);
    }
    // It refuses to thin a stroke away: then the glyph stays where it is too.
    let grown = weight != 0.0 && outline::embolden(&mut pen.points, &pen.verbs, &mut Vec::new(), weight, weight);
    let lift = if grown { weight / 2.0 } else { 0.0 };
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &mut pen.points {
        p[0] += x_offset;
        p[1] += lift;
        x0 = x0.min(p[0]);
        x1 = x1.max(p[0]);
        y0 = y0.min(-p[1]);
        y1 = y1.max(-p[1]);
    }
    if !(x0.is_finite() && x1.is_finite() && y0.is_finite() && y1.is_finite()) {
        return Err(format!("glyph {glyph} at {size} px: its outline has a point that isn't a finite number"));
    }
    let (left, top) = (x0.floor() as i32 - 1, y0.floor() as i32 - 1);
    let (right, bottom) = (x1.ceil() as i32 + 1, y1.ceil() as i32 + 1);
    let (width, height) = ((right - left) as usize, (bottom - top) as usize);
    let commands = pen.commands();
    let mut coverage = vec![0u8; width * height];
    Mask::new(&commands[..])
        .size(width as u32, height as u32)
        .offset(Vector::new(-left as f32, -top as f32))
        .render_into(&mut coverage, None);
    let levels = coverage.iter().map(|&c| ink_level(c)).collect();
    Ok(Some(trim(&Glyph { left, top: -top, width, height, levels })))
}

/// Cuts blank rows and columns off the edges.
fn trim(g: &Glyph) -> Glyph {
    let used = |x: usize, y: usize| g.levels[y * g.width + x] != 0;
    let rows: Vec<usize> = (0..g.height).filter(|&y| (0..g.width).any(|x| used(x, y))).collect();
    let cols: Vec<usize> = (0..g.width).filter(|&x| (0..g.height).any(|y| used(x, y))).collect();
    let (Some(&y0), Some(&y1), Some(&x0), Some(&x1)) = (rows.first(), rows.last(), cols.first(), cols.last()) else {
        return Glyph { left: g.left, top: g.top, width: 0, height: 0, levels: Vec::new() };
    };
    let levels = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).map(|(x, y)| g.levels[y * g.width + x]).collect();
    Glyph { left: g.left + x0 as i32, top: g.top - y0 as i32, width: x1 - x0 + 1, height: y1 - y0 + 1, levels }
}

/// The key of a kerning pair of printable ASCII, in `0..95 * 95`. The
/// firmware computes the same (`Font::kern16`).
pub fn pair_key(a: char, b: char) -> Option<u16> {
    let idx = |c: char| (' '..='~').contains(&c).then(|| c as u16 - 0x20);
    Some(idx(a)? * 95 + idx(b)?)
}

/// Every pair of printable ASCII the font kerns: (key, adjustment of the
/// first letter's advance in 1/16 px at `size`), sorted by key. Shaped with
/// `rustybuzz`, so it holds what GPOS `kern` says. An adjustment too large
/// for a byte is clamped; none in Inter comes near it. An error when the
/// shaper can't read the font or gives a pair no usable advance.
pub fn kern_pairs(data: &[u8], size: f32) -> Result<Vec<(u16, i8)>, String> {
    let face = rustybuzz::Face::from_slice(data, 0).ok_or("kerning: rustybuzz can't read the font")?;
    let scale = size / face.units_per_em() as f32;
    // Only `kern`: contextual alternates and ligatures ("->") change glyphs
    // the screens never draw, and would move the pen for nothing.
    let features = ["-calt", "-liga", "-clig"]
        .iter()
        .map(|f| f.parse::<rustybuzz::Feature>().map_err(|e| format!("kerning: feature {f:?}: {e}")))
        .collect::<Result<Vec<_>, String>>()?;
    let advance = |text: &str| -> Result<f32, String> {
        let mut buf = rustybuzz::UnicodeBuffer::new();
        buf.push_str(text);
        let out = rustybuzz::shape(&face, &features, buf);
        let first = out.glyph_positions().first().ok_or_else(|| format!("kerning: shaping {text:?} gave no glyph"))?;
        let units = i16::try_from(first.x_advance).map_err(|_| format!("kerning: {text:?} advances {} font units, too many", first.x_advance))?;
        Ok(f32::from(units))
    };
    let mut pairs = Vec::new();
    for a in ' '..='~' {
        let alone = advance(&a.to_string())?;
        for b in ' '..='~' {
            let paired = advance(&format!("{a}{b}"))?;
            let key = pair_key(a, b).ok_or_else(|| format!("kerning: {a:?}{b:?} isn't a pair of printable ASCII"))?;
            let delta16 = ((paired - alone) * scale * 16.0).round();
            if delta16 != 0.0 {
                pairs.push((key, delta16.clamp(-128.0, 127.0) as i8));
            }
        }
    }
    pairs.sort_unstable();
    Ok(pairs)
}

/// An outline pen that keeps points (y up, px) and verbs.
#[derive(Default)]
struct Pen {
    points: Vec<[f32; 2]>,
    verbs: Vec<Verb>,
}

impl Pen {
    /// zeno commands, y down, from the points as they are now.
    fn commands(&self) -> Vec<Command> {
        let mut points = self.points.iter().map(|p| Vector::new(p[0], -p[1]));
        let mut next = || points.next().expect("`push` stores each verb's points");
        self.verbs
            .iter()
            .map(|verb| match verb {
                Verb::Move => Command::MoveTo(next()),
                Verb::Line => Command::LineTo(next()),
                Verb::Quad => Command::QuadTo(next(), next()),
                Verb::Curve => Command::CurveTo(next(), next(), next()),
                Verb::Close => Command::Close,
            })
            .collect()
    }

    fn push(&mut self, verb: Verb, points: &[[f32; 2]]) {
        self.verbs.push(verb);
        self.points.extend_from_slice(points);
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.push(Verb::Move, &[[x, y]]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(Verb::Line, &[[x, y]]);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.push(Verb::Quad, &[[cx0, cy0], [x, y]]);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.push(Verb::Curve, &[[cx0, cy0], [cx1, cy1], [x, y]]);
    }

    fn close(&mut self) {
        self.push(Verb::Close, &[]);
    }
}
