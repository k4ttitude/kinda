//! Glyph outlines to anti-aliased coverage: `skrifa` reads a glyph's
//! outline (TrueType or CFF), optionally through FreeType's auto-hinter,
//! the outline may be slanted and offset, and `zeno` fills it.
//!
//! Hinting snaps heights to whole pixels. Full hinting also moves and
//! slightly stretches each letter so that its upright stems start on one
//! (`Rasterizer::fit_stems`), and leaves its shape alone. The pen still moves
//! by unhinted advances: hinting moves ink, never the layout.

use alloc::vec::Vec;

use skrifa::{
    GlyphId,
    outline::{DrawSettings, HintingInstance, OutlinePen},
    prelude::{LocationRef, Size},
};
use zeno::{Command, Mask, Scratch, Vector};

use super::outline::{Verb, contours, embolden, signed_area};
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

/// The shortest edge that counts as a stem's, as a share of the size: longer
/// than a serif is tall, and short enough for the piece of a "d" or an "a"
/// that its bowl leaves free.
const LEAST_STEM: f32 = 0.12;
/// How far an upright edge may lean, as x per y.
const UPRIGHT: f32 = 0.04;
/// Stems nearer than this share of the size are one stem in pieces.
const LEAST_SPAN: f32 = 0.12;
/// The most a letter is stretched or squeezed to fit its stems: half a pixel
/// between the stems of an "n" at the smallest size.
const MOST_STRETCH: f32 = 0.07;
/// What a pixel of stretch costs against a stem that is a pixel off.
const STRETCH_COST: f32 = 0.05;

/// How to draw a face the family lacks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Synthetic {
    /// Slant the outlines (a made-up italic).
    pub oblique: bool,
    /// Widen the strokes (a made-up bold).
    pub bold: bool,
}

/// One glyph to draw.
pub struct Job<'a> {
    pub glyph: u16,
    pub size: u16,
    /// Hinted at `size`, or unhinted when `None`.
    pub hint: Option<&'a HintingInstance>,
    /// Fit the upright stems to whole pixels (full hinting).
    pub fit_stems: bool,
    pub synthetic: Synthetic,
    /// Stroke weight change in 1/16 px, both axes: the typography panel's
    /// weight setting. Unhinted it stays centered. Hinted it grows up from
    /// the baseline, and less weight leaves the heights alone.
    pub weight16: i8,
}

/// A rasterized glyph, borrowed: `Bitmap`'s fields with the coverage in the
/// rasterizer's buffer (`Rasterizer::render`) or a cached bitmap.
#[derive(Clone, Copy)]
pub struct Coverage<'a> {
    pub width: u16,
    pub height: u16,
    /// Left edge of the bitmap, from the pen, in 1/16 px (`Bitmap::left`).
    pub left: i16,
    /// Rows from the baseline up to the bitmap's top row.
    pub top: i16,
    /// `width * height` coverage values, row by row: 0 is paper, 255 ink.
    pub coverage: &'a [u8],
}

impl Coverage<'_> {
    const EMPTY: Self = Coverage { width: 0, height: 0, left: 0, top: 0, coverage: &[] };

    /// An owned copy, for the glyph cache.
    #[must_use]
    pub fn to_bitmap(self) -> Bitmap {
        Bitmap { width: self.width, height: self.height, left: self.left, top: self.top, coverage: self.coverage.into() }
    }
}

impl<'a> From<&'a Bitmap> for Coverage<'a> {
    fn from(b: &'a Bitmap) -> Self {
        Coverage { width: b.width, height: b.height, left: b.left, top: b.top, coverage: &b.coverage }
    }
}

