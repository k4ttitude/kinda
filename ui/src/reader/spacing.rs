//! Letter spacing: a whole number of pixels added after every letter.
//!
//! The space goes into the shaped glyphs' advances, after the shaped-word
//! cache. So line breaking, drawing and hit tests, which all move the pen by
//! `Glyph::advance16`, can't disagree about it.
//!
//! Whole pixels, because a glyph lands on the nearest whole pixel: adding
//! `n` whole pixels moves it by `n`, and the gaps stay as even as they were.
//! A fraction would round up after one letter and down after the next.

use super::{
    engine::{Glyph, NONE},
    nfc,
};

/// The letter spacing the typography panel offers, in px. 6 is a quarter of
/// the size at 24 px and an eighth at 48, where the accessibility guideline
/// WCAG 1.4.12 asks for up to 0.12. Nothing below 0: of the 676 pairs of
/// lowercase letters, 136 touch in Literata at 24 px, and at -1 it would be
/// 397.
pub const LETTER_SPACINGS: core::ops::RangeInclusive<u8> = 0..=6;

/// Scripts whose letters join (CSS Text calls them cursive): a space would
/// cut the line that joins them.
fn joins(c: char) -> bool {
    matches!(
        u32::from(c),
        0x600..=0x77F // Arabic, Syriac, Arabic supplement; Thaana after it doesn't join
        | 0x7C0..=0x7FF // N'Ko
        | 0x840..=0x8FF // Mandaic, Syriac and Arabic extensions
        | 0x1800..=0x18AF // Mongolian
        | 0xA840..=0xA87F // Phags-pa
        | 0xFB50..=0xFDFF | 0xFE70..=0xFEFC // Arabic presentation forms
        | 0x10AC0..=0x10AFF // Manichaean
        | 0x10D00..=0x10D3F // Hanifi Rohingya
        | 0x1E900..=0x1E95F // Adlam
    )
}

/// The space after `glyphs[i]`, in 1/16 px, for a letter spacing of `px`:
/// only behind the last glyph of a letter with its marks. The glyphs come
/// from `text`, where their part ends at byte `end`. It gives the same answer
/// before and after `add`.
pub fn after16(text: &str, glyphs: &[Glyph], i: usize, end: u32, px: u8) -> i32 {
    let Some(g) = glyphs.get(i).filter(|g| px > 0 && g.id != NONE) else { return 0 };
    let next = glyphs.get(i + 1).map_or(end, |next| next.cluster);
    let char_at = |at: u32| text.get(at as usize..).and_then(|t| t.chars().next());
    // More of the same letter follows: a mark, in this part of the text or,
    // in another face, at the start of the next.
    if next == g.cluster || char_at(next).is_some_and(nfc::is_mark) {
        return 0;
    }
    let Some(c) = char_at(g.cluster).filter(|&c| !joins(c)) else { return 0 };
    // Something without a width of its own isn't a letter, unless it's the
    // mark that ends one.
    let wide = nfc::is_mark(c) || glyphs.iter().take(i + 1).rev().take_while(|o| o.cluster == g.cluster).any(|o| o.advance16 != 0);
    if wide { i32::from(px) * 16 } else { 0 }
}

/// Adds a letter spacing of `px` to the advances of `glyphs`, which `text` up
/// to byte `end` was shaped into.
pub fn add(text: &str, glyphs: &mut [Glyph], end: u32, px: u8) {
    for i in 0..glyphs.len() {
        let extra16 = after16(text, glyphs, i, end, px);
        if let Some(g) = glyphs.get_mut(i) {
            g.advance16 += extra16;
        }
    }
}

