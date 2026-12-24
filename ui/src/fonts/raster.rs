//! Glyph outlines to anti-aliased coverage: `skrifa` reads a glyph's
//! outline (TrueType or CFF), optionally through FreeType's auto-hinter,
//! the outline may be slanted and offset, and `zeno` fills it.
//!
//! Hinting snaps stems and heights to whole pixels, so a stem prints as a
//! solid core with thin gray edges instead of two half grays. The pen still
//! moves by unhinted advances: hinting moves ink, never the layout.

use alloc::vec::Vec;

use skrifa::{
    GlyphId,
    outline::{DrawSettings, HintingInstance, OutlinePen},
    prelude::{LocationRef, Size},
};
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

/// One glyph to draw.
pub struct Job<'a> {
    pub glyph: u16,
    pub size: u16,
    /// Hinted at `size`, or unhinted when `None`.
    pub hint: Option<&'a HintingInstance>,
    /// The hinting snaps vertical stems too (full hinting), so the outline
    /// offset keeps x on whole pixels as well as y.
    pub snap_x: bool,
    pub synthetic: Synthetic,
    /// Stroke weight change in 1/16 px, both axes, kept centered: the
    /// typography panel's weight setting.
    pub weight16: i8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Move,
    Line,
    Quad,
    Curve,
    Close,
}

/// A rasterized glyph, borrowed: `Bitmap`'s fields with the coverage in the
/// rasterizer's buffer (`Rasterizer::render`) or a cached bitmap.
#[derive(Clone, Copy)]
pub struct Coverage<'a> {
    pub width: u16,
    pub height: u16,
    /// Left edge of the bitmap, from the pen, in px.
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
        // FreeType's does; the weight setting stays centered. On a hinted
        // axis the growth is whole pixels and the outline shifts by half of
        // it, so edges the hinter snapped stay on the grid.
        let (mut sx, mut sy, mut tx, mut ty) = (strength, strength, bold / 2.0, bold / 2.0);
        if job.hint.is_some() {
            sy = libm::roundf(sy);
            ty = sy / 2.0;
            if job.snap_x {
                sx = libm::roundf(sx);
                tx = sx / 2.0;
            }
        }
        if sx != 0.0 || sy != 0.0 {
            embolden(&mut self.points, &self.verbs, &mut self.moved, sx, sy);
        }
        if tx != 0.0 || ty != 0.0 {
            for p in &mut self.points {
                p[0] += tx;
                p[1] += ty;
            }
        }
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
        Coverage { width, height, left: left as i16, top: (-top) as i16, coverage: &self.coverage }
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

/// Offsets every contour of the outline along its normals, so strokes grow
/// by `x` px across and `y` px up and down (shrink if negative), keeping
/// their center: FreeType's `FT_Outline_EmboldenXY` without its shift.
/// Control points move like on-curve points, as in FreeType.
fn embolden(points: &mut [[f32; 2]], verbs: &[Verb], moved: &mut Vec<[f32; 2]>, x: f32, y: f32) {
    let (hx, hy) = (x / 2.0, y / 2.0);
    // Outer contours run counter-clockwise (y up) in CFF fonts and clockwise
    // in TrueType ones: the sign of the total area tells which.
    let mut area = 0.0;
    for range in contours(verbs) {
        let c = &points[range];
        for (i, a) in c.iter().enumerate() {
            let b = c[(i + 1) % c.len()];
            area += a[0] * b[1] - b[0] * a[1];
        }
    }
    let ccw = area > 0.0;
    moved.clear();
    moved.extend_from_slice(points);
    for range in contours(verbs) {
        let start = range.start;
        let c = &points[range];
        let n = c.len();
        // The unit direction from point `i` to the next distinct one, and
        // the length of that step.
        let step = |i: usize, back: bool| -> Option<([f32; 2], f32)> {
            for k in 1..n {
                let j = if back { (i + n - k) % n } else { (i + k) % n };
                let (dx, dy) = if back { (c[i][0] - c[j][0], c[i][1] - c[j][1]) } else { (c[j][0] - c[i][0], c[j][1] - c[i][1]) };
                let l = libm::sqrtf(dx * dx + dy * dy);
                if l > 1e-4 {
                    return Some(([dx / l, dy / l], l));
                }
            }
            None
        };
        for i in 0..n {
            let (Some((din, lin)), Some((dout, lout))) = (step(i, true), step(i, false)) else { continue };
            // 1 + the cosine of the turn; near 0 the contour doubles back.
            let d = din[0] * dout[0] + din[1] * dout[1] + 1.0;
            if d <= 1.0 / 16.0 {
                continue;
            }
            // The outward bisector, scaled so each edge moves by half the
            // strength (the miter), but no farther than the shorter edge
            // allows; x and y apart.
            let (mut sx, mut sy) = (din[1] + dout[1], -(din[0] + dout[0]));
            let mut q = dout[0] * din[1] - dout[1] * din[0];
            if !ccw {
                sx = -sx;
                sy = -sy;
                q = -q;
            }
            let l = lin.min(lout);
            let scale = |half: f32| if half * q <= l * d { half / d } else { l / q };
            moved[start + i] = [c[i][0] + sx * scale(hx), c[i][1] + sy * scale(hy)];
        }
    }
    points.copy_from_slice(moved);
}