/// Rasterizes glyphs, reusing its outline and coverage buffers and zeno's
/// scratch memory between them. `render` allocates nothing once the buffers
/// have grown: the device's heap was a first-fit list in PSRAM then, where an
/// allocation and a free per glyph took about 13 ms a page in the
/// profiler's two allocator call sites on a round 1 M6 build (2026-12-11),
/// against none on the build before.
#[derive(Default)]
pub struct Rasterizer {
    /// The outline in px, y up: points, and verbs that take 1 (move, line),
    /// 2 (quad), 3 (curve) or 0 (close) of them.
    points: Vec<[f32; 2]>,
    verbs: Vec<Verb>,
    /// Scratch for `embolden`.
    moved: Vec<[f32; 2]>,
    /// Scratch for `fit_stems`.
    stems: Vec<Stem>,
    path: Vec<Command>,
    coverage: Vec<u8>,
    scratch: Scratch,
}

impl Rasterizer {
    /// `job`'s glyph of `outlines`, owned: `render` copied. The engine's
    /// cache path copies through `Coverage::to_bitmap` itself; the tests
    /// use this.
    pub fn rasterize(&mut self, outlines: &skrifa::outline::OutlineGlyphCollection<'_>, job: &Job<'_>) -> Bitmap {
        self.render(outlines, job).to_bitmap()
    }