/// The space after the last letter of `glyphs`, which `add` put there and a
/// line that ends here doesn't need.
pub fn trailing16(text: &str, glyphs: &[Glyph], end: u32, px: u8) -> i32 {
    if px == 0 {
        return 0;
    }
    glyphs.iter().rposition(|g| g.advance16 != 0).map_or(0, |i| after16(text, glyphs, i, end, px))
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};
    use core::convert::Infallible;

    use embedded_graphics::{pixelcolor::Gray4, prelude::*};

    use super::*;
    use crate::reader::{
        doc::Face,
        engine::{FontEngine, Hinting, Render, Style, TextEngine},
    };

    fn style(size: u32) -> Style {
        Style { face: Face::Regular, size, step: 0, family: 0 }
    }

    /// `text` shaped with a letter spacing of `px`.
    fn spaced(e: &FontEngine, size: u32, text: &str, px: u8) -> Vec<Glyph> {
        let mut out = Vec::new();
        e.shape_apart(style(size), text, 0, &mut out);
        add(text, &mut out, text.len() as u32, px);
        out
    }

    /// The bytes whose glyph has the space behind it.
    fn spaces_at(text: &str) -> Vec<u32> {
        let e = FontEngine::builtin();
        let (plain, wide) = (spaced(&e, 32, text, 0), spaced(&e, 32, text, 2));
        plain.iter().zip(&wide).filter(|(p, w)| p.advance16 != w.advance16).map(|(p, w)| {
            assert_eq!(w.advance16 - p.advance16, 32);
            p.cluster
        }).collect()
    }

    /// The leftmost column drawn.
    struct Left(Option<i32>);

    impl OriginDimensions for Left {
        fn size(&self) -> Size {
            Size::new(1200, 300)
        }
    }

    impl DrawTarget for Left {
        type Color = Gray4;
        type Error = Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Infallible> {
            self.0 = pixels.into_iter().map(|Pixel(p, _)| p.x).chain(self.0).min();
            Ok(())
        }
    }

    /// The column each glyph's ink starts at, with `extra16` more after each.
    fn columns(e: &FontEngine, size: u32, glyphs: &[Glyph], extra16: i32) -> Vec<i32> {
        let mut pen16 = 20 * 16;
        glyphs
            .iter()
            .map(|g| {
                let mut left = Left(None);
                let Ok(()) = e.draw(style(size), g, pen16, 150, &mut left);
                let Ok(()) = e.flush(&mut left);
                pen16 += g.advance16 + extra16;
                left.0.expect("a letter has ink")
            })
            .collect()
    }

    #[test]
    fn whole_pixels_keep_the_gaps_even_and_a_half_does_not() {
        let text = "minimumhamburgefonstiv";
        let mut uneven = 0;
        for hinting in [Hinting::Off, Hinting::Light, Hinting::Full] {
            let e = FontEngine::builtin();
            e.set_render(Render { hinting, ..e.render() });
            for size in (24..=48).step_by(3) {
                let plain = columns(&e, size, &spaced(&e, size, text, 0), 0);
                for px in LETTER_SPACINGS {
                    let wide = columns(&e, size, &spaced(&e, size, text, px), 0);
                    for (i, (p, w)) in plain.iter().zip(&wide).enumerate() {
                        assert_eq!(w - p, i as i32 * i32::from(px), "letter {i} at {size} px, {px} px apart");
                    }
                }
                // Half a pixel more widens some gaps by one and others not.
                let half = columns(&e, size, &spaced(&e, size, text, 0), 8);
                let grown: Vec<i32> = plain.windows(2).zip(half.windows(2)).map(|(p, h)| (h[1] - h[0]) - (p[1] - p[0])).collect();
                uneven += usize::from(grown.contains(&0) && grown.contains(&1));
            }
        }
        assert_eq!(uneven, 27, "at every size and hinting");
    }

    #[test]
    fn a_letter_and_its_marks_get_one_space_behind_them() {
        assert_eq!(spaces_at("ệa"), [0, 3]);
        // The same letter from parts, composed by the font or not.
        assert_eq!(spaces_at("e\u{302}\u{323}a"), [0, 5]);
        let text = "y\u{303}\u{323}a";
        assert_eq!(spaces_at(text), [0, 5]);
        // Behind the marks, so they stay on their letter.
        let e = FontEngine::builtin();
        let (plain, wide) = (spaced(&e, 32, text, 0), spaced(&e, 32, text, 2));
        let marks = plain.iter().filter(|g| g.cluster == 0).count();
        assert!(marks > 1, "the font has no such letter: {plain:?}");
        assert_eq!(wide[..marks - 1], plain[..marks - 1]);
        assert_eq!(wide[marks - 1].advance16, plain[marks - 1].advance16 + 32);
        // A mark in another face is shaped alone, but it's still the same
        // letter's.
        let text = "e\u{301}a";
        let (mut base, mut mark) = (Vec::new(), Vec::new());
        e.shape_apart(style(32), "e", 0, &mut base);
        e.shape_apart(style(32), "\u{301}", 1, &mut mark);
        assert_eq!((after16(text, &base, 0, 1, 2), after16(text, &mark, 0, 3, 2)), (0, 32));
    }

    #[test]
    fn what_draws_nothing_gets_no_space_and_a_word_space_does() {
        // The soft hyphen (1), the zero-width space (5) and the line break.
        assert_eq!(spaces_at("a\u{AD}b c\u{200B}d\n"), [0, 3, 4, 5, 9]);
    }

    #[test]
    fn letters_that_join_stay_joined() {
        // The built-in font has no Arabic, so these glyphs are made up.
        let text = "سلام ab";
        let glyphs: Vec<Glyph> = text.char_indices().map(|(at, _)| Glyph { id: 5, advance16: 100, cluster: at as u32, x_offset16: 0, y_offset16: 0, family: 0 }).collect();
        let after: Vec<i32> = (0..glyphs.len()).map(|i| after16(text, &glyphs, i, text.len() as u32, 3)).collect();
        assert_eq!(after, [0, 0, 0, 0, 48, 48, 48]);
        // Thaana sits between joined scripts, but its letters stand alone.
        assert_eq!(['\u{77F}', '\u{780}', '\u{7BF}', '\u{7C0}'].map(joins), [true, false, false, true]);
    }

    #[test]
    fn spaced_letters_have_no_ligatures_but_keep_their_kerning() {
        let e = FontEngine::builtin();
        let text = "office AV";
        let shape = |joined: bool| {
            let mut out = Vec::new();
            if joined { e.shape(style(32), text, 0, &mut out) } else { e.shape_apart(style(32), text, 0, &mut out) }
            out
        };
        let (joined, apart) = (shape(true), shape(false));
        assert!(joined.len() < text.len(), "the font joins ffi: {joined:?}");
        assert_eq!(apart.iter().map(|g| g.cluster).collect::<Vec<_>>(), (0..text.len() as u32).collect::<Vec<_>>());
        // Each way is cached for itself, whichever came last.
        assert_eq!((shape(true), shape(false)), (joined.clone(), apart.clone()));
        let calls = e.shaped();
        shape(true);
        shape(false);
        assert_eq!(e.shaped(), calls, "no word is shaped again");
        // "AV" is as tight either way.
        assert_eq!(joined[joined.len() - 2].advance16, apart[7].advance16);
        let alone = spaced(&e, 32, "A", 0)[0].advance16;
        assert!(apart[7].advance16 < alone);
    }

    #[test]
    fn nothing_out_of_place_panics() {
        let glyph = |cluster| Glyph { id: 5, advance16: 10, cluster, x_offset16: 0, y_offset16: 0, family: 0 };
        // Past the text, and inside a character.
        for cluster in [1, 99, u32::MAX] {
            let mut glyphs = vec![glyph(cluster)];
            add("ệ", &mut glyphs, u32::MAX, 6);
            assert_eq!(glyphs, [glyph(cluster)]);
            assert_eq!(trailing16("ệ", &glyphs, 0, 6), 0);
        }
        assert_eq!((after16("a", &[], 0, 1, 6), trailing16("a", &[], 1, 6)), (0, 0));
    }
}
