//! Baked UI text: `build.rs` turns Inter into anti-aliased glyphs (16 levels,
//! hinted by the auto-hinter), one `Font` per size and face. Each glyph is
//! baked at a few sub-pixel pen positions (`Font::phases`), so spacing stays
//! even without a whole-pixel advance. Advances are kept in 1/16 px, and the
//! font's kerning pairs apply to printable ASCII.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

pub(crate) use super::assets::{COMPOSE, MARK_CLASS};

pub use super::assets::{
    BOLD_22, BOLD_26, BOLD_30, BOLD_38, REGULAR_20, REGULAR_22, REGULAR_26, REGULAR_30,
};

/// One baked glyph at one sub-pixel pen position. The bitmap holds 4-bit ink
/// levels, two to a byte (first in the high nibble), rows padded to whole bytes.
#[derive(Debug)]
pub struct Glyph {
    /// Pen advance in 1/16 px.
    pub advance: u16,
    /// Bitmap's left edge from the pen.
    pub left: i8,
    /// Rows from the baseline up to the bitmap's top.
    pub top: i8,
    pub width: u8,
    pub height: u8,
    /// Byte offset of the 4-bit bitmap in `Font::bits`.
    pub offset: u32,
}

/// One size and face of a baked font.
pub struct Font {
    /// Pixel size (CSS `font-size`).
    pub size: u32,
    /// Ascent in 1/16 px.
    pub ascent16: i32,
    /// Ascent plus descent in 1/16 px.
    pub content16: i32,
    /// Glyph index for each printable ASCII character, `u16::MAX` if missing.
    pub ascii: [u16; 95],
    /// (code point, glyph index) for everything else, sorted.
    pub extra: &'static [(u32, u16)],
    /// Kerning: (`pair_key`, change to the first letter's advance in 1/16 px),
    /// sorted by key.
    pub kerns: &'static [(u16, i8)],
    /// Bitmaps baked per printable ASCII glyph, at pen positions 1/`phases`
    /// px apart. The others have one.
    pub phases: u8,
    /// `phases` entries for each of the first `ASCII` glyph indices, one per
    /// pen position, then one entry for each other glyph.
    pub glyphs: &'static [Glyph],
    pub bits: &'static [u8],
}

/// Where text sits horizontally in its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A text color and the fill the text is drawn on. Glyph edges blend
/// between the two, so text on a gray card needs the card's gray: edges
/// blended toward white there show as a light halo.
///
/// A plain `Gray4` converts to text on the page: dark colors on `PAPER`,
/// light ones on `INK` (paper text on a black cell).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paint {
    pub ink: Gray4,
    pub paper: Gray4,
}

impl Paint {
    /// Text in `ink` over a fill of `paper`.
    pub const fn on(ink: Gray4, paper: Gray4) -> Self {
        Self { ink, paper }
    }
}

impl From<Gray4> for Paint {
    fn from(ink: Gray4) -> Self {
        let paper = if ink.luma() < 8 { super::PAPER } else { super::INK };
        Self { ink, paper }
    }
}

const ELLIPSIS: &str = "…";

/// How many printable ASCII characters there are: the first glyphs of a font.
const ASCII: usize = 95;

/// Pen positions are kept in 1/16 px.
const SUBPIXEL: i32 = 16;

impl Font {
    /// Where the entries of glyph `index` are in `glyphs`.
    #[inline]
    fn entries(&self, index: u16) -> core::ops::Range<usize> {
        let (index, phases) = (usize::from(index), usize::from(self.phases));
        // No overflow: at most 95 × 255 + 65,535.
        if index < ASCII {
            index * phases..(index + 1) * phases
        } else {
            let at = ASCII * phases + index - ASCII;
            at..at + 1
        }
    }

    /// The glyph index of `c`, if the font has it: one whose entries all lie
    /// in `glyphs`, which is what `place` slices.
    #[inline]
    pub fn index(&self, c: char) -> Option<u16> {
        let cp = c as u32;
        let index = if (0x20..0x7F).contains(&cp) {
            self.ascii[(cp - 0x20) as usize]
        } else {
            self.extra.binary_search_by_key(&cp, |&(c, _)| c).map_or(u16::MAX, |i| self.extra[i].1)
        };
        (self.phases > 0 && self.entries(index).end <= self.glyphs.len()).then_some(index)
    }