    /// `job`'s glyph of `outlines`, in this rasterizer's buffer until the
    /// next call. A glyph without an outline (space) or one that fails to
    /// draw gives an empty one.
    pub fn render(&mut self, outlines: &skrifa::outline::OutlineGlyphCollection<'_>, job: &Job<'_>) -> Coverage<'_> {
        let Some(outline) = outlines.get(GlyphId::new(u32::from(job.glyph))) else { return Coverage::EMPTY };
        self.points.clear();
        self.verbs.clear();
        let size = f32::from(job.size);
        let settings = match job.hint {
            Some(hint) => DrawSettings::hinted(hint, false),
            None => DrawSettings::unhinted(Size::new(size), LocationRef::default()),
        };
        if outline.draw(settings, &mut Pen { points: &mut self.points, verbs: &mut self.verbs }).is_err() || self.points.is_empty() {
            return Coverage::EMPTY;
        }
        // Slant after hinting, so horizontal stems stay snapped.
        if job.synthetic.oblique {
            for p in &mut self.points {
                p[0] += p[1] * OBLIQUE;
            }
        }
        let bold = if job.synthetic.bold { size * EMBOLDEN } else { 0.0 };
        let strength = bold + f32::from(job.weight16) / 16.0;
        // A made-up bold keeps the left side bearing and the baseline, as
        // FreeType's does; the weight setting stays centered. Hinted, both
        // grow up from the baseline, so the feet of the letters stay sharp,
        // and never shrink that way: crossbars are hinted to 1 px at small
        // sizes, and thinning those turns an "e" into a "c".
        let (sx, mut sy, mut tx, mut ty) = (strength, strength, bold / 2.0, bold / 2.0);
        if job.hint.is_some() {
            sy = sy.max(0.0);
            ty = sy / 2.0;
        }
        if sx != 0.0 || sy != 0.0 {
            let done = embolden(&mut self.points, &self.verbs, &mut self.moved, sx, sy);
            if !done {
                (tx, ty) = (0.0, 0.0);
            }
        }
        if tx != 0.0 || ty != 0.0 {
            for p in &mut self.points {
                p[0] += tx;
                p[1] += ty;
            }
        }
        let fit = if job.fit_stems { self.fit_stems(size) } else { Fit::NONE };
        // The bitmap's box in px, y down, one pixel bigger on each side for
        // rounding. Control points bound a curve, so their box holds it.
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &[x, y] in &self.points {
            // A broken font: `min` and `max` would skip NaN and pass it on.
            if !(x.is_finite() && y.is_finite()) {
                return Coverage::EMPTY;
            }
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(-y);
            y1 = y1.max(-y);
        }
        // Fitting moves the letter's middle, and the pen makes up for it, or
        // the gaps between letters would come out uneven.
        let shift = (x0 + x1) / 2.0 * (1.0 - fit.scale) - fit.shift;
        if fit != Fit::NONE {
            for p in &mut self.points {
                p[0] = fit.apply(p[0]);
            }
            (x0, x1) = (fit.apply(x0), fit.apply(x1));
        }
        let (left, right) = (libm::floorf(x0) - 1.0, libm::ceilf(x1) + 1.0);
        let (top, bottom) = (libm::floorf(y0) - 1.0, libm::ceilf(y1) + 1.0);
        let limit = size * MAX_EXTENT;
        let fits = right - left <= limit && bottom - top <= limit && right > left && bottom > top;
        if !fits {
            return Coverage::EMPTY;
        }
        self.build_path();
        let (width, height) = ((right - left) as u16, (bottom - top) as u16);
        self.coverage.clear();
        self.coverage.resize(usize::from(width) * usize::from(height), 0);
        Mask::with_scratch(&self.path[..], &mut self.scratch)
            .size(u32::from(width), u32::from(height))
            .offset(Vector::new(-left, -top))
            .render_into(&mut self.coverage, None);
        // A sane glyph is within a few sizes of the pen and fits. `limit`
        // doesn't bound the position, so a broken font's may not: the cast
        // then stops at the end of `i16`, 2047 px away and off the screen.
        let left16 = libm::roundf((left + shift) * 16.0) as i16;
        Coverage { width, height, left: left16, top: (-top) as i16, coverage: &self.coverage }
    }

    /// The stretch and move that put the left edges of the outline's upright
    /// stems on whole pixels, or as near as one stretch can.
    ///
    /// The whole letter moves as one, so curves and joins keep their shape.
    /// FreeType's full hinting moves each stem on its own and bends the arcs
    /// between them: the arch of an "n" got a dark lump where it meets the
    /// stem, and round letters lost ink that straight ones gained.
    fn fit_stems(&mut self, size: f32) -> Fit {
        let least = size * LEAST_STEM;
        let ccw = signed_area(&self.points, &self.verbs) > 0.0;
        self.stems.clear();
        for range in contours(&self.verbs) {
            let c = &self.points[range];
            for (a, b) in c.iter().zip(c.iter().cycle().skip(1)) {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                // Ink is on the left of the way the contour runs if outer
                // ones run counter-clockwise: a stem's left edge goes down.
                let down = if ccw { -dy } else { dy };
                if down >= least && libm::fabsf(dx) <= down * UPRIGHT {
                    self.stems.push(Stem { x: (a[0] + b[0]) / 2.0, height: down });
                }
            }
        }
        let (mut first, mut last, mut heights) = (f32::MAX, f32::MIN, 0.0);
        for s in &self.stems {
            first = first.min(s.x);
            last = last.max(s.x);
            heights += s.height;
        }
        let span = last - first;
        // No stem, or a broken outline.
        if !(heights > 0.0 && span.is_finite()) {
            return Fit::NONE;
        }
        let nearest = libm::roundf(span);
        let mut best = (f32::MAX, 1.0);
        for to in [nearest, nearest - 1.0, nearest + 1.0] {
            // One stem, or its edge in two pieces: nothing to stretch.
            let scale = if span < size * LEAST_SPAN { 1.0 } else { to / span };
            if libm::fabsf(scale - 1.0) > MOST_STRETCH {
                continue;
            }
            // How far the stems are off, squared, by their share of the
            // height, and a little for the stretch itself.
            let off: f32 = self.stems.iter().map(|s| {
                let x = (s.x - first) * scale;
                let d = x - libm::roundf(x);
                d * d * s.height
            }).sum();
            let stretch = span * (scale - 1.0);
            let cost = off / heights + stretch * stretch * STRETCH_COST;
            if cost < best.0 {
                best = (cost, scale);
            }
        }
        let scale = best.1;
        let at = first * scale;
        Fit { scale, shift: libm::roundf(at) - at }
    }

    /// The outline as zeno commands, y down.
    fn build_path(&mut self) {
        self.path.clear();
        let v = |p: [f32; 2]| Vector::new(p[0], -p[1]);
        let mut at = 0;
        for &verb in &self.verbs {
            let p = &self.points[at..];
            let (command, used) = match verb {
                Verb::Move => (Command::MoveTo(v(p[0])), 1),
                Verb::Line => (Command::LineTo(v(p[0])), 1),
                Verb::Quad => (Command::QuadTo(v(p[0]), v(p[1])), 2),
                Verb::Curve => (Command::CurveTo(v(p[0]), v(p[1]), v(p[2])), 3),
                Verb::Close => (Command::Close, 0),
            };
            self.path.push(command);
            at += used;
        }
    }
}

