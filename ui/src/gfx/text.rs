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
    /// Bitmaps baked per glyph, at pen positions 1/`phases` px apart.
    pub phases: u8,
    /// `phases` entries for each glyph index, one per pen position.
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

const ELLIPSIS: &str = "…";

/// Pen positions are kept in 1/16 px.
const SUBPIXEL: i32 = 16;

impl Font {
    /// The glyph index of `c`, if the font has it.
    #[inline]
    pub fn index(&self, c: char) -> Option<u16> {
        let cp = c as u32;
        let index = if (0x20..0x7F).contains(&cp) {
            self.ascii[(cp - 0x20) as usize]
        } else {
            self.extra.binary_search_by_key(&cp, |&(c, _)| c).map_or(u16::MAX, |i| self.extra[i].1)
        };
        (usize::from(index) * usize::from(self.phases) < self.glyphs.len()).then_some(index)
    }

    /// The glyph of `c` at the whole-pixel pen position (all positions share
    /// its advance).
    fn glyph(&self, c: char) -> Option<&Glyph> {
        self.index(c).map(|i| &self.glyphs[usize::from(i) * usize::from(self.phases)])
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
    /// once (outside printable ASCII) has the same bitmap in every entry, and
    /// its pen rounds to the nearest whole pixel.
    fn place(&self, pen16: i32, index: u16) -> (i32, &Glyph) {
        let first = usize::from(index) * usize::from(self.phases);
        let entries = &self.glyphs[first..first + usize::from(self.phases)];
        // Baked positions differ from the first, so the second entry tells.
        let shared = self.phases > 1 && entries[1].offset == entries[0].offset;
        let baked = if shared { 1 } else { i32::from(self.phases) };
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

    /// Draws `s` with the pen starting at `origin` on the baseline. Black
    /// text (`INK`) blends to white and `PAPER` text to black; other colors
    /// blend toward white if dark and toward black if light.
    pub fn draw<D>(&self, target: &mut D, s: &str, origin: Point, color: Gray4) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        let mut pen16 = origin.x * SUBPIXEL;
        let mut prev = None;
        let luma = super::gray_levels(color);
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
    /// doesn't fit.
    pub fn draw_line<D>(&self, target: &mut D, s: &str, at: Point, width: u32, align: Align, color: Gray4) -> Result<(), D::Error>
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
        self.draw(target, text, Point::new(x, baseline), color)?;
        if cut {
            self.draw(target, ELLIPSIS, Point::new(x + self.width(text), baseline), color)?;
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

    fn drawn(font: &Font, s: &str, color: Gray4) -> alloc::vec::Vec<Pixel<Gray4>> {
        let mut t = Collect(alloc::vec::Vec::new());
        font.draw(&mut t, s, Point::new(10, 40), color).unwrap();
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
            assert_eq!(g.offset, font.glyphs[usize::from(index) * 4].offset);
        }
    }

    #[test]
    fn kerning_decides_where_a_line_breaks() {
        let font = &BOLD_38;
        // "AVAVAV" kerned is narrower than its letters added up: a limit between the two fits it.
        let plain: i32 = "AVAVAV".chars().map(|c| i32::from(font.glyph(c).unwrap().advance)).sum::<i32>() / 16;
        let kerned = font.width("AVAVAV");
        assert!(kerned < plain, "{kerned} < {plain}");
        let text = "AVAVAV AVAVAV";
        let mut lines = font.wrap(text, kerned, 3);
        assert_eq!(lines.next(), Some("AVAVAV"));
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
            assert_eq!(u16::from(d.1.luma()) + u16::from(l.1.luma()), 15);
        }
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