    /// The glyph of `c` at the whole-pixel pen position (all positions share
    /// its advance).
    fn glyph(&self, c: char) -> Option<&Glyph> {
        self.index(c).map(|i| &self.glyphs[self.entries(i).start])
    }

    /// The kerning between `a` and `b` in 1/16 px, to add to `a`'s advance.
    /// Only pairs of printable ASCII are kerned.
    pub fn kern16(&self, a: char, b: char) -> i32 {
        let key = |c: char| (0x20..0x7F).contains(&(c as u32)).then(|| c as u16 - 0x20);
        let (Some(a), Some(b)) = (key(a), key(b)) else { return 0 };
        let want = a * 95 + b;
        self.kerns.binary_search_by_key(&want, |&(k, _)| k).map_or(0, |i| i32::from(self.kerns[i].1))
    }

    /// The whole pixel and the glyph entry for a pen at `pen16` (1/16 px):
    /// the pen rounds to the nearest of the `phases` positions. A glyph baked
    /// once (outside printable ASCII) rounds its pen to the nearest whole pixel.
    fn place(&self, pen16: i32, index: u16) -> (i32, &Glyph) {
        let entries = &self.glyphs[self.entries(index)];
        // Fits: at most 255.
        let baked = entries.len() as i32;
        let step = (pen16 * baked + SUBPIXEL / 2).div_euclid(SUBPIXEL);
        let (x, phase) = (step.div_euclid(baked), step.rem_euclid(baked));
        // `rem_euclid` of a positive divisor is never negative.
        (x, &entries[phase as usize])
    }

    /// Ascent in whole pixels, rounded.
    pub const fn ascent(&self) -> i32 {
        (self.ascent16 + 8) / 16
    }

    /// Descent below the baseline in whole pixels, rounded, as a positive number.
    pub const fn descent(&self) -> i32 {
        (self.content16 - self.ascent16 + 8) / 16
    }

    /// The glyph for `c`, or `?` when the font lacks it.
    fn glyph_or_fallback(&self, c: char) -> &Glyph {
        self.glyph(c).or_else(|| self.glyph('?')).expect("every font has '?'")
    }

    /// The advance of `c` after `prev`, with their kerning.
    fn step16(&self, prev: Option<char>, c: char) -> i32 {
        i32::from(self.glyph_or_fallback(c).advance) + prev.map_or(0, |p| self.kern16(p, c))
    }

    /// The pen's distance from the start of `s` to the start of the next
    /// character, kerned.
    fn advance16(&self, s: &str) -> i32 {
        let mut prev = None;
        let mut sum = 0;
        for c in s.chars() {
            // Kerning changes the previous letter's advance, so it adds here.
            sum += self.step16(prev, c);
            prev = Some(c);
        }
        sum
    }

    /// Width of `s` in 1/16 px.
    pub fn width16(&self, s: &str) -> i32 {
        self.advance16(s)
    }

    /// Width of `s` in pixels.
    pub fn width(&self, s: &str) -> i32 {
        (self.advance16(s) + 8) / 16
    }

    /// The design's UI line height, 1.25 × size (`--lh-ui`).
    pub const fn line_height(&self) -> i32 {
        (self.size as i32 * 5 + 2) / 4
    }

    /// The baseline's offset from the top of a line box `line_height` tall,
    /// with the glyphs centered as CSS does.
    pub const fn baseline_in(&self, line_height: i32) -> i32 {
        (line_height * 16 - self.content16 + 2 * self.ascent16 + 16) / 32
    }

    /// The baseline in a box of the default line height.
    pub const fn baseline(&self) -> i32 {
        self.baseline_in(self.line_height())
    }