/// Where `Rasterizer::fit_stems` puts an outline: `x` goes to
/// `x * scale + shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    scale: f32,
    shift: f32,
}

impl Fit {
    const NONE: Self = Fit { scale: 1.0, shift: 0.0 };

    fn apply(self, x: f32) -> f32 {
        x * self.scale + self.shift
    }
}

/// The left edge of an upright stem, or a piece of it, in px.
#[derive(Clone, Copy)]
struct Stem {
    x: f32,
    height: f32,
}

/// Collects a glyph's outline from `skrifa`, in px, y up.
struct Pen<'a> {
    points: &'a mut Vec<[f32; 2]>,
    verbs: &'a mut Vec<Verb>,
}

impl OutlinePen for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.points.push([x, y]);
        self.verbs.push(Verb::Move);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.points.push([x, y]);
        self.verbs.push(Verb::Line);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.points.extend_from_slice(&[[cx0, cy0], [x, y]]);
        self.verbs.push(Verb::Quad);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.points.extend_from_slice(&[[cx0, cy0], [cx1, cy1], [x, y]]);
        self.verbs.push(Verb::Curve);
    }

    fn close(&mut self) {
        self.verbs.push(Verb::Close);
    }
}

#[cfg(test)]
mod tests {
    use skrifa::{
        FontRef, MetadataProvider,
        outline::{Engine, HintingOptions, SmoothMode, Target},
    };

    use super::*;
    use crate::fonts::{Font, FontData};

    const LITERATA: &[u8] = include_bytes!("../../fonts/Literata-Regular.ttf");

