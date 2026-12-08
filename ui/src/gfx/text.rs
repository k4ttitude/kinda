//! Baked UI text: `build.rs` turns Inter into
//! 1-bit glyphs, one `Font` per size and face. Advances are kept in 1/16 px
//! so spacing doesn't drift.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

pub(crate) use super::assets::{COMPOSE, MARK_CLASS};

pub use super::assets::{
    BOLD_22, BOLD_26, BOLD_30, BOLD_38, REGULAR_20, REGULAR_22, REGULAR_26, REGULAR_30,
};

/// One baked glyph. The bitmap's rows are padded to whole bytes.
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
    /// Byte offset of the bitmap in `Font::bits`.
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
        (usize::from(index) < self.glyphs.len()).then_some(index)
    }

    fn glyph(&self, c: char) -> Option<&Glyph> {
        self.index(c).map(|i| &self.glyphs[usize::from(i)])
    }

    /// Ascent in whole pixels, rounded.
    pub const fn ascent(&self) -> i32 {
        (self.ascent16 + 8) / 16
    }

    /// Descent below the baseline in whole pixels, rounded, as a positive number.
    pub const fn descent(&self) -> i32 {
        (self.content16 - self.ascent16 + 8) / 16
    }

    /// Draws glyph `index` with the pen at `x16` (in 1/16 px) on baseline `y`.
    #[inline]
    pub fn draw_glyph<D>(&self, target: &mut D, index: u16, x16: i32, y: i32, color: Gray4) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        let Some(g) = self.glyphs.get(usize::from(index)) else { return Ok(()) };
        let (w, h) = (usize::from(g.width), usize::from(g.height));
        if w == 0 || h == 0 {
            return Ok(());
        }
        let at = Point::new((x16 + 8).div_euclid(16) + i32::from(g.left), y - i32::from(g.top));
        let start = g.offset as usize;
        target.draw_iter(super::ink_pixels(&self.bits[start..start + w.div_ceil(8) * h], w, h, at, color))
    }

    /// The glyph for `c`, or `?` when the font lacks it.
    fn glyph_or_fallback(&self, c: char) -> &Glyph {
        self.glyph(c).or_else(|| self.glyph('?')).expect("every font has '?'")
    }

    fn advance16(&self, s: &str) -> i32 {
        s.chars().map(|c| i32::from(self.glyph_or_fallback(c).advance)).sum()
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

    /// Draws `s` with the pen starting at `origin` on the baseline.
    pub fn draw<D>(&self, target: &mut D, s: &str, origin: Point, color: Gray4) -> Result<(), D::Error>
    where
        D: DrawTarget<Color = Gray4>,
    {
        let mut pen16 = origin.x * 16;
        let glyphs = s.chars().map(move |c| {
            let g = self.glyph_or_fallback(c);
            let x = (pen16 + 8) / 16 + i32::from(g.left);
            pen16 += i32::from(g.advance);
            (g, Point::new(x, origin.y - i32::from(g.top)))
        });
        target.draw_iter(glyphs.flat_map(|(g, at)| {
            let (w, h) = (usize::from(g.width), usize::from(g.height));
            let start = g.offset as usize;
            super::ink_pixels(&self.bits[start..start + w.div_ceil(8) * h], w, h, at, color)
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
        for (i, c) in s.char_indices() {
            used16 += i32::from(self.glyph_or_fallback(c).advance);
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
        let (mut used16, mut last_break) = (0, None);
        for (i, c) in self.rest.char_indices() {
            if c == ' ' && i > 0 {
                last_break = Some(i);
            }
            used16 += i32::from(self.font.glyph_or_fallback(c).advance);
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