    /// Draws `s` with the pen starting at `origin` on the baseline. Glyph
    /// edges blend from `paint`'s ink to its paper: a plain `Gray4` is text
    /// on the page (see `Paint`), `Paint::on` names another fill.
    pub fn draw<D>(&self, target: &mut D, s: &str, origin: Point, paint: impl Into<Paint>) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        self.draw_paint(target, s, origin, paint.into())
    }

    /// `draw`, compiled once per target and not once per color type.
    fn draw_paint<D>(&self, target: &mut D, s: &str, origin: Point, paint: Paint) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        let mut pen16 = origin.x * SUBPIXEL;
        let mut prev = None;
        let luma = super::gray_levels(paint.ink, paint.paper);
        let glyphs = s.chars().map(move |c| {
            pen16 += prev.map_or(0, |p| self.kern16(p, c));
            let index = self.index(c).or_else(|| self.index('?')).expect("every font has '?'");
            let (x, g) = self.place(pen16, index);
            pen16 += i32::from(g.advance);
            prev = Some(c);
            (g, Point::new(x + i32::from(g.left), origin.y - i32::from(g.top)))
        });
        target.draw_iter(glyphs.flat_map(|(g, at)| {
            let (w, h) = (usize::from(g.width), usize::from(g.height));
            let start = g.offset as usize;
            super::gray_pixels(&self.bits[start..start + w.div_ceil(2) * h], w, h, at, luma)
        }))
    }

    /// Whether the font has every character of `s`.
    pub fn has_all(&self, s: &str) -> bool {
        s.chars().all(|c| self.index(c).is_some())
    }

    /// `draw`, leaned right by 9.4 degrees like Inter Italic: each row of a
    /// glyph moves by its height over the baseline. A row of ASCII takes the
    /// bitmap baked for its own quarter of a pixel, so it's as sharp as
    /// upright text; the other letters blend two pixels. An italic font of
    /// its own would take 180 KB of flash.
    pub fn draw_leaned<D>(&self, target: &mut D, s: &str, origin: Point, paint: impl Into<Paint>) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        /// tan(9.4°) in 1/16 px of shift per px of height, times 16.
        const LEAN: i32 = 42;
        let paint = paint.into();
        let luma = super::gray_levels(paint.ink, paint.paper);
        let mut pen16 = origin.x * SUBPIXEL;
        let mut prev = None;
        for c in s.chars() {
            pen16 += prev.map_or(0, |p| self.kern16(p, c));
            prev = Some(c);
            let Some(index) = self.index(c).or_else(|| self.index('?')) else { continue };
            let entries = &self.glyphs[self.entries(index)];
            let top = entries.iter().map(|g| i32::from(g.top)).max().unwrap_or(0);
            let bottom = entries.iter().map(|g| i32::from(g.top) - i32::from(g.height)).min().unwrap_or(0);
            // `rise`: how far the row is over the baseline.
            for rise in bottom + 1..=top {
                let row16 = pen16 + (rise * LEAN).div_euclid(16);
                let (x, g, blend) = if entries.len() > 1 {
                    let (x, g) = self.place(row16, index);
                    (x, g, 0)
                } else {
                    (row16.div_euclid(SUBPIXEL), &entries[0], row16.rem_euclid(SUBPIXEL))
                };
                let Ok(row) = usize::try_from(i32::from(g.top) - rise) else { continue };
                if row >= usize::from(g.height) {
                    continue;
                }
                let (left, width) = (x + i32::from(g.left), i32::from(g.width));
                let level = |i: i32| self.level(g, row, i);
                let ink = (0..=width).map(|i| (i, (level(i) * (SUBPIXEL - blend) + level(i - 1) * blend) / SUBPIXEL)).filter(|&(_, l)| l > 0);
                // Fits: a blend of two levels, 0 to 15.
                target.draw_iter(ink.map(|(i, l)| Pixel(Point::new(left + i, origin.y - rise), Gray4::new(luma[l as usize]))))?;
            }
            pen16 += i32::from(entries[0].advance);
        }
        Ok(())
    }

    /// The ink level of pixel `x` in row `row` of `g`; 0 left and right of it.
    fn level(&self, g: &Glyph, row: usize, x: i32) -> i32 {
        let width = usize::from(g.width);
        let Some(x) = usize::try_from(x).ok().filter(|&x| x < width) else { return 0 };
        let pair = self.bits.get(g.offset as usize + row * width.div_ceil(2) + x / 2).copied().unwrap_or(0);
        i32::from(if x.is_multiple_of(2) { pair >> 4 } else { pair & 0x0F })
    }

    /// The longest start of `s` that fits in `max` pixels with an ellipsis
    /// after it, or all of `s` (and `false`) when it fits as it is.
    pub fn fit<'s>(&self, s: &'s str, max: i32) -> (&'s str, bool) {
        if self.width(s) <= max {
            return (s, false);
        }
        let room16 = (max - self.width(ELLIPSIS)) * 16;
        let mut used16 = 0;
        let mut end = 0;
        let mut prev = None;
        for (i, c) in s.char_indices() {
            used16 += self.step16(prev, c);
            prev = Some(c);
            if used16 > room16 {
                break;
            }
            end = i + c.len_utf8();
        }
        (s[..end].trim_end(), true)
    }

    /// Draws one line of `s` on the baseline at `at.y`, in the span from
    /// `at.x` that is `width` wide, aligned, and cut with an ellipsis when it
    /// doesn't fit. `paint` as in `draw`.
    pub fn draw_line<D>(&self, target: &mut D, s: &str, at: Point, width: u32, align: Align, paint: impl Into<Paint>) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        self.draw_line_paint(target, s, at, width, align, paint.into())
    }

    fn draw_line_paint<D>(&self, target: &mut D, s: &str, at: Point, width: u32, align: Align, paint: Paint) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        let (text, cut) = self.fit(s, width as i32);
        let used = self.width(text) + if cut { self.width(ELLIPSIS) } else { 0 };
        let (left, baseline) = (at.x, at.y);
        let x = match align {
            Align::Left => left,
            Align::Center => left + (width as i32 - used) / 2,
            Align::Right => left + width as i32 - used,
        };
        self.draw_paint(target, text, Point::new(x, baseline), paint)?;
        if cut {
            self.draw_paint(target, ELLIPSIS, Point::new(x + self.width(text), baseline), paint)?;
        }
        Ok(())
    }

    /// Breaks `s` into lines of at most `max` pixels at spaces, at most
    /// `max_lines` of them. The last line keeps the rest; draw it with
    /// `draw_line`, which cuts it with an ellipsis.
    pub fn wrap<'a>(&'a self, s: &'a str, max: i32, max_lines: usize) -> Lines<'a> {
        Lines { font: self, rest: s.trim(), max, left: max_lines }
    }
}