    fn job(glyph: u16, hint: Option<&HintingInstance>, synthetic: Synthetic, weight16: i8) -> Job<'_> {
        Job { glyph, size: 32, hint, fit_stems: false, synthetic, weight16 }
    }

    /// Ink: the sum of coverage.
    fn ink(b: &Bitmap) -> u32 {
        b.coverage.iter().map(|&c| u32::from(c)).sum()
    }

    /// One glyph of `font`, fully hinted.
    fn full(r: &mut Rasterizer, font: &Font, hint: &HintingInstance, c: char, size: u16, weight16: i8) -> Bitmap {
        let glyph = font.face().glyph_index(c).unwrap().0;
        r.rasterize(font.outlines(), &Job { glyph, size, hint: Some(hint), fit_stems: true, synthetic: Synthetic::default(), weight16 })
    }

    #[test]
    fn full_hinting_starts_every_stem_on_a_pixel() {
        // The two strokes of an "n" used to get different gray edges.
        let semibold = include_bytes!("../../fonts/Literata-SemiBold.ttf");
        let fonts = [LITERATA, semibold].map(|bytes| Font::new(FontData::Static(bytes)).unwrap());
        let mut r = Rasterizer::default();
        for (font, size) in fonts.iter().flat_map(|f| (24..=64).map(move |size| (f, size))) {
            let hint = font.hinter(size).unwrap();
            for weight16 in [0, 8] {
                let mut inks = Vec::new();
                for c in "hnil".chars() {
                    let b = full(&mut r, font, &hint, c, size, weight16);
                    // A row through the stems alone, a fifth of an em up.
                    let y = usize::from(b.top.cast_unsigned() - size / 5);
                    let row = &b.coverage[y * usize::from(b.width)..][..usize::from(b.width)];
                    for stem in row.split(|&c| c < 13).filter(|s| !s.is_empty()) {
                        assert!(stem[0] > 242, "{c} at {size} px, weight {weight16}: {row:?}");
                        inks.push(stem.iter().map(|&c| f32::from(c)).sum::<f32>() / 255.0);
                    }
                }
                assert_eq!(inks.len(), 6, "h 2, n 2, i 1, l 1");
                let (least, most) = inks.iter().fold((f32::MAX, 0.0f32), |(a, b), &i| (a.min(i), b.max(i)));
                assert!(most - least < size as f32 / 64.0 * 0.6 + 0.1, "{size} px, weight {weight16}: {inks:?}");
            }
        }
    }

    #[test]
    fn full_hinting_keeps_every_letter_at_its_own_weight() {
        // Diagonal and round letters came out up to 15% heavier than upright
        // ones when each stem was snapped on its own.
        let font = Font::new(FontData::Static(LITERATA)).unwrap();
        let mut r = Rasterizer::default();
        for size in [24, 28, 34, 42, 64] {
            let hint = font.hinter(size).unwrap();
            for weight16 in [0, 8, 16] {
                for c in "hnmiluwyvsraeocdxbgkpt".chars() {
                    let glyph = font.face().glyph_index(c).unwrap().0;
                    let plain = r.rasterize(font.outlines(), &Job { size, ..job(glyph, None, Synthetic::default(), weight16) });
                    let share = ink(&full(&mut r, &font, &hint, c, size, weight16)) as f32 / ink(&plain) as f32;
                    assert!((0.9..1.1).contains(&share), "{c} at {size} px, weight {weight16}: {share}");
                }
            }
        }
    }

    /// The ink's left and right edge from the pen, in px, from the coverage.
    fn ink_span(b: &Bitmap) -> (f32, f32) {
        let w = usize::from(b.width);
        let column = |x: usize| b.coverage.iter().skip(x).step_by(w).copied().max().unwrap_or(0);
        let first = (0..w).position(|x| column(x) > 0).unwrap();
        let last = (0..w).rposition(|x| column(x) > 0).unwrap();
        let left = f32::from(b.left) / 16.0;
        let share = |x| f32::from(column(x)) / 255.0;
        (left + first as f32 + 1.0 - share(first), left + last as f32 + share(last))
    }

    #[test]
    fn full_hinting_leaves_each_letter_where_it_was() {
        let font = Font::new(FontData::Static(LITERATA)).unwrap();
        let mut r = Rasterizer::default();
        let mut moved = 0;
        for size in [24, 31, 34, 42] {
            let hint = font.hinter(size).unwrap();
            for c in "HIhnmil".chars() {
                let glyph = font.face().glyph_index(c).unwrap().0;
                let mut span = |hint: Option<&HintingInstance>| ink_span(&r.rasterize(font.outlines(), &Job { glyph, size, hint, fit_stems: hint.is_some(), synthetic: Synthetic::default(), weight16: 0 }));
                let (plain, hinted) = (span(None), span(Some(&hint)));
                let middle = |(a, b): (f32, f32)| (a + b) / 2.0;
                assert!((middle(plain) - middle(hinted)).abs() < 0.2, "{c} at {size} px: {plain:?}, hinted {hinted:?}");
                // Its own grid is off the pen's whole pixels.
                moved += usize::from(hinted.0.fract().abs() > 0.1);
            }
        }
        assert!(moved > 0, "no letter moved: the test proves nothing");
    }

    #[test]
    fn thinning_keeps_the_crossbar_of_an_e() {
        // An "e" keeps its crossbar at the lightest weight: three strokes
        // down its middle.
        let font = Font::new(FontData::Static(LITERATA)).unwrap();
        let glyph = font.face().glyph_index('e').unwrap().0;
        let mut r = Rasterizer::default();
        for (size, fit_stems) in (24..=64).flat_map(|size| [(size, false), (size, true)]) {
            let hint = font.hinter(size).unwrap();
            let b = r.rasterize(font.outlines(), &Job { glyph, size, hint: Some(&hint), fit_stems, synthetic: Synthetic::default(), weight16: -16 });
            let w = usize::from(b.width);
            let column: Vec<u8> = b.coverage.iter().skip(w / 2).step_by(w).copied().collect();
            assert_eq!(column.split(|&c| c < 128).filter(|s| !s.is_empty()).count(), 3, "{size} px, fitted {fit_stems}: {column:?}");
        }
    }

    #[test]
    fn rasterizes_hints_and_emboldens() {
        let font = FontRef::new(LITERATA).unwrap();
        let outlines = font.outline_glyphs();
        let o = font.charmap().map('o').unwrap().to_u32() as u16;
        let mut r = Rasterizer::default();
        let plain = r.rasterize(&outlines, &job(o, None, Synthetic::default(), 0));
        assert!(plain.width > 10 && plain.height > 10);
        assert_eq!(plain.coverage.len(), usize::from(plain.width) * usize::from(plain.height));

        for mode in [SmoothMode::Light, SmoothMode::Normal] {
            let options = HintingOptions { engine: Engine::Auto(None), target: Target::from(mode) };
            let hint = HintingInstance::new(&outlines, Size::new(32.0), LocationRef::default(), options).unwrap();
            let hinted = r.rasterize(&outlines, &job(o, Some(&hint), Synthetic::default(), 0));
            assert!(hinted.width > 10 && hinted.width.abs_diff(plain.width) <= 2);
        }

        // Hinted, more weight grows up from the baseline: the feet stay
        // where the hinter put them. Less weight leaves the heights alone.
        let options = HintingOptions { engine: Engine::Auto(None), target: Target::from(SmoothMode::Light) };
        let hint = HintingInstance::new(&outlines, Size::new(32.0), LocationRef::default(), options).unwrap();
        let mut at = |weight16| {
            let b = r.rasterize(&outlines, &job(o, Some(&hint), Synthetic::default(), weight16));
            let inked = |y: &u16| b.coverage[usize::from(*y) * usize::from(b.width)..][..usize::from(b.width)].iter().any(|&c| c > 3);
            let rows: Vec<i16> = (0..b.height).filter(inked).map(|y| b.top - y.cast_signed()).collect();
            (rows[0], *rows.last().unwrap(), ink(&b))
        };
        let (hinted, heavier, lighter) = (at(0), at(4), at(-4));
        assert_eq!((heavier.0, heavier.1), (hinted.0 + 1, hinted.1));
        assert_eq!((lighter.0, lighter.1), (hinted.0, hinted.1));
        assert!(lighter.2 < hinted.2 && hinted.2 < heavier.2);

        let bold = r.rasterize(&outlines, &job(o, None, Synthetic { bold: true, oblique: false }, 0));
        assert!(ink(&bold) > ink(&plain) * 11 / 10, "made-up bold adds ink");
        assert!(bold.height > plain.height || bold.top > plain.top, "and grows up too");
        let light = r.rasterize(&outlines, &job(o, None, Synthetic::default(), -8));
        let heavy = r.rasterize(&outlines, &job(o, None, Synthetic::default(), 8));
        assert!(ink(&light) < ink(&plain) && ink(&plain) < ink(&heavy));
    }

    #[test]
    fn a_space_is_empty() {
        let font = FontRef::new(LITERATA).unwrap();
        let space = font.charmap().map(' ').unwrap().to_u32() as u16;
        let b = Rasterizer::default().rasterize(&font.outline_glyphs(), &job(space, None, Synthetic::default(), 0));
        assert_eq!(b.width, 0);
    }
}