/// The point ranges of each contour, from the verbs.
fn contours(verbs: &[Verb]) -> impl Iterator<Item = core::ops::Range<usize>> + '_ {
    let mut at = 0;
    let mut start = 0;
    let mut verbs = verbs.iter().peekable();
    core::iter::from_fn(move || {
        loop {
            let verb = *verbs.next()?;
            at += match verb {
                Verb::Move | Verb::Line => 1,
                Verb::Quad => 2,
                Verb::Curve => 3,
                Verb::Close => 0,
            };
            // A contour ends at a close or before the next move.
            let ends = verb == Verb::Close || verbs.peek().is_none_or(|v| **v == Verb::Move);
            if ends {
                let range = start..at;
                start = at;
                if range.len() >= 2 {
                    return Some(range);
                }
            }
        }
    })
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

    const LITERATA: &[u8] = include_bytes!("../../fonts/Literata-Regular.ttf");

    fn job(glyph: u16, hint: Option<&HintingInstance>, synthetic: Synthetic, weight16: i8) -> Job<'_> {
        Job { glyph, size: 32, hint, snap_x: false, synthetic, weight16 }
    }

    /// Ink: the sum of coverage.
    fn ink(b: &Bitmap) -> u32 {
        b.coverage.iter().map(|&c| u32::from(c)).sum()
    }

    #[test]
    fn square_grows_by_the_strength_both_ways() {
        // A 10 px square, clockwise (TrueType) and counter-clockwise (CFF).
        for ccw in [false, true] {
            let mut pts = [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]];
            if ccw {
                pts.reverse();
            }
            let mut points = pts.to_vec();
            let verbs = [Verb::Move, Verb::Line, Verb::Line, Verb::Line, Verb::Close];
            embolden(&mut points, &verbs, &mut Vec::new(), 2.0, 2.0);
            let xs: Vec<f32> = points.iter().map(|p| p[0]).collect();
            let ys: Vec<f32> = points.iter().map(|p| p[1]).collect();
            let span = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min);
            assert!((span(&xs) - 12.0).abs() < 1e-3 && (span(&ys) - 12.0).abs() < 1e-3, "ccw {ccw}: {points:?}");
            assert!((xs.iter().copied().fold(f32::MAX, f32::min) + 1.0).abs() < 1e-3, "stays centered");
        }
    }

    #[test]
    fn contours_split_at_moves_and_closes() {
        let verbs = [Verb::Move, Verb::Line, Verb::Quad, Verb::Close, Verb::Move, Verb::Curve, Verb::Move, Verb::Line];
        let ranges: Vec<_> = contours(&verbs).collect();
        assert_eq!(ranges, [0..4, 4..8, 8..10]);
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

        // Hinted, a small weight keeps the snapped heights: it only widens.
        let options = HintingOptions { engine: Engine::Auto(None), target: Target::from(SmoothMode::Light) };
        let hint = HintingInstance::new(&outlines, Size::new(32.0), LocationRef::default(), options).unwrap();
        let hinted = r.rasterize(&outlines, &job(o, Some(&hint), Synthetic::default(), 0));
        let wider = r.rasterize(&outlines, &job(o, Some(&hint), Synthetic::default(), 4));
        let rows = |b: &Bitmap| (0..b.height).filter(|&y| b.coverage[usize::from(y) * usize::from(b.width)..][..usize::from(b.width)].iter().any(|&c| c > 0)).count();
        assert_eq!((wider.top, rows(&wider)), (hinted.top, rows(&hinted)));
        assert!(ink(&wider) > ink(&hinted));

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