/// The lines of `Font::wrap`.
pub struct Lines<'a> {
    font: &'a Font,
    rest: &'a str,
    max: i32,
    left: usize,
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.rest.is_empty() || self.left == 0 {
            return None;
        }
        self.left -= 1;
        if self.left == 0 || self.font.width(self.rest) <= self.max {
            return Some(core::mem::take(&mut self.rest));
        }
        // Break at the last space, or after the last hyphen, that still fits.
        let room16 = self.max * 16 + 8;
        let (mut used16, mut last_break, mut prev) = (0, None, None);
        for (i, c) in self.rest.char_indices() {
            if c == ' ' && i > 0 {
                last_break = Some(i);
            }
            used16 += self.font.step16(prev, c);
            prev = Some(c);
            if used16 > room16 {
                break;
            }
            if c == '-' {
                last_break = Some(i + 1);
            }
        }
        // A word too long for a line gets a line of its own, where
        // `draw_line` cuts it with an ellipsis; words are never split.
        let end = last_break.unwrap_or_else(|| self.rest.find(' ').unwrap_or(self.rest.len()));
        let (line, rest) = self.rest.split_at(end);
        self.rest = rest.trim_start();
        Some(line.trim_end())
    }
}

/// A fixed-size string buffer for formatting short labels with `write!`
/// without allocating. Writing past `N` bytes fails and keeps what fit,
/// cut at a character boundary.
pub struct Buf<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Buf<N> {
    pub const fn new() -> Self {
        Self { bytes: [0; N], len: 0 }
    }

    pub fn as_str(&self) -> &str {
        // Only whole `str`s and whole characters go in.
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }

    /// Formats into the buffer and keeps what fits, for labels where a cut-off
    /// text is still right. Use `write!` where a cut must be noticed.
    pub fn write_cut(&mut self, args: core::fmt::Arguments<'_>) {
        #[expect(clippy::let_underscore_must_use, reason = "the error only says the text was cut, which callers accept")]
        let _ = core::fmt::Write::write_fmt(self, args);
    }
}

impl<const N: usize> Default for Buf<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> core::fmt::Write for Buf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let room = N - self.len;
        let mut take = s.len().min(room);
        while !s.is_char_boundary(take) {
            take -= 1;
        }
        self.bytes[self.len..self.len + take].copy_from_slice(&s.as_bytes()[..take]);
        self.len += take;
        if take == s.len() { Ok(()) } else { Err(core::fmt::Error) }
    }
}

#[cfg(test)]
mod tests {
    use core::fmt::Write as _;

    use super::*;
    use crate::gfx::{INK, PAPER};

    #[test]
    fn buf_formats_and_cuts_at_a_character() {
        let mut b = Buf::<12>::new();
        write!(b, "Page {} of {}", 1, 2).unwrap();
        assert_eq!(b.as_str(), "Page 1 of 2");
        let mut b = Buf::<4>::new();
        assert!(write!(b, "aếb").is_err());
        assert_eq!(b.as_str(), "aế");
        let mut b = Buf::<4>::new();
        b.write_cut(format_args!("a{}b", 'ế'));
        assert_eq!(b.as_str(), "aế");
    }

    /// A target that keeps every pixel drawn.
    struct Collect(alloc::vec::Vec<Pixel<Gray4>>);

    impl OriginDimensions for Collect {
        fn size(&self) -> Size {
            Size::new(700, 100)
        }
    }

    impl DrawTarget for Collect {
        type Color = Gray4;
        type Error = core::convert::Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
            self.0.extend(pixels);
            Ok(())
        }
    }

    fn drawn(font: &Font, s: &str, paint: impl Into<Paint>) -> alloc::vec::Vec<Pixel<Gray4>> {
        let mut t = Collect(alloc::vec::Vec::new());
        font.draw(&mut t, s, Point::new(10, 40), paint).unwrap();
        t.0
    }

    #[test]
    fn kerned_pairs_sit_closer_and_others_do_not_move() {
        for font in [&REGULAR_20, &REGULAR_30, &BOLD_38] {
            assert!(font.kern16('A', 'V') < 0, "{}: AV", font.size);
            assert_eq!(font.advance16("AV"), font.step16(None, 'A') + font.step16(Some('A'), 'V'));
            assert!(font.advance16("AV") < font.advance16("A") + font.advance16("V"));
            assert_eq!(font.kern16('l', 'l'), 0);
            // Outside printable ASCII nothing is kerned.
            assert_eq!(font.kern16('é', 'V'), 0);
            assert_eq!(font.kern16('A', 'ế'), 0);
        }
    }

    #[test]
    fn a_pen_rounds_to_the_nearest_baked_position() {
        let font = &REGULAR_30;
        assert_eq!(font.phases, 4);
        let index = font.index('o').unwrap();
        let phase_of = |pen16: i32| {
            let (x, g) = font.place(pen16, index);
            (x, core::ptr::from_ref(g) as usize - core::ptr::from_ref(&font.glyphs[usize::from(index) * 4]) as usize)
        };
        let step = core::mem::size_of::<Glyph>();
        // 0 and 1/16 px stay on the pixel, 2/16 px rounds up to the quarter.
        assert_eq!(phase_of(160), (10, 0));
        assert_eq!(phase_of(161), (10, 0));
        assert_eq!(phase_of(162), (10, step));
        // 14/16 px is nearer the next whole pixel than the last quarter.
        assert_eq!(phase_of(174), (11, 0));
        assert_eq!(phase_of(-2), (0, 0));
    }

    #[test]
    fn a_glyph_baked_once_rounds_to_a_whole_pixel() {
        let font = &REGULAR_30;
        let index = font.index('…').unwrap();
        // 12/16 px is nearer the next pixel: no quarter-pixel shift for a shared bitmap.
        for pen16 in [160, 168, 172, 175, 176] {
            let (x, g) = font.place(pen16, index);
            assert_eq!(x, (pen16 + 8).div_euclid(16), "pen {pen16}");
            assert_eq!(g.offset, font.glyphs[font.entries(index).start].offset);
        }
    }

    #[test]
    fn leaned_text_is_the_same_letters_moved_right_with_height() {
        let ink = |leaned: bool, s: &str| {
            let mut rows = alloc::collections::BTreeMap::<i32, (i32, i32)>::new();
            struct Rows<'a>(&'a mut alloc::collections::BTreeMap<i32, (i32, i32)>);
            impl OriginDimensions for Rows<'_> {
                fn size(&self) -> Size {
                    Size::new(684, 1216)
                }
            }
            impl DrawTarget for Rows<'_> {
                type Color = Gray4;
                type Error = core::convert::Infallible;
                fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
                    for Pixel(p, c) in pixels {
                        // Summed ink, and where its middle is.
                        let ink = 15 - i32::from(c.luma());
                        let row = self.0.entry(p.y).or_default();
                        (row.0, row.1) = (row.0 + ink, row.1 + ink * p.x);
                    }
                    Ok(())
                }
            }
            let at = Point::new(100, 100);
            let Ok(()) = if leaned { REGULAR_30.draw_leaned(&mut Rows(&mut rows), s, at, INK) } else { REGULAR_30.draw(&mut Rows(&mut rows), s, at, INK) };
            rows
        };
        // Straight stems: ASCII, and a letter with one bitmap.
        for s in ["l", "ì"] {
            let (upright, leaned) = (ink(false, s), ink(true, s));
            assert_eq!(upright.keys().collect::<alloc::vec::Vec<_>>(), leaned.keys().collect::<alloc::vec::Vec<_>>(), "{s}: the same rows");
            let middle = |(ink, sum): (i32, i32)| f64::from(sum) / f64::from(ink);
            for (y, row) in &upright {
                let moved = middle(leaned[y]) - middle(*row);
                let wanted = f64::from(100 - y) * 0.1655;
                assert!((moved - wanted).abs() < 0.6, "{s} row {y}: {moved:.2} px, not {wanted:.2}");
            }
        }
    }

    #[test]
    fn an_index_whose_entries_run_past_the_table_is_no_glyph() {
        const fn entry() -> Glyph {
            Glyph { advance: 160, left: 0, top: 0, width: 0, height: 0, offset: 0 }
        }
        // Five entries at four a glyph: glyph 0 is whole, glyph 1 is cut short.
        static RAGGED: [Glyph; 5] = [entry(), entry(), entry(), entry(), entry()];
        let mut ascii = [u16::MAX; 95];
        (ascii[usize::from(b'a' - b' ')], ascii[usize::from(b'b' - b' ')]) = (0, 1);
        let font = Font { size: 20, ascent16: 0, content16: 0, ascii, extra: &[], kerns: &[], phases: 4, glyphs: &RAGGED, bits: &[] };
        assert_eq!((font.index('a'), font.index('b'), font.index('c')), (Some(0), None, None));
        assert_eq!(font.place(160, 0).0, 10);
        // No pen positions at all: no glyph, not a division by zero.
        assert_eq!(Font { phases: 0, ..font }.index('a'), None);
        // The baked fonts hold whole glyphs only.
        for font in [&REGULAR_20, &REGULAR_22, &REGULAR_26, &REGULAR_30, &BOLD_22, &BOLD_26, &BOLD_30, &BOLD_38] {
            assert!(font.phases > 0 && font.glyphs.len() == font.entries(u16::try_from(94 + font.extra.len()).unwrap()).end, "{}", font.size);
            assert!(font.index('?').is_some(), "{}", font.size);
        }
    }

    #[test]
    fn kerning_decides_where_a_line_breaks() {
        let font = &BOLD_38;
        // Three words in a line exactly as wide as they are kerned. Added
        // up letter by letter they are wider than the line, so a wrap that
        // ignored kerning would break before the third.
        let line = "AV AV AV";
        let plain16: i32 = line.chars().map(|c| i32::from(font.glyph(c).unwrap().advance)).sum();
        let kerned = font.width(line);
        assert!(plain16 > kerned * 16 + 8, "unkerned {plain16}/16 px must not fit {kerned} px");
        let mut lines = font.wrap("AV AV AV AV", kerned, 3);
        assert_eq!((lines.next(), lines.next(), lines.next()), (Some(line), Some("AV"), None));
    }

    #[test]
    fn text_has_gray_edges_and_blends_by_its_color() {
        let dark = drawn(&REGULAR_30, "Hello", INK);
        assert!(dark.iter().any(|p| p.1 == INK), "a solid core");
        assert!(dark.iter().any(|p| p.1 != INK && p.1 != PAPER), "anti-aliased edges");
        // Paper text on black has the same pixels, mirrored: full ink is white.
        let light = drawn(&REGULAR_30, "Hello", PAPER);
        assert_eq!(dark.len(), light.len());
        for (d, l) in dark.iter().zip(&light) {
            assert_eq!(d.0, l.0);
            // Each within half the widest gap between two grays, 17%.
            let ink = [d, l].map(|p| crate::gfx::INK_PCT[usize::from(p.1.luma())]).iter().sum::<u8>();
            assert!((83..=117).contains(&ink), "{d:?} and {l:?}");
        }
    }

    #[test]
    fn edges_blend_to_the_fill_behind_the_text() {
        // Black text on a gray card: no pixel lighter than the card, or the
        // letters get a light halo. Edges still take the grays in between.
        let card = Gray4::new(10);
        let on_card = drawn(&REGULAR_30, "Hello", Paint::on(INK, card));
        assert!(on_card.iter().all(|p| p.1.luma() <= card.luma()), "an edge lighter than the card");
        assert!(on_card.iter().any(|p| p.1 == INK), "a solid core");
        assert!(on_card.iter().any(|p| p.1 != INK && p.1.luma() < card.luma()), "anti-aliased edges");
        // Light text on a dark card: no pixel darker than the card.
        let dark_card = Gray4::new(2);
        let light = drawn(&REGULAR_30, "Hello", Paint::on(PAPER, dark_card));
        assert!(light.iter().all(|p| p.1.luma() >= dark_card.luma()), "an edge darker than the card");
        // A plain color is text on the page.
        assert_eq!(Paint::from(INK), Paint::on(INK, PAPER));
        assert_eq!(Paint::from(PAPER), Paint::on(PAPER, INK));
        assert_eq!(drawn(&REGULAR_30, "Hello", INK), drawn(&REGULAR_30, "Hello", Paint::on(INK, PAPER)));
    }

    #[test]
    fn ascii_and_vietnamese_are_baked() {
        for c in "Az09?…·ếệẫở ựĐđƠươ".chars() {
            assert!(REGULAR_30.glyph(c).is_some(), "{c:?} missing");
        }
    }

    #[test]
    fn width_grows_with_text_and_size() {
        assert_eq!(REGULAR_30.width(""), 0);
        assert!(REGULAR_30.width("Settings") > REGULAR_30.width("Set"));
        assert!(BOLD_38.width("Settings") > BOLD_30.width("Settings"));
        assert!(BOLD_30.width("Settings") >= REGULAR_30.width("Settings"));
    }

    #[test]
    fn baseline_sits_inside_the_line_box() {
        for font in [&REGULAR_20, &REGULAR_30, &BOLD_38] {
            let b = font.baseline();
            assert!(b > font.line_height() / 2 && b < font.line_height(), "{}: {b}", font.size);
        }
    }

    #[test]
    fn fit_cuts_long_text() {
        assert_eq!(REGULAR_30.fit("Kinda", 500), ("Kinda", false));
        let (start, cut) = REGULAR_30.fit("The Count of Monte Cristo", 200);
        assert!(cut);
        assert!("The Count of Monte Cristo".starts_with(start));
        assert!(REGULAR_30.width(start) + REGULAR_30.width(ELLIPSIS) <= 200);
    }

    #[test]
    fn wrap_breaks_at_spaces_and_keeps_the_rest_on_the_last_line() {
        let font = &BOLD_38;
        let lines: [&str; 2] = {
            let mut it = font.wrap("Pride and Prejudice", 354, 2);
            [it.next().unwrap(), it.next().unwrap()]
        };
        assert_eq!(lines, ["Pride and", "Prejudice"]);

        let mut it = font.wrap("one two three four five six seven", 200, 2);
        let first = it.next().unwrap();
        assert!(font.width(first) <= 200);
        assert_eq!(it.next(), Some(&"one two three four five six seven"[first.len() + 1..]));
        assert_eq!(it.next(), None);

        let mut it = REGULAR_20.wrap("Moby-Dick", 92, 3);
        assert_eq!((it.next(), it.next(), it.next()), (Some("Moby-"), Some("Dick"), None));
    }
}
